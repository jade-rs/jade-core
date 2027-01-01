//! 参考資料 in the document model: notes placed under the text, bookmarks
//! over a selection, fields authored with a result the host computed — a
//! citation, a chapter number, an index or a table of authorities — and
//! the blocks of paragraphs such a field holds, inserted and replaced as a
//! whole.

use super::*;

/// A field the host authors inline — a citation, a chapter number, a table
/// of authorities entry — or one the document already has: where its run
/// is, its instruction and what it shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InlineField {
    /// The paragraph surface and the run in it.
    pub paragraph: usize,
    pub run: usize,
    pub instruction: String,
    pub text: String,
}

/// One paragraph of a generated block — an index line, a table of
/// authorities entry, a bibliography entry, a manual table of contents
/// line: its text, the page number after it, and how it is set.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FieldBlockLine {
    pub text: String,
    /// The page numbers after the text, when it has them.
    pub page: Option<String>,
    /// What comes between the text and the page numbers: `None` for a tab
    /// to the right margin, otherwise the text itself (`, ` in an index
    /// run in).
    pub separator: Option<String>,
    /// The tab's leader (`dot`, `hyphen`, `underscore`, `none`).
    pub leader: Option<String>,
    /// A paragraph style id for the line.
    pub style: Option<String>,
    /// The left indent and hanging indent, in points.
    pub indent: f32,
    pub hanging: f32,
    pub bold: bool,
    pub centered: bool,
    /// Space before the line, in points (a heading letter's gap).
    pub space_before: f32,
}

/// A field that spans whole top-level paragraphs — a table of contents,
/// an index, a table of authorities, a bibliography — by the paragraph
/// surfaces it starts and ends in.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FieldBlock {
    pub start: usize,
    pub end: usize,
    /// The instruction, trimmed (`TOC \o "1-3" \h \z \u`).
    pub instruction: String,
}

impl ReferenceStyle {
    /// The style an engine-built line names by its Western id (`Index2`).
    fn from_western_id(id: &str) -> Option<Self> {
        (1..=9)
            .flat_map(|level| [Self::Toc(level), Self::Index(level)])
            .chain([
                Self::TocHeading,
                Self::TableOfFigures,
                Self::Caption,
                Self::IndexHeading,
                Self::ToaHeading,
                Self::TableOfAuthorities,
            ])
            .find(|style| style.western_id() == id)
    }
}

impl FieldBlock {
    /// The field's name, uppercased: `TOC`, `INDEX`, `TOA`, …
    pub fn name(&self) -> String {
        self.instruction
            .split_whitespace()
            .next()
            .unwrap_or_default()
            .to_ascii_uppercase()
    }
}

/// Where a field block's new paragraphs go, and what they leave out.
#[derive(Clone, Copy)]
pub(super) struct FieldBlockSlot {
    /// The body element the first one becomes, and its place in the XML.
    pub body_index: usize,
    pub location: Option<(XmlNodeId, usize)>,
    /// The width of the text there.
    pub tab_twips: i64,
    /// The paragraph after them holds the field's end already, as Word
    /// writes it: none of them closes the field.
    pub closed: bool,
}

fn is_xml_character(character: char) -> bool {
    matches!(character, '\u{9}' | '\u{a}' | '\u{d}' | '\u{20}'..='\u{d7ff}' | '\u{e000}'..='\u{fffd}' | '\u{10000}'..='\u{10ffff}')
}

/// Names of fields whose instruction and result the host authors as
/// written; the engine evaluates none of them itself.
pub(crate) fn authored_result_field(instruction: &str) -> bool {
    let name = instruction
        .split_whitespace()
        .next()
        .unwrap_or_default()
        .to_ascii_uppercase();
    // A REF, PAGEREF or NOTEREF is one of these only with a switch the renderer does
    // not resolve; the others have kinds of their own.
    matches!(
        name.as_str(),
        "CITATION" | "STYLEREF" | "BIBLIOGRAPHY" | "REF" | "PAGEREF" | "NOTEREF"
    )
}

/// Names of hidden marker fields (no result) the host authors.
pub(crate) fn authored_marker_field(instruction: &str) -> bool {
    let name = instruction
        .split_whitespace()
        .next()
        .unwrap_or_default()
        .to_ascii_uppercase();
    matches!(name.as_str(), "XE" | "TA" | "TC")
}

fn field_name(instruction: &str) -> String {
    instruction
        .split_whitespace()
        .next()
        .unwrap_or_default()
        .to_ascii_uppercase()
}

/// 図表番号の挿入's choices beyond the label and the text after it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CaptionOptions {
    pub label: String,
    pub description: String,
    /// 位置: above the selected item rather than below it.
    pub above: bool,
    /// ラベルを表示しない.
    pub exclude_label: bool,
    pub number_format: SeqNumberFormat,
    /// 章番号を含める: the heading level that starts a chapter, the
    /// separator after its number (`-`, `.`, `:`, `—`, `–`) and the
    /// chapter number itself.
    pub chapter: Option<(u8, String, String)>,
}

/// The blocks a paragraph `source` becomes when each of `containers`, the
/// first among `children` and the next in it, becomes a block: a paragraph
/// with what is before it, the container, and a paragraph with the rest.
fn paragraphs_around(
    source: &XmlElement,
    children: &[XmlNode],
    containers: &[XmlNodeId],
) -> Vec<XmlNode> {
    // The paragraph's mark and its identity are the field's.
    let paragraph = |content: &[XmlNode], is_field: bool| {
        let mut paragraph = source.clone();
        (paragraph.children)
            .retain(|node| matches!(node, XmlNode::Element(e) if e.name == "w:pPr"));
        if !is_field {
            (paragraph.attributes)
                .retain(|a| !matches!(a.name.as_str(), "w14:paraId" | "w14:textId"));
        }
        paragraph.children.extend(content.iter().cloned());
        XmlNode::Element(paragraph)
    };
    let is_properties =
        |node: &XmlNode| matches!(node, XmlNode::Element(e) if e.name.ends_with("Pr"));
    let content: Vec<XmlNode> = (children.iter())
        .filter(|node| !is_properties(node))
        .cloned()
        .collect();
    let split = containers.split_first().and_then(|(container, rest)| {
        content
            .iter()
            .enumerate()
            .find_map(|(at, node)| match node {
                XmlNode::Element(element) if element.id == *container => Some((at, element, rest)),
                _ => None,
            })
    });
    let Some((at, container, rest)) = split else {
        return vec![paragraph(&content, true)];
    };
    // A bookmark's ends stand between blocks as they do between runs.
    let beside = |nodes: &[XmlNode]| {
        let is_text = |node: &XmlNode| {
            matches!(node, XmlNode::Element(e)
                if !e.name.ends_with("Start") && !e.name.ends_with("End"))
        };
        match nodes.iter().any(is_text) {
            true => vec![paragraph(nodes, false)],
            false => nodes.to_vec(),
        }
    };
    let mut container = container.clone();
    let inner = match rest.split_first() {
        // `w:sdtContent` is all of a control besides its properties.
        Some((_, inside)) if container.name == "w:sdt" => {
            for node in &mut container.children {
                if let XmlNode::Element(content) = node {
                    if content.name == "w:sdtContent" {
                        content.children = paragraphs_around(source, &content.children, inside);
                    }
                }
            }
            container.children
        }
        _ => (container.children.iter())
            .filter(|node| is_properties(node))
            .cloned()
            .chain(paragraphs_around(source, &container.children, rest))
            .collect(),
    };
    container.children = inner;
    let mut blocks = beside(&content[..at]);
    blocks.push(XmlNode::Element(container));
    blocks.extend(beside(&content[at + 1..]));
    blocks
}

/// How many paragraphs [`paragraphs_around`] made.
fn text_paragraphs(nodes: &[XmlNode]) -> usize {
    (nodes.iter())
        .map(|node| match node {
            XmlNode::Element(element) if element.name == "w:p" => 1,
            XmlNode::Element(element) => text_paragraphs(&element.children),
            _ => 0,
        })
        .sum()
}

/// Takes the section break out of every paragraph in `nodes` but the last.
fn keep_last_section_break(nodes: &mut [XmlNode]) {
    fn visit(nodes: &mut [XmlNode], kept: &mut bool) {
        for node in nodes.iter_mut().rev() {
            let XmlNode::Element(element) = node else {
                continue;
            };
            if element.name != "w:p" {
                visit(&mut element.children, kept);
                continue;
            }
            for child in &mut element.children {
                if let XmlNode::Element(properties) = child {
                    if properties.name == "w:pPr" && *kept {
                        (properties.children)
                            .retain(|n| !matches!(n, XmlNode::Element(e) if e.name == "w:sectPr"));
                    }
                }
            }
            *kept = true;
        }
    }
    visit(nodes, &mut false);
}

impl WordDocument {
    pub(super) fn is_printable_xml_character(character: char) -> bool {
        !character.is_control() && is_xml_character(character)
    }

    fn validate_field_text(text: &str) -> Result<(), String> {
        if !text.chars().all(is_xml_character) {
            return Err("field text must contain only valid XML characters".to_string());
        }
        Ok(())
    }

    fn validate_tab_leader(leader: &str) -> Result<(), String> {
        // ST_TabTlc, shared by generated/manual TOCs and authored field blocks.
        if !matches!(
            leader,
            "none" | "dot" | "hyphen" | "underscore" | "heavy" | "middleDot"
        ) {
            return Err("invalid tab leader".to_string());
        }
        Ok(())
    }

    pub(super) fn validate_toc_input(options: &TocOptions, leader: &str) -> Result<(), String> {
        Self::validate_tab_leader(leader)?;
        for text in [
            options.page_number_separator.as_deref(),
            options.bookmark_name.as_deref(),
            options.caption_label.as_deref(),
            options.toc_entry_identifier.as_deref(),
            options
                .sequence_page_number
                .as_ref()
                .map(|sequence| sequence.identifier.as_str()),
            options
                .sequence_page_number
                .as_ref()
                .and_then(|sequence| sequence.separator.as_deref()),
        ]
        .into_iter()
        .flatten()
        .chain(
            options
                .custom_style_levels
                .iter()
                .map(|(style, _)| style.as_str()),
        ) {
            Self::validate_field_text(text)?;
        }
        Ok(())
    }

    /// Whether a section's footnotes sit right under its text rather than
    /// at the bottom of the page (`w:footnotePr/w:pos`).
    pub fn footnote_beneath_text(&self, section: Option<usize>) -> bool {
        self.document
            .as_ref()
            .is_some_and(|document| document.resolved_footnote_beneath_text(section))
    }

    /// Sets where a section's footnotes go — `beneathText` or `pageBottom`
    /// — keeping its numbering and extensions.
    pub fn set_footnote_beneath_text(
        &mut self,
        beneath: bool,
        section: Option<usize>,
    ) -> Result<bool, String> {
        if self.footnote_beneath_text(section) == beneath {
            return Ok(false);
        }
        self.ensure_roundtrip_xml()
            .map_err(|error| error.to_string())?;
        let sect_pr_id = self
            .sect_pr_id_for_section(section)?
            .ok_or_else(|| "document section is unavailable".to_string())?;
        let value = if beneath { "beneathText" } else { "pageBottom" };
        let raw = self
            .raw_document
            .as_mut()
            .ok_or("document is unavailable")?;
        let fresh = raw.create_element(
            "w:pos",
            vec![XmlAttribute {
                name: "w:val".into(),
                value: value.into(),
            }],
            Vec::new(),
        );
        self.upsert_sect_pr_child(sect_pr_id, "w:footnotePr", |properties| {
            if let Some(existing) = properties
                .children
                .iter_mut()
                .find_map(|child| match child {
                    XmlNode::Element(element) if element.name == "w:pos" => Some(element),
                    _ => None,
                })
            {
                Self::set_element_attr(existing, "w:val", Some(value.into()));
            } else {
                properties.children.insert(0, XmlNode::Element(fresh));
            }
        })?;
        self.document
            .as_ref()
            .ok_or_else(|| "document is unavailable".to_string())?;
        self.edit_section_properties(section, |properties| {
            properties.footnote_beneath_text = Some(beneath)
        });
        Ok(true)
    }

    /// Creates a user bookmark over a rendered selection of top-level body
    /// paragraphs, as Word's ブックマーク dialog does: around the selected
    /// text, or at the caret when the selection is collapsed. The runs at
    /// either edge are split so the anchors sit exactly at its ends.
    pub fn create_bookmark_at_range(
        &mut self,
        range: SelectionRange,
        name: &str,
    ) -> Result<(), String> {
        let name = name.trim();
        Self::validate_authored_bookmark_name(name)?;
        self.take_bookmark_name(name)?;
        let (start, end) = range.normalized();
        for paragraph in [start.paragraph, end.paragraph] {
            if !self.is_top_level_body_paragraph_surface(paragraph) {
                return Err("bookmarks can only be created in body paragraphs".to_string());
            }
        }
        self.ensure_roundtrip_xml()
            .map_err(|error| error.to_string())?;
        let start = self.rendered_to_model_text_position(start);
        let end = self.rendered_to_model_text_position(end);
        // A boundary at each end, the end first so the start's offsets hold.
        for position in [end, start] {
            let zero_width = self.zero_width_runs(position.paragraph);
            let paragraph = self
                .paragraph_mut(position.paragraph)
                .ok_or_else(|| "bookmark paragraph is unavailable".to_string())?;
            let tail = crate::commands::text_edit::split_runs_at_preserving_source(
                &mut paragraph.runs,
                position.offset,
                &zero_width,
            );
            paragraph.runs.extend(tail);
            self.sync_paragraph_text_preserving_drawings(position.paragraph);
        }
        let body_element =
            |document: &Self, paragraph: usize| match document.paragraph_surfaces.get(paragraph) {
                Some(ParagraphSurface::Body { path }) => match path.as_slice() {
                    [PathEntry::Element(index)] => Some(*index),
                    _ => None,
                },
                _ => None,
            };
        // The run each anchor sits before: the first one starting at (or,
        // for the end, the first one past) its offset.
        let run_at = |document: &Self, position: TextPosition, after_zero_width: bool| {
            let paragraph = document.paragraph(position.paragraph)?;
            let mut offset = 0;
            for (index, run) in paragraph.runs.iter().enumerate() {
                let starts_here = offset >= position.offset;
                if starts_here
                    && !(after_zero_width && run.text.is_empty() && offset == position.offset)
                {
                    return Some((index, paragraph.node_id?, run.node_id));
                }
                offset += run.text.len();
            }
            Some((paragraph.runs.len(), paragraph.node_id?, None))
        };
        let (start_run, start_paragraph_id, start_run_id) = run_at(self, start, false)
            .ok_or_else(|| "bookmark paragraph is unavailable".to_string())?;
        let (end_run, end_paragraph_id, end_run_id) = run_at(self, end, true)
            .ok_or_else(|| "bookmark paragraph is unavailable".to_string())?;
        let start_element = body_element(self, start.paragraph)
            .ok_or_else(|| "bookmark paragraph is unavailable".to_string())?;
        let end_element = body_element(self, end.paragraph)
            .ok_or_else(|| "bookmark paragraph is unavailable".to_string())?;
        let bookmark_id = self.next_bookmark_id();
        let raw = self
            .raw_document
            .as_mut()
            .ok_or_else(|| "raw document xml is unavailable".to_string())?;
        // Where an anchor goes among a paragraph's children: before the child
        // holding the run, or at the end.
        fn child_index(
            raw: &crate::docx_xml::DocxXmlDocument,
            paragraph_id: XmlNodeId,
            run_id: Option<XmlNodeId>,
        ) -> Option<usize> {
            let paragraph = raw.element(paragraph_id)?;
            let Some(run_id) = run_id else {
                return Some(paragraph.children.len());
            };
            fn holds(element: &XmlElement, id: XmlNodeId) -> bool {
                element.id == id
                    || element
                        .children
                        .iter()
                        .any(|child| matches!(child, XmlNode::Element(child) if holds(child, id)))
            }
            paragraph
                .children
                .iter()
                .position(|child| matches!(child, XmlNode::Element(child) if holds(child, run_id)))
                .or(Some(paragraph.children.len()))
        }
        let anchor =
            |raw: &mut crate::docx_xml::DocxXmlDocument, element: &str, with_name: bool| {
                let mut attributes = vec![XmlAttribute {
                    name: "w:id".to_string(),
                    value: bookmark_id.to_string(),
                }];
                if with_name {
                    attributes.push(XmlAttribute {
                        name: "w:name".to_string(),
                        value: name.to_string(),
                    });
                }
                raw.create_element(element, attributes, Vec::new())
            };
        let end_index = child_index(raw, end_paragraph_id, end_run_id)
            .ok_or_else(|| "bookmark paragraph XML is unavailable".to_string())?;
        let end_node = anchor(raw, "w:bookmarkEnd", false);
        raw.insert_node(end_paragraph_id, end_index, XmlNode::Element(end_node))
            .map_err(|error| error.to_string())?;
        let mut start_index = child_index(raw, start_paragraph_id, start_run_id)
            .ok_or_else(|| "bookmark paragraph XML is unavailable".to_string())?;
        if start_paragraph_id == end_paragraph_id && start_index > end_index {
            start_index = end_index;
        }
        // Never ahead of the paragraph's properties.
        if let Some(paragraph) = raw.element(start_paragraph_id) {
            let properties = paragraph.children.iter().position(
                |child| matches!(child, XmlNode::Element(element) if element.name == "w:pPr"),
            );
            if let Some(properties) = properties {
                start_index = start_index.max(properties + 1);
            }
        }
        let start_node = anchor(raw, "w:bookmarkStart", true);
        raw.insert_node(
            start_paragraph_id,
            start_index,
            XmlNode::Element(start_node),
        )
        .map_err(|error| error.to_string())?;
        raw.rebuild_index_for_subtree(start_paragraph_id);
        if end_paragraph_id != start_paragraph_id {
            raw.rebuild_index_for_subtree(end_paragraph_id);
        }
        self.document_mut()
            .ok_or_else(|| "document is unavailable".to_string())?
            .bookmarks
            .push(Bookmark {
                id: bookmark_id.to_string(),
                name: name.to_string(),
                start_paragraph: start_element,
                start_offset: start.offset,
                start_run,
                end_paragraph: end_element,
                end_offset: end.offset,
                end_run,
                start_nested: 0,
                end_nested: 0,
            });
        Ok(())
    }

    /// Where a bookmark ends, as [`Self::bookmark_position`] gives its start.
    pub fn bookmark_end_position(&self, name: &str) -> Option<TextPosition> {
        let bookmark = self
            .document
            .as_ref()?
            .bookmarks
            .iter()
            .find(|bookmark| bookmark.name == name)?;
        self.bookmark_end(bookmark, self.live_bookmark_markers().as_ref())
    }

    // ---- note separators ----------------------------------------------------

    /// Whether the footnotes' (or endnotes') separator — or, with
    /// `continuation`, the continuation separator — draws its rule: Word's
    /// 脚注の境界線 and 脚注の継続境界線, which can be emptied. A document
    /// without the note draws Word's default.
    pub fn note_separator_shown(&self, footnotes: bool, continuation: bool) -> bool {
        let wanted = if continuation {
            "continuationSeparator"
        } else {
            "separator"
        };
        let Some(document) = self.document.as_ref() else {
            return true;
        };
        let notes = if footnotes {
            &document.footnotes
        } else {
            &document.endnotes
        };
        notes
            .values()
            .find(|note| {
                note.note_type
                    .as_deref()
                    .is_some_and(|kind| kind.eq_ignore_ascii_case(wanted))
            })
            .is_none_or(|note| {
                note.body
                    .iter()
                    .filter_map(BodyElement::as_paragraph)
                    .flat_map(|paragraph| paragraph.runs.iter())
                    .any(|run| run.note_separator.is_some())
            })
    }

    /// The separators of a notes part this session wrote: they are in its
    /// XML and not in the model until the document is opened again.
    fn read_authored_separators(&mut self, kind: NoteKind) {
        let Some(notes) = self
            .resolve_existing_notes_part_path(kind)
            .ok()
            .and_then(|path| self.read_xml_part_content(&path))
            .and_then(|content| DocxXmlDocument::parse(&content).ok())
        else {
            return;
        };
        let attribute = |element: &XmlElement, name: &str| {
            element
                .attributes
                .iter()
                .find(|attribute| attribute.name == name)
                .map(|attribute| attribute.value.clone())
        };
        for node in &notes.root().children {
            let XmlNode::Element(element) = node else {
                continue;
            };
            let (Some(id), Some(note_type)) =
                (attribute(element, "w:id"), attribute(element, "w:type"))
            else {
                continue;
            };
            let separator = match note_type.as_str() {
                "separator" => crate::document::NoteSeparatorKind::Separator,
                "continuationSeparator" => {
                    crate::document::NoteSeparatorKind::ContinuationSeparator
                }
                _ => continue,
            };
            let mut rule = blank_run("");
            rule.note_separator = Some(separator);
            let note = crate::document::Note {
                id: id.clone(),
                note_type: Some(note_type),
                body: vec![BodyElement::from_paragraph(Paragraph {
                    runs: vec![rule],
                    properties: None,
                    node_id: None,
                    comment_ranges: Vec::new(),
                    comment_markers: Vec::new(),
                })],
            };
            if let Some(document) = self.document_mut() {
                let notes = match kind {
                    NoteKind::Footnote => &mut document.footnotes,
                    NoteKind::Endnote => &mut document.endnotes,
                };
                notes.entry(id).or_insert(note);
            }
        }
    }

    /// Draws a separator's rule again (`w:separator`,
    /// `w:continuationSeparator`), or empties the separator so none is
    /// drawn, as deleting the line in Word's notes pane does.
    pub fn set_note_separator_shown(
        &mut self,
        footnotes: bool,
        continuation: bool,
        shown: bool,
    ) -> Result<bool, String> {
        if self.note_separator_shown(footnotes, continuation) == shown {
            return Ok(false);
        }
        let kind = if footnotes {
            NoteKind::Footnote
        } else {
            NoteKind::Endnote
        };
        self.read_authored_separators(kind);
        let wanted = if continuation {
            "continuationSeparator"
        } else {
            "separator"
        };
        let id = self
            .document
            .as_ref()
            .and_then(|document| {
                let notes = if footnotes {
                    &document.footnotes
                } else {
                    &document.endnotes
                };
                notes.values().find(|note| {
                    note.note_type
                        .as_deref()
                        .is_some_and(|kind| kind.eq_ignore_ascii_case(wanted))
                })
            })
            .map(|note| note.id.clone())
            .ok_or_else(|| "the document has no such separator".to_string())?;
        let part = self.resolve_existing_notes_part_path(kind)?;
        let existing = self
            .read_xml_part_content(&part)
            .ok_or_else(|| format!("missing {part}"))?;
        let mut notes = DocxXmlDocument::parse(&existing).map_err(|error| error.to_string())?;
        let note_id = notes
            .root()
            .children
            .iter()
            .find_map(|child| match child {
                XmlNode::Element(element)
                    if element.name == kind.note_tag()
                        && element
                            .attributes
                            .iter()
                            .any(|attribute| attribute.name == "w:id" && attribute.value == id) =>
                {
                    Some(element.id)
                }
                _ => None,
            })
            .ok_or_else(|| "the separator's XML is unavailable".to_string())?;
        let spacing = notes.create_element(
            "w:spacing",
            vec![
                XmlAttribute {
                    name: "w:after".to_string(),
                    value: "0".to_string(),
                },
                XmlAttribute {
                    name: "w:line".to_string(),
                    value: "240".to_string(),
                },
                XmlAttribute {
                    name: "w:lineRule".to_string(),
                    value: "auto".to_string(),
                },
            ],
            Vec::new(),
        );
        let properties = notes.create_element("w:pPr", Vec::new(), vec![XmlNode::Element(spacing)]);
        let mut children = vec![XmlNode::Element(properties)];
        if shown {
            let rule = notes.create_element(
                if continuation {
                    "w:continuationSeparator"
                } else {
                    "w:separator"
                },
                Vec::new(),
                Vec::new(),
            );
            children.push(XmlNode::Element(notes.create_element(
                "w:r",
                Vec::new(),
                vec![XmlNode::Element(rule)],
            )));
        }
        let paragraph = notes.create_element("w:p", Vec::new(), children);
        let element = notes
            .element_mut(note_id)
            .ok_or_else(|| "the separator's XML is unavailable".to_string())?;
        element.children = vec![XmlNode::Element(paragraph)];
        notes.rebuild_index();
        let written = notes.to_string().map_err(|error| error.to_string())?;
        self.upsert_xml_part_content(&part, written);

        let mut runs = Vec::new();
        if shown {
            let mut rule = blank_run("");
            rule.note_separator = Some(if continuation {
                crate::document::NoteSeparatorKind::ContinuationSeparator
            } else {
                crate::document::NoteSeparatorKind::Separator
            });
            runs.push(rule);
        }
        let paragraph = Paragraph {
            runs,
            properties: Some(ParagraphProperties {
                spacing: Some(Spacing {
                    after: Some(0.0),
                    ..Spacing::default()
                }),
                ..ParagraphProperties::default()
            }),
            node_id: None,
            comment_ranges: Vec::new(),
            comment_markers: Vec::new(),
        };
        let document = self
            .document_mut()
            .ok_or_else(|| "document is unavailable".to_string())?;
        let notes = if footnotes {
            &mut document.footnotes
        } else {
            &mut document.endnotes
        };
        if let Some(note) = notes.get_mut(&id) {
            note.body = vec![BodyElement::from_paragraph(paragraph)];
        }
        Ok(true)
    }

    // ---- body elements ------------------------------------------------------

    /// The top-level body element (paragraph or table) a body paragraph
    /// surface belongs to.
    pub fn body_element_of(&self, surface: usize) -> Option<usize> {
        match self.paragraph_surfaces.get(surface)? {
            ParagraphSurface::Body { path } => match path.first()? {
                PathEntry::Element(index) => Some(*index),
                _ => None,
            },
            _ => None,
        }
    }

    /// The first paragraph surface of a top-level body element.
    pub fn body_element_surface(&self, element: usize) -> Option<usize> {
        self.paragraph_surfaces.iter().position(|surface| {
            matches!(surface, ParagraphSurface::Body { path }
                if path.first() == Some(&PathEntry::Element(element)))
        })
    }

    /// [`Self::body_element_surface`], or that of the nearest element before it
    /// that has one: a block equation has none.
    pub(crate) fn surface_at_or_before_element(&self, element: usize) -> usize {
        (0..=element)
            .rev()
            .find_map(|element| self.body_element_surface(element))
            .unwrap_or(0)
    }

    /// How many top-level body elements the document has.
    pub fn body_element_count(&self) -> usize {
        self.document
            .as_ref()
            .and_then(|document| document.body.as_ref())
            .map_or(0, |body| body.elements.len())
    }

    // ---- inline fields -----------------------------------------------------

    /// Puts a field at a rendered caret: a hidden marker (`XE`, `TA`, `TC`)
    /// or a field showing `display` (`CITATION`, `STYLEREF`), formatted like
    /// the text before it. Returns the caret after it.
    pub fn insert_inline_field(
        &mut self,
        at: TextPosition,
        instruction: &str,
        display: &str,
    ) -> Result<SelectionRange, String> {
        self.insert_inline_field_with_location(at, instruction, display)
            .map(|(caret, _)| caret)
    }

    /// Also identifies the inserted run before a generated block can move it.
    pub(crate) fn insert_inline_field_with_location(
        &mut self,
        at: TextPosition,
        instruction: &str,
        display: &str,
    ) -> Result<(SelectionRange, (usize, usize)), String> {
        let instruction = instruction.trim();
        let hidden = authored_marker_field(instruction);
        if !hidden && !authored_result_field(instruction) {
            return Err(format!(
                "{} fields are not authored here",
                field_name(instruction)
            ));
        }
        if !instruction.chars().all(Self::is_printable_xml_character) {
            return Err(
                "field instructions must contain only printable XML characters".to_string(),
            );
        }
        Self::validate_field_text(display)?;
        // A note takes a reference, and no entry of an index or a table.
        if !self.is_body_paragraph_surface(at.paragraph)
            && (hidden || !self.is_note_paragraph_surface(at.paragraph))
        {
            return Err("the field cannot be inserted here".to_string());
        }
        let model = self.rendered_to_model_text_position(at);
        self.validate_text_position_boundary(model)?;
        let mut properties = self
            .paragraph(model.paragraph)
            .and_then(|paragraph| Self::formatting_carrier_run_near_offset(paragraph, model.offset))
            .and_then(|run| run.properties)
            .unwrap_or_default();
        if hidden {
            properties.vanish = Some(true);
        }
        let text = if hidden {
            String::new()
        } else {
            display.to_string()
        };
        let kind = if hidden {
            RunFieldKind::NonDisplay {
                instruction: instruction.to_string(),
            }
        } else {
            RunFieldKind::Unsupported {
                instruction: instruction.to_string(),
            }
        };
        self.open_simple_field_at(model);
        let revision = self.recorded_insertion();
        let zero_width = self.begin_run_edit(model.paragraph);
        let paragraph = self
            .paragraph_mut(model.paragraph)
            .ok_or_else(|| "field paragraph is unavailable".to_string())?;
        let tail = split_runs_at_preserving_source(&mut paragraph.runs, model.offset, &zero_width);
        let mut run = blank_run("");
        run.revision = revision;
        run.properties = Some(properties);
        run.field = Some(RunField::new(kind));
        if !hidden {
            run.set_field_result(&text);
            if let Some(field) = run.field.as_mut() {
                field.resolved_value = Some(text.clone());
            }
        }
        let run_index = paragraph.runs.len();
        paragraph.runs.push(run);
        paragraph.runs.extend(tail);
        rebase_comment_anchors_for_edit(paragraph, model.offset, model.offset, text.len());
        self.sync_inserted_field(model.paragraph);
        // A recorded field has its code before its result.
        let runs = &self
            .paragraph(model.paragraph)
            .ok_or("the field is unavailable")?
            .runs;
        let run_index = (run_index..runs.len())
            .find(|&index| runs[index].field.is_some())
            .ok_or("the field is unavailable")?;
        let after = TextPosition::new(model.paragraph, model.offset + text.len());
        Ok((
            SelectionRange::collapsed(self.model_to_rendered_text_position(after)),
            (model.paragraph, run_index),
        ))
    }

    /// Every field named `name` (`CITATION`, `XE`, `TA`, …) in the body,
    /// headers and notes left out, in document order.
    pub fn inline_fields(&self, name: &str) -> Vec<InlineField> {
        self.inline_fields_with_locks(name, false)
    }

    /// Catalog references remain in use even when their saved result is locked.
    pub fn inline_fields_including_locked(&self, name: &str) -> Vec<InlineField> {
        self.inline_fields_with_locks(name, true)
    }

    fn inline_fields_with_locks(&self, name: &str, include_locked: bool) -> Vec<InlineField> {
        let name = name.to_ascii_uppercase();
        let mut fields = Vec::new();
        for paragraph in 0..self.paragraph_count() {
            if !self.is_body_paragraph_surface(paragraph) {
                continue;
            }
            let Some(model) = self.paragraph(paragraph) else {
                continue;
            };
            for (index, run) in model.runs.iter().enumerate() {
                let instruction = match run.field.as_ref().map(|field| {
                    if include_locked {
                        field.kind.base_kind()
                    } else {
                        &field.kind
                    }
                }) {
                    Some(RunFieldKind::NonDisplay { instruction })
                    | Some(RunFieldKind::Unsupported { instruction }) => instruction,
                    _ => continue,
                };
                if field_name(instruction) != name {
                    continue;
                }
                let text = run.saved_result().to_string();
                fields.push(InlineField {
                    paragraph,
                    run: index,
                    instruction: instruction.trim().to_string(),
                    text,
                });
            }
        }
        fields
    }

    /// Changes what an inline field shows, and its instruction when given:
    /// a citation set in another style, a chapter number brought up to date.
    pub fn set_inline_field(
        &mut self,
        paragraph: usize,
        run: usize,
        instruction: Option<&str>,
        text: &str,
    ) -> Result<(), String> {
        if instruction.is_some_and(|value| !value.chars().all(Self::is_printable_xml_character)) {
            return Err(
                "field instructions must contain only printable XML characters".to_string(),
            );
        }
        Self::validate_field_text(text)?;
        let source = (self.paragraph(paragraph))
            .and_then(|own| own.runs.get(run)?.field.as_ref()?.source_field_id);
        let is_simple = source
            .and_then(|source| self.paragraph_tree(paragraph)?.element(source))
            .is_some_and(|element| element.name == "w:fldSimple");
        let model = self
            .paragraph_mut(paragraph)
            .ok_or_else(|| "field paragraph is unavailable".to_string())?;
        let target = model
            .runs
            .get_mut(run)
            .ok_or_else(|| "field run is unavailable".to_string())?;
        let field = target
            .field
            .as_mut()
            .ok_or_else(|| "the run holds no field".to_string())?;
        let locked = field.kind.is_locked();
        if let Some(instruction) = instruction {
            fn replace_instruction(
                kind: &mut RunFieldKind,
                instruction: &str,
            ) -> Result<(), String> {
                match kind {
                    RunFieldKind::Locked { kind } => {
                        replace_instruction(std::rc::Rc::make_mut(kind), instruction)
                    }
                    RunFieldKind::Formatted {
                        kind,
                        instruction: current,
                    } => {
                        replace_instruction(std::rc::Rc::make_mut(kind), instruction)?;
                        *current = instruction.trim().into();
                        Ok(())
                    }
                    RunFieldKind::NonDisplay {
                        instruction: current,
                    }
                    | RunFieldKind::Unsupported {
                        instruction: current,
                    } => {
                        *current = instruction.trim().to_string();
                        Ok(())
                    }
                    _ => Err("the field's instruction cannot be changed".to_string()),
                }
            }
            replace_instruction(&mut field.kind, instruction)?;
            // The element that names it holds the code it had.
            if is_simple {
                field.source_field_id = None;
            }
        }
        let hidden = matches!(field.kind.base_kind(), RunFieldKind::NonDisplay { .. });
        if !hidden && !locked {
            target.set_field_result(text);
        }
        // Written again from the model.
        target.node_id = None;
        target.text_node_id = None;
        target.revision_node_id = None;
        self.sync_paragraph_text_preserving_drawings(paragraph);
        Ok(())
    }

    /// Removes an inline field the host authored, with its result.
    pub fn delete_inline_field(&mut self, paragraph: usize, run: usize) -> Result<(), String> {
        let model = self
            .paragraph_mut(paragraph)
            .ok_or_else(|| "field paragraph is unavailable".to_string())?;
        if model
            .runs
            .get(run)
            .and_then(|run| run.field.as_ref())
            .is_none()
        {
            return Err("the run holds no field".to_string());
        }
        model.runs.remove(run);
        self.sync_paragraph_text_preserving_drawings(paragraph);
        Ok(())
    }

    // ---- field blocks ------------------------------------------------------

    /// Every field spanning whole body paragraphs, including content controls, in document
    /// order: tables of contents and of figures, indexes, tables of
    /// authorities, bibliographies.
    pub fn field_blocks(&self) -> Vec<FieldBlock> {
        let Some(raw) = self.raw_document.as_ref() else {
            return Vec::new();
        };
        let Some(body) = self.document.as_ref().and_then(|doc| doc.body.as_ref()) else {
            return Vec::new();
        };
        struct Frame {
            instruction: String,
            separated: bool,
            begin: usize,
        }
        let mut stack: Vec<Frame> = Vec::new();
        let mut ranges: Vec<(usize, usize, String)> = Vec::new();
        for (current, block) in body.elements.iter().enumerate() {
            let Some(element) = block
                .as_paragraph()
                .and_then(|paragraph| paragraph.node_id)
                .and_then(|id| raw.element(id))
            else {
                continue;
            };
            Self::visit_field_markers(element, &mut |marker| match marker {
                FieldMarker::Begin(_, _) => stack.push(Frame {
                    instruction: String::new(),
                    separated: false,
                    begin: current,
                }),
                FieldMarker::InstrText(text) => {
                    if let Some(top) = stack.last_mut() {
                        if !top.separated {
                            top.instruction.push_str(text);
                        }
                    }
                }
                FieldMarker::Separate => {
                    if let Some(top) = stack.last_mut() {
                        top.separated = true;
                    }
                }
                FieldMarker::End(_) => {
                    if let Some(frame) = stack.pop() {
                        // Only the outermost fields that open and close in
                        // different paragraphs, or own a paragraph of their
                        // own, are blocks.
                        if stack.is_empty() {
                            ranges.push((frame.begin, current, frame.instruction));
                        }
                    }
                }
            });
        }
        ranges
            .into_iter()
            .filter_map(|(start, end, instruction)| {
                let instruction = instruction.trim().to_string();
                if !Self::is_field_block_instruction(&instruction) {
                    return None;
                }
                Some(FieldBlock {
                    start: self.bookmark_surface_index(start)?,
                    end: self.bookmark_surface_index(end)?,
                    instruction,
                })
            })
            .collect()
    }

    /// Whether a field with this code can be a block of paragraphs.
    pub(super) fn is_field_block_instruction(instruction: &str) -> bool {
        let name = field_name(instruction);
        matches!(name.as_str(), "TOC" | "INDEX" | "TOA" | "BIBLIOGRAPHY")
    }

    /// The content controls and `w:customXml` in the paragraph of a block
    /// that hold all of its field, outermost first, each `w:sdt` with its
    /// `w:sdtContent`.
    pub(super) fn field_block_containers(&self, block: &FieldBlock) -> Vec<XmlNodeId> {
        let find = || {
            let raw = self.raw_document.as_ref()?;
            let paragraph = self.paragraph(block.start)?.node_id?;
            let mut markers = Vec::new();
            Self::visit_field_markers(raw.element(paragraph)?, &mut |marker| {
                if let FieldMarker::Begin(id, _) | FieldMarker::End(id) = marker {
                    markers.push(id);
                }
            });
            let around = |marker: XmlNodeId| {
                let mut containers: Vec<_> =
                    std::iter::successors(raw.parent_id(marker), |id| raw.parent_id(*id))
                        .take_while(|id| *id != paragraph)
                        .filter(|id| raw.element(*id).is_some_and(|e| e.name != "w:r"))
                        .collect();
                containers.reverse();
                containers
            };
            let containers = around(*markers.first()?);
            let holds_text_only = |id: &XmlNodeId| {
                raw.element(*id).is_some_and(|element| {
                    matches!(
                        element.name.as_str(),
                        "w:sdt" | "w:sdtContent" | "w:customXml"
                    )
                })
            };
            (around(*markers.last()?) == containers && containers.iter().all(holds_text_only))
                .then_some(containers)
        };
        if block.start != block.end {
            return Vec::new();
        }
        find().unwrap_or_default()
    }

    /// Gives a field block in inline content controls or `w:customXml` a
    /// paragraph of its own in them: one inside a paragraph holds no
    /// paragraph marks, and the block's lines do. What is beside a container
    /// in the paragraph keeps to the paragraphs before and after.
    fn lift_field_block(&mut self, block: &FieldBlock) -> Result<FieldBlock, String> {
        let containers = self.field_block_containers(block);
        if containers.is_empty() {
            return Ok(block.clone());
        }
        let unavailable = "the field block is unavailable";
        let ordinal = (self.field_blocks().iter())
            .position(|candidate| candidate == block)
            .ok_or(unavailable)?;
        let paragraph = (self.paragraph(block.start))
            .and_then(|paragraph| paragraph.node_id)
            .ok_or(unavailable)?;
        let mut rewrite: super::rewrite::XmlRewrite = Box::new(move |raw, _| {
            let parent = raw.parent_id(paragraph).ok_or(unavailable)?;
            let source = raw.element(paragraph).cloned().ok_or(unavailable)?;
            let mut lifted = paragraphs_around(&source, &source.children, &containers);
            keep_last_section_break(&mut lifted);
            let siblings = &mut raw.element_mut(parent).ok_or(unavailable)?.children;
            let at = (siblings.iter())
                .position(|node| matches!(node, XmlNode::Element(e) if e.id == paragraph))
                .ok_or(unavailable)?;
            siblings.splice(at..=at, lifted);
            Ok(super::rewrite::CaretAfter::Keep)
        });
        self.rewrite_document_xml(&mut rewrite)?;
        (self.field_blocks().into_iter().nth(ordinal)).ok_or_else(|| unavailable.into())
    }

    /// A paragraph's content before (or after) `marker`, retaining its
    /// run/hyperlink wrappers.
    pub(super) fn field_boundary_slice(
        raw: &DocxXmlDocument,
        paragraph: &XmlElement,
        marker: XmlNodeId,
        before: bool,
    ) -> Result<Vec<XmlNode>, String> {
        fn slice(parent: &XmlElement, path: &[usize], before: bool) -> Vec<XmlNode> {
            let Some((&index, rest)) = path.split_first() else {
                return Vec::new();
            };
            let mut result = if before {
                parent.children[..index].to_vec()
            } else {
                Vec::new()
            };
            if !rest.is_empty() {
                if let XmlNode::Element(child) = &parent.children[index] {
                    let mut fragment = child.clone();
                    fragment.children = slice(child, rest, before);
                    if fragment.children.iter().any(|node| {
                        !matches!(node,
                        XmlNode::Element(e) if e.name == "w:rPr")
                    }) {
                        if !before {
                            if let Some(properties) = child.children.iter().find(
                                |node| matches!(node, XmlNode::Element(e) if e.name == "w:rPr"),
                            ) {
                                fragment.children.insert(0, properties.clone());
                            }
                        }
                        result.push(XmlNode::Element(fragment));
                    }
                }
            }
            if !before {
                result.extend_from_slice(&parent.children[index + 1..]);
            }
            result.retain(|node| match node {
                XmlNode::Element(e) => !matches!(e.name.as_str(), "w:pPr" | "w:customXmlPr"),
                XmlNode::Text(text) => !text.trim().is_empty(),
                _ => true,
            });
            result
        }
        let paragraph_path = raw
            .path(paragraph.id)
            .ok_or("field paragraph XML is unavailable")?;
        let marker_path = raw.path(marker).ok_or("field marker XML is unavailable")?;
        let path = marker_path
            .as_slice()
            .strip_prefix(paragraph_path.as_slice())
            .ok_or("field marker is outside its paragraph")?;
        Ok(slice(paragraph, path, before))
    }

    /// Content outside the outer field that a regeneration moves to the new
    /// paragraphs. Bookmarks, comments and editing exceptions retain
    /// surrounding markers.
    fn field_boundary_content(
        raw: &DocxXmlDocument,
        paragraph: &XmlElement,
        marker: XmlNodeId,
        before: bool,
    ) -> Result<Vec<XmlNode>, String> {
        fn safe(node: &XmlNode) -> bool {
            match node {
                XmlNode::Text(_) => true,
                XmlNode::Element(e) => match e.name.as_str() {
                    "w:r" | "w:hyperlink" => e.children.iter().all(safe),
                    "w:rPr"
                    | "w:t"
                    | "w:tab"
                    | "w:br"
                    | "w:cr"
                    | "w:noBreakHyphen"
                    | "w:softHyphen"
                    | "w:proofErr"
                    | "w:bookmarkStart"
                    | "w:bookmarkEnd"
                    | "w:commentRangeStart"
                    | "w:commentRangeEnd"
                    | "w:commentReference"
                    | "w:permStart"
                    | "w:permEnd" => true,
                    _ => false,
                },
                _ => false,
            }
        }
        let content = Self::field_boundary_slice(raw, paragraph, marker, before)?;
        if !content.iter().all(safe) {
            return Err(
                "field regeneration cannot relocate surrounding range markers or objects".into(),
            );
        }
        Ok(content)
    }

    /// The outermost field's `end` in a paragraph that closes a block.
    pub(super) fn field_block_end_marker(&self, block: &FieldBlock) -> Option<XmlNodeId> {
        let raw = self.raw_document.as_ref()?;
        let mut depth = 0usize;
        let mut end = None;
        for index in block.start..=block.end {
            let paragraph = raw.element(self.paragraph(index)?.node_id?)?;
            Self::visit_field_markers(paragraph, &mut |marker| match marker {
                FieldMarker::Begin(..) => depth += 1,
                FieldMarker::End(id) => {
                    depth = depth.saturating_sub(1);
                    if depth == 0 {
                        end = Some(id);
                    }
                }
                _ => {}
            });
        }
        end
    }

    /// Whether the paragraph that closes a block shows none of its result:
    /// Word ends a block's last line with a paragraph mark and puts the
    /// field's end after it, at the start of the paragraph that follows,
    /// which is then the document's own and not the block's.
    pub(super) fn field_block_closes_in_next_paragraph(&self, block: &FieldBlock) -> bool {
        fn any(nodes: &[XmlNode], test: &dyn Fn(&XmlElement) -> bool) -> bool {
            nodes.iter().any(|node| match node {
                XmlNode::Element(element) => test(element) || any(&element.children, test),
                _ => false,
            })
        }
        let shows = |element: &XmlElement| match element.name.as_str() {
            "w:t" => element
                .children
                .iter()
                .any(|node| matches!(node, XmlNode::Text(text) if !text.is_empty())),
            "w:tab" | "w:ptab" | "w:br" | "w:cr" | "w:sym" | "w:instrText" | "w:drawing"
            | "w:pict" | "w:object" | "m:oMath" => true,
            _ => false,
        };
        if block.start == block.end {
            return false;
        }
        let (Some(raw), Some(marker)) = (
            self.raw_document.as_ref(),
            self.field_block_end_marker(block),
        ) else {
            return false;
        };
        let paragraph = |index| {
            self.paragraph(index)
                .and_then(|paragraph| paragraph.node_id)
                .and_then(|id| raw.element(id))
        };
        let Some(last) = paragraph(block.end) else {
            return false;
        };
        let Ok(before) = Self::field_boundary_slice(raw, last, marker, true) else {
            return false;
        };
        if !any(&before, &shows) {
            return true;
        }
        // Text typed at the start of that paragraph lands before the end
        // marker. It is no line of the table: those have a style of the
        // table's, are links, or have a tab or a page number.
        let links = |element: &XmlElement| {
            matches!(
                element.name.as_str(),
                "w:hyperlink" | "w:tab" | "w:ptab" | "w:instrText"
            )
        };
        block.name() == "TOC"
            && !self.is_table_of_contents_entry(block.end)
            && !any(&before, &links)
            && self.is_table_of_contents_entry(block.start)
    }

    fn field_boundary_text_len(nodes: &[XmlNode]) -> usize {
        nodes
            .iter()
            .map(|node| match node {
                XmlNode::Element(e) => match e.name.as_str() {
                    "w:t" => e
                        .children
                        .iter()
                        .map(|node| match node {
                            XmlNode::Text(text) => text.len(),
                            _ => 0,
                        })
                        .sum(),
                    "w:tab" | "w:br" | "w:cr" => 1,
                    "w:noBreakHyphen" => '\u{2011}'.len_utf8(),
                    "w:softHyphen" => '\u{00AD}'.len_utf8(),
                    "w:r" | "w:hyperlink" => Self::field_boundary_text_len(&e.children),
                    _ => 0,
                },
                _ => 0,
            })
            .sum()
    }

    /// Validate the replacement contract before deleting anything. Returns the
    /// outer field's lock state. Interior section breaks remain unsupported.
    pub(crate) fn validate_field_block(&self, block: &FieldBlock) -> Result<bool, String> {
        let invalid =
            "field regeneration requires whole paragraphs without interior section breaks";
        if !self
            .field_blocks()
            .iter()
            .any(|candidate| candidate == block)
        {
            return Err("the field block is unavailable".into());
        }
        let raw = self
            .raw_document
            .as_ref()
            .ok_or("document XML is unavailable")?;
        let paragraph = |surface| {
            self.paragraph(surface)
                .and_then(|p| p.node_id)
                .and_then(|id| raw.element(id))
                .ok_or("field paragraph XML is unavailable")
        };
        // The containers of the field stay around it.
        let containers = self.field_block_containers(block);
        if !containers.is_empty() {
            if self.revision_session().is_some() {
                return Err("splitting a paragraph around a field block is not recorded".into());
            }
            let controls = containers.iter().filter_map(|id| raw.element(*id));
            if !controls
                .clone()
                .all(super::content_controls::holds_paragraphs)
            {
                return Err(
                    "a content control that is locked, bound to data or not rich text cannot \
                     hold the paragraphs of a field block"
                        .into(),
                );
            }
            // The text on each side would be a numbered paragraph of its own,
            // and every number after them one higher.
            let source = paragraph(block.start)?;
            let lifted = paragraphs_around(source, &source.children, &containers);
            if text_paragraphs(&lifted) > 2
                && crate::fields::paragraph_numbers::paragraph_numbers(self)
                    .contains_key(&source.id)
            {
                return Err(
                    "splitting a numbered paragraph around a field block changes the numbers \
                     after it"
                        .into(),
                );
            }
        }
        let line = |surface| match containers.last() {
            Some(container) => raw.element(*container).ok_or("field XML is unavailable"),
            None => paragraph(surface),
        };
        let first = line(block.start)?;
        let last = line(block.end)?;
        let mut depth = 0usize;
        let mut outer_count = 0;
        let mut begin = None;
        let mut end = None;
        let mut locked = false;
        let mut malformed = false;
        for index in block.start..=block.end {
            Self::visit_field_markers(line(index)?, &mut |marker| match marker {
                FieldMarker::Begin(id, lock) => {
                    if depth == 0 {
                        outer_count += 1;
                        begin = Some(id);
                        locked = lock;
                    }
                    depth += 1;
                }
                FieldMarker::End(id) => {
                    if depth == 0 {
                        malformed = true;
                    } else {
                        depth -= 1;
                        if depth == 0 {
                            end = Some(id);
                        }
                    }
                }
                _ => {}
            });
        }
        if malformed
            || depth != 0
            || outer_count != 1
            || begin.is_none()
            || end.is_none()
            || (block.start..block.end).any(|index| {
                self.paragraph(index)
                    .and_then(|p| p.properties.as_ref())
                    .is_some_and(|p| p.section.is_some())
            })
        {
            return Err(invalid.into());
        }
        let prefix = Self::field_boundary_content(raw, first, begin.unwrap(), true)?;
        // A last paragraph that only closes the field stays: nothing in it
        // moves.
        let closed = self.field_block_closes_in_next_paragraph(block);
        let suffix = if closed {
            Vec::new()
        } else {
            Self::field_boundary_content(raw, last, end.unwrap(), false)?
        };
        fn ranges(element: &XmlElement, output: &mut Vec<(XmlNodeId, (&'static str, String))>) {
            let kind = match element.name.as_str() {
                "w:bookmarkStart" | "w:bookmarkEnd" => Some("bookmark"),
                "w:commentRangeStart" | "w:commentRangeEnd" | "w:commentReference" => {
                    Some("comment")
                }
                "w:permStart" | "w:permEnd" => Some("permission"),
                _ => None,
            };
            if let Some(kind) = kind {
                if let Some(id) = element.attributes.iter().find(|a| a.name == "w:id") {
                    output.push((element.id, (kind, id.value.clone())));
                }
            }
            for child in &element.children {
                if let XmlNode::Element(child) = child {
                    ranges(child, output);
                }
            }
        }
        let mut boundary = Vec::new();
        for node in prefix.iter().chain(&suffix) {
            if let XmlNode::Element(element) = node {
                ranges(element, &mut boundary);
            }
        }
        let boundary_nodes: HashSet<_> = boundary.iter().map(|(node, _)| *node).collect();
        let mut replaced = Vec::new();
        for index in block.start..=block.end - usize::from(closed) {
            ranges(line(index)?, &mut replaced);
        }
        let removed: Vec<_> = replaced
            .iter()
            .filter(|(node, _)| !boundary_nodes.contains(node))
            .collect();
        if !removed.is_empty() {
            let removed_nodes: HashSet<_> = removed.iter().map(|(node, _)| *node).collect();
            let removed_ids: HashSet<_> = removed
                .iter()
                .map(|(_, (kind, id))| (*kind, id.as_str()))
                .collect();
            let mut all = Vec::new();
            ranges(raw.root(), &mut all);
            if all.iter().any(|(node, (kind, id))| {
                !removed_nodes.contains(node) && removed_ids.contains(&(*kind, id.as_str()))
            }) {
                return Err(
                    "field regeneration cannot remove one end or reference of a surrounding range"
                        .into(),
                );
            }
        }
        Ok(locked)
    }

    /// Whether a block's field is locked (⌘F11), which updates leave alone.
    pub fn is_field_block_locked(&self, block: &FieldBlock) -> bool {
        let Some(paragraph) = self
            .raw_document
            .as_ref()
            .zip(self.paragraph(block.start).and_then(|start| start.node_id))
            .and_then(|(raw, id)| raw.element(id))
        else {
            return false;
        };
        let mut locked = None;
        Self::visit_field_markers(paragraph, &mut |marker| {
            if let FieldMarker::Begin(_, lock) = marker {
                locked.get_or_insert(lock);
            }
        });
        locked == Some(true)
    }

    /// Inserts a field block after a top-level body paragraph: the field
    /// opens in the first line and closes in the last. Returns the caret at
    /// the end of the block.
    pub fn insert_field_block(
        &mut self,
        after_paragraph: usize,
        instruction: &str,
        lines: &[FieldBlockLine],
    ) -> Result<SelectionRange, String> {
        let slot = self.block_slot_after(after_paragraph)?;
        self.recording_new_blocks(slot.body_index, |document| {
            document.insert_field_block_at(slot, instruction, lines)
        })
    }

    /// Replaces a field block's paragraphs with new ones under a new
    /// instruction, as updating the field does.
    pub fn replace_field_block(
        &mut self,
        block: &FieldBlock,
        instruction: &str,
        lines: &[FieldBlockLine],
    ) -> Result<SelectionRange, String> {
        let instruction = Self::validate_field_block_instruction(instruction)?;
        Self::validate_field_block_lines(lines)?;
        self.validate_field_block(block)?;
        let block = &self.lift_field_block(block)?;
        let prefix_bytes = if lines.len() <= 1 {
            let raw = self.raw_document.as_ref().unwrap();
            let first = raw
                .element(self.paragraph(block.start).unwrap().node_id.unwrap())
                .unwrap();
            let mut begin = None;
            Self::visit_field_markers(first, &mut |marker| {
                if let FieldMarker::Begin(id, _) = marker {
                    if begin.is_none() {
                        begin = Some(id);
                    }
                }
            });
            Self::field_boundary_text_len(&Self::field_boundary_content(
                raw,
                first,
                begin.unwrap(),
                true,
            )?)
        } else {
            0
        };
        let selection = self.replace_field_block_content(block, |document, slot| {
            document.insert_field_block_at(slot, instruction, lines)
        })?;
        let mut caret = self.rendered_to_model_text_position(selection.focus);
        caret.offset += prefix_bytes;
        Ok(SelectionRange::collapsed(
            self.model_to_rendered_text_position(caret),
        ))
    }

    /// Regenerate a block without dropping the section terminated by its last
    /// paragraph. Keep the raw properties too: header references and extension
    /// attributes are not all represented in the model.
    pub(super) fn replace_field_block_content<T>(
        &mut self,
        block: &FieldBlock,
        insert: impl FnOnce(&mut Self, FieldBlockSlot) -> Result<T, String>,
    ) -> Result<T, String> {
        self.validate_field_block(block)?;
        let block = &self.lift_field_block(block)?;
        // A last paragraph that only closes the field stays as it is.
        let closed = self.field_block_closes_in_next_paragraph(block);
        let block_end = block.end - usize::from(closed);
        let raw = self
            .raw_document
            .as_ref()
            .ok_or("document XML is unavailable")?;
        let first = raw
            .element(self.paragraph(block.start).unwrap().node_id.unwrap())
            .unwrap();
        let last = raw
            .element(self.paragraph(block_end).unwrap().node_id.unwrap())
            .unwrap();
        let mut depth = 0usize;
        let mut begin = None;
        let mut end_marker = None;
        for index in block.start..=block.end {
            let p = raw
                .element(self.paragraph(index).unwrap().node_id.unwrap())
                .unwrap();
            Self::visit_field_markers(p, &mut |marker| match marker {
                FieldMarker::Begin(id, _) => {
                    if depth == 0 {
                        begin = Some(id);
                    }
                    depth += 1;
                }
                FieldMarker::End(id) => {
                    depth -= 1;
                    if depth == 0 {
                        end_marker = Some(id);
                    }
                }
                _ => {}
            });
        }
        let prefix = Self::field_boundary_content(raw, first, begin.unwrap(), true)?;
        let suffix = if closed {
            Vec::new()
        } else {
            Self::field_boundary_content(raw, last, end_marker.unwrap(), false)?
        };
        let first_properties = first
            .children
            .iter()
            .find(|node| matches!(node, XmlNode::Element(e) if e.name == "w:pPr"))
            .cloned();
        let last_properties = last
            .children
            .iter()
            .find(|node| matches!(node, XmlNode::Element(e) if e.name == "w:pPr"))
            .cloned();

        let body_element =
            |document: &Self, surface: usize| match document.paragraph_surfaces.get(surface) {
                Some(ParagraphSurface::Body { path }) => match path.as_slice() {
                    [PathEntry::Element(index)] => Some(*index),
                    _ => None,
                },
                _ => None,
            };
        let start = body_element(self, block.start)
            .ok_or_else(|| "the field's first paragraph is unavailable".to_string())?;
        let end = body_element(self, block_end)
            .ok_or_else(|| "the field's last paragraph is unavailable".to_string())?;
        let location = self.field_block_xml_location(block.start, block_end)?;
        let ending = self.paragraph(block_end).unwrap();
        let section = ending.properties.as_ref().and_then(|p| p.section.clone());
        let raw_section = self.raw_document.as_ref().and_then(|raw| {
            Self::paragraph_section_properties_id(raw, ending.node_id?)
                .and_then(|id| raw.element(id).cloned())
        });
        let inserted = insertion_around(raw, begin.unwrap());
        // Resolve the original section before removing its terminating break.
        let tab_twips = self.field_tab_position_twips_at(start);
        let mut reserved_bookmarks: Vec<_> = self
            .document
            .as_ref()
            .unwrap()
            .bookmarks
            .iter()
            .filter(|_| !prefix.is_empty() || !suffix.is_empty())
            .filter(|bookmark| bookmark.start_paragraph >= start && bookmark.end_paragraph <= end)
            .cloned()
            .collect();
        self.remove_body_elements(start, end)?;
        let document = self.document_mut().ok_or("document is unavailable")?;
        let remaining = document.body.as_ref().unwrap().elements.len();
        // Boundary bookmarks are reattached after insertion. Reserve their IDs
        // and names while generating heading anchors, outside any real paragraph
        // so they cannot become anchors for an unrelated heading. XML reload
        // below replaces these temporary positions with the retained endpoints.
        for bookmark in &mut reserved_bookmarks {
            bookmark.start_paragraph = remaining;
            bookmark.end_paragraph = remaining;
        }
        document.bookmarks.extend(reserved_bookmarks);
        let slot = FieldBlockSlot {
            body_index: start,
            location: Some(location),
            tab_twips,
            closed,
        };
        let result = insert(self, slot)?;
        // The new result of a table still to be accepted is as new as it.
        if let Some(mark) = &inserted {
            let count = self.body_element_count() - remaining;
            self.mark_inserted_blocks(start, count, mark)?;
        }
        let body = self
            .document_mut()
            .and_then(|doc| doc.body.as_mut())
            .unwrap();
        let inserted = body
            .elements
            .len()
            .checked_sub(remaining)
            .filter(|count| *count > 0)
            .ok_or("no replacement field paragraphs were inserted")?;
        let last = body
            .elements
            .get_mut(start + inserted - 1)
            .and_then(BodyElement::as_paragraph_mut)
            .ok_or("the replacement field's last paragraph is unavailable")?;
        if section.is_some() {
            last.properties
                .get_or_insert_with(ParagraphProperties::default)
                .section = section;
        }
        let last_id = last.node_id;
        if let Some(raw_section) = raw_section {
            self.replace_paragraph_section_properties_raw(
                last_id.ok_or("the replacement field's paragraph XML is unavailable")?,
                raw_section,
            )?;
        }
        if let Some(document) = self.document_mut() {
            Self::rebuild_section_ranges(document);
        }
        if !prefix.is_empty() || !suffix.is_empty() {
            let first_id = self
                .document
                .as_ref()
                .unwrap()
                .body
                .as_ref()
                .unwrap()
                .elements[start]
                .as_paragraph()
                .unwrap()
                .node_id
                .unwrap();
            let last_id = last_id.ok_or("the replacement field's paragraph XML is unavailable")?;
            let mut rewrite: super::rewrite::XmlRewrite = Box::new(move |raw, _| {
                fn fresh(raw: &mut DocxXmlDocument, node: &mut XmlNode) {
                    if let XmlNode::Element(element) = node {
                        element.id = raw.allocate_node_id();
                        for child in &mut element.children {
                            fresh(raw, child);
                        }
                    }
                }
                fn properties(
                    raw: &mut DocxXmlDocument,
                    id: XmlNodeId,
                    original: &Option<XmlNode>,
                ) -> Result<(), String> {
                    let mut original = original.clone();
                    if let Some(node) = original.as_mut() {
                        fresh(raw, node);
                    }
                    let paragraph = raw
                        .element_mut(id)
                        .ok_or("replacement field XML is unavailable")?;
                    paragraph
                        .children
                        .retain(|node| !matches!(node, XmlNode::Element(e) if e.name == "w:pPr"));
                    if let Some(node) = original {
                        paragraph.children.insert(0, node);
                    }
                    Ok(())
                }
                if !prefix.is_empty() {
                    let mut first_properties = first_properties.clone();
                    if first_id != last_id {
                        if let Some(XmlNode::Element(properties)) = first_properties.as_mut() {
                            // A section break belongs only to the last generated
                            // paragraph, even when both boundaries shared a paragraph.
                            properties.children.retain(
                                |node| !matches!(node, XmlNode::Element(e) if e.name == "w:sectPr"),
                            );
                        }
                    }
                    properties(raw, first_id, &first_properties)?;
                }
                if !suffix.is_empty() {
                    properties(raw, last_id, &last_properties)?;
                }
                let mut prefix = prefix.clone();
                let mut suffix = suffix.clone();
                for node in prefix.iter_mut().chain(suffix.iter_mut()) {
                    fresh(raw, node);
                }
                let first = raw
                    .element_mut(first_id)
                    .ok_or("replacement field XML is unavailable")?;
                let at = usize::from(
                    matches!(first.children.first(), Some(XmlNode::Element(e)) if e.name == "w:pPr"),
                );
                first.children.splice(at..at, prefix);
                raw.element_mut(last_id)
                    .ok_or("replacement field XML is unavailable")?
                    .children
                    .extend(suffix);
                Ok(super::rewrite::CaretAfter::Keep)
            });
            self.rewrite_document_xml(&mut rewrite)?;
        }
        Ok(result)
    }

    /// Removes top-level body elements `start..=end` from the model and the
    /// XML, the bookmarks after them moved up.
    pub(crate) fn remove_body_elements(&mut self, start: usize, end: usize) -> Result<(), String> {
        let node_ids: Vec<Option<XmlNodeId>> = {
            let body = self
                .document
                .as_ref()
                .and_then(|document| document.body.as_ref())
                .ok_or_else(|| "document body is unavailable".to_string())?;
            (start..=end)
                .filter_map(|index| body.elements.get(index))
                .map(|element| {
                    element
                        .as_paragraph()
                        .and_then(|paragraph| paragraph.node_id)
                })
                .collect()
        };
        if let Some(raw) = self.raw_document.as_mut() {
            let sibling_range = (|| {
                let first_id = (*node_ids.first()?)?;
                let last_id = (*node_ids.last()?)?;
                let parent = raw.parent_id(first_id)?;
                if !node_ids
                    .iter()
                    .all(|id| id.and_then(|id| raw.parent_id(id)) == Some(parent))
                {
                    return None;
                }
                let first = *raw.path(first_id)?.as_slice().last()?;
                let last = *raw.path(last_id)?.as_slice().last()?;
                Some((parent, first, last))
            })();
            if let Some((parent, first, last)) = sibling_range {
                raw.remove_child_nodes(parent, &(first..=last).collect::<Vec<_>>())
                    .map_err(|error| error.to_string())?;
            } else if let Some((body_id, indices)) = Self::body_children_of(raw, start, end) {
                raw.remove_child_nodes(body_id, &indices)
                    .map_err(|error| error.to_string())?;
            } else {
                for node_id in node_ids.into_iter().flatten() {
                    if let Some(path) = raw.path(node_id) {
                        let _ = raw.remove_node(&path);
                    }
                }
            }
            raw.rebuild_index();
        }
        let removed = end + 1 - start;
        let document = self
            .document_mut()
            .ok_or_else(|| "document is unavailable".to_string())?;
        if let Some(body) = document.body.as_mut() {
            let end = (end + 1).min(body.elements.len());
            body.elements.drain(start.min(end)..end);
        }
        document.bookmarks.retain(|bookmark| {
            !(bookmark.start_paragraph >= start && bookmark.end_paragraph < start + removed)
        });
        for bookmark in &mut document.bookmarks {
            for index in [&mut bookmark.start_paragraph, &mut bookmark.end_paragraph] {
                if *index > start + removed - 1 {
                    *index -= removed;
                } else if *index >= start {
                    *index = start;
                }
            }
        }
        Self::rebuild_section_ranges(document);
        self.rebuild_paragraph_surfaces();
        Ok(())
    }

    fn insert_field_block_at(
        &mut self,
        slot: FieldBlockSlot,
        instruction: &str,
        lines: &[FieldBlockLine],
    ) -> Result<SelectionRange, String> {
        let instruction = Self::validate_field_block_instruction(instruction)?;
        self.insert_lines_at(slot, Some(instruction), lines)
    }

    /// `line` in the document's own built-in style: its id is looked up by
    /// the style's name and the style is added when the document has none.
    /// The style then sets the indents and weight the line would have had
    /// directly, as in Word's result.
    fn in_reference_style(&mut self, line: &FieldBlockLine) -> FieldBlockLine {
        let mut line = line.clone();
        let Some(id) = line.style.as_deref() else {
            return line;
        };
        if id == "Bibliography" {
            line.style = self
                .styles_part
                .as_ref()
                .and_then(|styles| styles.resolve_paragraph_style_id(id))
                .map(str::to_string);
        } else if id == "Heading1" {
            if let Some(own) = self.ensure_builtin_paragraph_style("heading 1") {
                line.style = Some(own);
            }
        } else if let Some(own) =
            ReferenceStyle::from_western_id(id).and_then(|style| self.ensure_reference_style(style))
        {
            line = FieldBlockLine {
                style: Some(own),
                indent: 0.0,
                hanging: 0.0,
                bold: false,
                space_before: 0.0,
                ..line
            };
        }
        line
    }

    /// Plain paragraphs after a top-level body paragraph, set as a field
    /// block's lines are: a heading over one. Returns the caret at the end
    /// of the last.
    pub fn insert_lines(
        &mut self,
        after_paragraph: usize,
        lines: &[FieldBlockLine],
    ) -> Result<SelectionRange, String> {
        let slot = self.block_slot_after(after_paragraph)?;
        self.insert_new_lines_at(slot, lines)
    }

    fn insert_new_lines_at(
        &mut self,
        slot: FieldBlockSlot,
        lines: &[FieldBlockLine],
    ) -> Result<SelectionRange, String> {
        self.recording_new_blocks(slot.body_index, |document| {
            document.insert_lines_at(slot, None, lines)
        })
    }

    /// A paragraph that can take section breaks where a block after
    /// `after_paragraph` goes: that one, or a new empty one after the control
    /// around it that takes no new paragraphs.
    // The renderer-free document crate has no caller.
    #[allow(dead_code)]
    pub(crate) fn paragraph_for_sections_after(
        &mut self,
        after_paragraph: usize,
    ) -> Result<usize, String> {
        let Some(element) = self.element_in_refusing_control(after_paragraph) else {
            return Ok(after_paragraph);
        };
        let slot = self.block_slot_beside(element);
        let added = self.insert_new_lines_at(slot, &[FieldBlockLine::default()])?;
        Ok(added.normalized().0.paragraph)
    }

    /// Leaves a paragraph nothing of its own but the section it ends: the
    /// empty ones a section break splits off a heading are not headings.
    // The renderer-free document crate has no caller.
    #[allow(dead_code)]
    pub(crate) fn clear_paragraph_formatting(&mut self, surface: usize) {
        let Some(paragraph) = self.paragraph_mut(surface) else {
            return;
        };
        // Its section break stays, and the record of who added the paragraph.
        let old = paragraph.properties.take().unwrap_or_default();
        paragraph.properties = Some(ParagraphProperties {
            section: old.section,
            mark_revision: old.mark_revision,
            ..ParagraphProperties::default()
        });
        let node = paragraph.node_id;
        let mut filled = paragraph.clone();
        self.fill_load_defaults(&mut filled);
        if let Some(paragraph) = self.paragraph_mut(surface) {
            *paragraph = filled;
        }
        let is_recorded = self.revision_session().is_some();
        let element = node.and_then(|id| self.raw_document.as_mut()?.element_mut(id));
        for child in element.into_iter().flat_map(|e| e.children.iter_mut()) {
            if let XmlNode::Element(properties) = child {
                if properties.name == "w:pPr" {
                    properties.children.retain_mut(|node| match node {
                        XmlNode::Element(e) if e.name == "w:rPr" => {
                            e.children.retain(|node| {
                                matches!(node, XmlNode::Element(e)
                                    if matches!(e.name.as_str(), "w:ins" | "w:del"))
                            });
                            !e.children.is_empty()
                        }
                        // A rejection still gives back what a recorded
                        // change says was there.
                        XmlNode::Element(e) => {
                            e.name == "w:sectPr" || (is_recorded && e.name == "w:pPrChange")
                        }
                        _ => false,
                    });
                }
            }
        }
    }

    /// The outermost content control around a body element that takes no new
    /// paragraphs: one that is locked, bound to data or not rich text.
    pub(super) fn control_refusing_blocks(&self, element: usize) -> Option<XmlNodeId> {
        let raw = self.raw_document.as_ref()?;
        let path = raw.path(self.body_element_id(element)?)?;
        let mut ancestor = raw.root();
        for &position in path.as_slice() {
            if !super::content_controls::holds_paragraphs(ancestor) {
                return Some(ancestor.id);
            }
            let XmlNode::Element(child) = ancestor.children.get(position)? else {
                return None;
            };
            ancestor = child;
        }
        None
    }

    /// The body element holding `paragraph`, a table counting for what is in
    /// it, when a control around that element takes no new paragraphs.
    fn element_in_refusing_control(&self, paragraph: usize) -> Option<usize> {
        let element = Self::surface_body_element(self.paragraph_surfaces.get(paragraph)?)?;
        self.control_refusing_blocks(element).map(|_| element)
    }

    fn body_element_id(&self, element: usize) -> Option<XmlNodeId> {
        match self
            .document
            .as_ref()?
            .body
            .as_ref()?
            .elements
            .get(element)?
        {
            BodyElement::Paragraph(paragraph) => paragraph.node_id,
            BodyElement::Table(table) => table.node_id,
            BodyElement::Math(_) => None,
        }
    }

    /// Where a new block goes beside a body element, before it or after it,
    /// in the body and in the XML the element is in. A control that takes no
    /// new paragraphs keeps its content: the block goes beside the control.
    pub(super) fn block_place(
        &self,
        element: usize,
        after: bool,
    ) -> (usize, Option<(XmlNodeId, usize)>) {
        let beside = element + usize::from(after);
        let place = || {
            let raw = self.raw_document.as_ref()?;
            let control = self.control_refusing_blocks(element);
            let node = control.or_else(|| self.body_element_id(element))?;
            let beside = match control {
                None => beside,
                Some(control) => {
                    let control = raw.path(control)?;
                    let inside = |element: &usize| {
                        self.body_element_id(*element)
                            .and_then(|id| raw.path(id))
                            .is_some_and(|path| path.as_slice().starts_with(control.as_slice()))
                    };
                    if after {
                        (element..).take_while(inside).last()? + 1
                    } else {
                        (0..=element).rev().take_while(inside).last()?
                    }
                }
            };
            let (parent, position) = raw.parent_with_child_position(node)?;
            // The end of a range that ends with the element stays beside it.
            let ends = |node: &XmlNode| {
                matches!(node, XmlNode::Element(node)
                    if super::table_wrappers::range_key(node).is_some_and(|(_, start, _)| !start))
            };
            let behind = parent.children[position + 1..]
                .iter()
                .take_while(|node| ends(node));
            let position = if after {
                position + 1 + behind.count()
            } else {
                position
            };
            Some((beside, (parent.id, position)))
        };
        match place() {
            Some((beside, location)) => (beside, Some(location)),
            None => (beside, None),
        }
    }

    /// The place right after a top-level body paragraph.
    fn block_slot_after(&self, after_paragraph: usize) -> Result<FieldBlockSlot, String> {
        match self.top_level_body_index(after_paragraph) {
            Some(element) => Ok(self.block_slot_beside(element)),
            None if self.paragraph_count() == 0 => Ok(self.block_slot(0, None)),
            None => Err("blocks go after top-level body paragraphs".to_string()),
        }
    }

    /// The place after a body element, or after the control around it that
    /// takes no new paragraphs.
    fn block_slot_beside(&self, element: usize) -> FieldBlockSlot {
        let (body_index, location) = self.block_place(element, true);
        self.block_slot(body_index, location)
    }

    fn block_slot(
        &self,
        body_index: usize,
        location: Option<(XmlNodeId, usize)>,
    ) -> FieldBlockSlot {
        FieldBlockSlot {
            body_index,
            location,
            tab_twips: self.field_tab_position_twips_at(body_index),
            closed: false,
        }
    }

    /// Inserts `lines` as top-level paragraphs, the result of a field with
    /// `instruction` when there is one.
    fn insert_lines_at(
        &mut self,
        slot: FieldBlockSlot,
        instruction: Option<&str>,
        lines: &[FieldBlockLine],
    ) -> Result<SelectionRange, String> {
        let FieldBlockSlot {
            body_index,
            location,
            tab_twips,
            closed,
        } = slot;
        Self::validate_field_block_lines(lines)?;
        // An empty result still needs a paragraph to hold the field.
        let placeholder = [FieldBlockLine::default()];
        let lines = if lines.is_empty() {
            &placeholder[..]
        } else {
            lines
        };
        let lines: Vec<FieldBlockLine> = lines
            .iter()
            .map(|line| self.in_reference_style(line))
            .collect();
        let mut xml = String::from(
            "<w:document xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\"><w:body>",
        );
        for (index, line) in lines.iter().enumerate() {
            let leader = line.leader.as_deref().unwrap_or("dot");
            let tabbed = line.page.is_some() && line.separator.is_none();
            let mut properties = String::new();
            if let Some(style) = &line.style {
                properties.push_str(&format!("<w:pStyle w:val=\"{}\"/>", xml_escape_attr(style)));
            }
            if tabbed {
                properties.push_str(&format!(
                    "<w:tabs><w:tab w:val=\"right\" w:leader=\"{leader}\" w:pos=\"{tab_twips}\"/></w:tabs>"
                ));
            }
            if line.space_before != 0.0 {
                properties.push_str(&format!(
                    "<w:spacing w:before=\"{}\"/>",
                    (line.space_before * 20.0).round() as i64
                ));
            }
            if line.indent != 0.0 || line.hanging != 0.0 {
                properties.push_str(&format!(
                    "<w:ind w:left=\"{}\"{}/>",
                    (line.indent * 20.0).round() as i64,
                    if line.hanging != 0.0 {
                        format!(" w:hanging=\"{}\"", (line.hanging * 20.0).round() as i64)
                    } else {
                        String::new()
                    }
                ));
            }
            if line.centered {
                properties.push_str("<w:jc w:val=\"center\"/>");
            }
            let begin = match instruction.filter(|_| index == 0) {
                Some(instruction) => format!(
                    "<w:r><w:fldChar w:fldCharType=\"begin\" w:dirty=\"true\"/></w:r>\
                     <w:r><w:instrText xml:space=\"preserve\"> {} </w:instrText></w:r>\
                     <w:r><w:fldChar w:fldCharType=\"separate\"/></w:r>",
                    xml_escape_text(instruction).replace(
                        '\t',
                        "</w:instrText><w:tab/><w:instrText xml:space=\"preserve\">"
                    )
                ),
                None => String::new(),
            };
            let end = if instruction.is_some() && index + 1 == lines.len() && !closed {
                "<w:r><w:fldChar w:fldCharType=\"end\"/></w:r>"
            } else {
                ""
            };
            let bold = if line.bold { "<w:b/>" } else { "" };
            let mut content = format!(
                "<w:r><w:rPr>{bold}<w:noProof/></w:rPr><w:t xml:space=\"preserve\">{}</w:t></w:r>",
                xml_escape_text(&line.text)
            );
            if let Some(page) = &line.page {
                match &line.separator {
                    None => content.push_str("<w:r><w:rPr><w:noProof/></w:rPr><w:tab/></w:r>"),
                    Some(separator) => content.push_str(&format!(
                        "<w:r><w:rPr><w:noProof/></w:rPr><w:t xml:space=\"preserve\">{}</w:t></w:r>",
                        xml_escape_text(separator)
                    )),
                }
                content.push_str(&format!(
                    "<w:r><w:rPr><w:noProof/></w:rPr><w:t xml:space=\"preserve\">{}</w:t></w:r>",
                    xml_escape_text(page)
                ));
            }
            xml.push_str(&format!(
                "<w:p><w:pPr>{properties}<w:rPr><w:noProof/></w:rPr></w:pPr>{begin}{content}{end}</w:p>"
            ));
        }
        xml.push_str("</w:body></w:document>");
        let raw_paragraphs = Self::parse_body_paragraph_nodes(&xml)?;
        if raw_paragraphs.len() != lines.len() {
            return Err("failed to build the field's paragraphs".to_string());
        }
        let model_paragraphs = self.read_generated_paragraphs(&xml)?;
        if model_paragraphs.len() != lines.len() {
            return Err("failed to build the field's paragraphs".to_string());
        }
        let count = lines.len();
        {
            let document = self
                .document_mut()
                .ok_or_else(|| "document is unavailable".to_string())?;
            let body = document
                .body
                .as_mut()
                .ok_or_else(|| "document body is unavailable".to_string())?;
            if body_index > body.elements.len() {
                return Err("the insertion point is unavailable".to_string());
            }
            for (offset, paragraph) in model_paragraphs.into_iter().enumerate() {
                body.elements
                    .insert(body_index + offset, BodyElement::from_paragraph(paragraph));
            }
            for bookmark in &mut document.bookmarks {
                if bookmark.start_paragraph >= body_index {
                    bookmark.start_paragraph += count;
                }
                if bookmark.end_paragraph >= body_index {
                    bookmark.end_paragraph += count;
                }
            }
            Self::rebuild_section_ranges(document);
        }
        let inserted = self.insert_toc_xml_at(body_index, raw_paragraphs, location)?;
        if let Some(body) = self
            .document_mut()
            .and_then(|document| document.body.as_mut())
        {
            for (offset, node_id) in inserted.into_iter().enumerate() {
                if let Some(BodyElement::Paragraph(paragraph)) =
                    body.elements.get_mut(body_index + offset)
                {
                    paragraph.node_id = node_id;
                }
            }
        }
        self.rebuild_paragraph_surfaces();
        for element in body_index..body_index + count {
            if let Some(index) = self.bookmark_surface_index(element) {
                self.name_runs(index);
            }
        }
        let last = self
            .bookmark_surface_index(body_index + count - 1)
            .ok_or_else(|| "the inserted paragraphs are unavailable".to_string())?;
        let end = self
            .paragraph(last)
            .map(paragraph_text_len)
            .unwrap_or_default();
        Ok(SelectionRange::collapsed(
            self.model_to_rendered_text_position(TextPosition::new(last, end)),
        ))
    }

    fn validate_field_block_instruction(instruction: &str) -> Result<&str, String> {
        let instruction = instruction.trim();
        let allowed = |ch| ch == '\t' || Self::is_printable_xml_character(ch);
        if instruction.is_empty() || !instruction.chars().all(allowed) {
            return Err("the field needs a printable instruction".to_string());
        }
        Ok(instruction)
    }

    fn validate_field_block_lines(lines: &[FieldBlockLine]) -> Result<(), String> {
        for line in lines {
            if let Some(leader) = line.leader.as_deref() {
                Self::validate_tab_leader(leader)?;
            }
            for text in [
                Some(line.text.as_str()),
                line.page.as_deref(),
                line.separator.as_deref(),
                line.leader.as_deref(),
                line.style.as_deref(),
            ]
            .into_iter()
            .flatten()
            {
                Self::validate_field_text(text)?;
            }
        }
        Ok(())
    }

    // ---- moving top-level blocks ------------------------------------------

    /// The body and the children of its XML that hold the blocks `start..=end`
    /// and no others.
    fn body_children_of(
        raw: &DocxXmlDocument,
        start: usize,
        end: usize,
    ) -> Option<(XmlNodeId, Vec<usize>)> {
        let body_id = Self::find_body_element_id(raw)?;
        let first = Self::body_child_insert_index(raw, body_id, start)?;
        let children = &raw.element(body_id)?.children;
        let mut missing = end + 1 - start;
        let mut indices = Vec::new();
        for (index, child) in children.iter().enumerate().skip(first) {
            missing = missing.checked_sub(Self::body_block_count(child))?;
            indices.push(index);
            if missing == 0 {
                return Some((body_id, indices));
            }
        }
        None
    }

    /// Moves top-level body elements `start..=end` to stand before element
    /// `before` (counted before the move; the body's length puts them
    /// last), as the navigation pane moves a heading with its section.
    pub fn move_body_elements(
        &mut self,
        start: usize,
        end: usize,
        before: usize,
    ) -> Result<(), String> {
        let length = self
            .document
            .as_ref()
            .and_then(|document| document.body.as_ref())
            .map_or(0, |body| body.elements.len());
        if start > end || end >= length || before > length {
            return Err("the blocks to move are out of range".to_string());
        }
        if (start..=end + 1).contains(&before) {
            return Ok(());
        }
        self.ensure_roundtrip_xml()
            .map_err(|error| error.to_string())?;
        let count = end + 1 - start;
        // Where each old index lands.
        let moved = |index: usize| -> usize {
            if (start..=end).contains(&index) {
                if before < start {
                    before + (index - start)
                } else {
                    before - count + (index - start)
                }
            } else if before < start && index >= before && index < start {
                index + count
            } else if before > end && index > end && index < before {
                index - count
            } else {
                index
            }
        };
        if let Some(raw) = self.raw_document.as_mut() {
            let body_id = Self::find_body_element_id(raw)
                .ok_or_else(|| "failed to find w:body in raw xml".to_string())?;
            let (_, indices) = Self::body_children_of(raw, start, end)
                .ok_or_else(|| "the blocks are part of a content control".to_string())?;
            let last = indices[indices.len() - 1];
            let target = Self::body_child_insert_index(raw, body_id, before)
                .ok_or_else(|| "the destination's XML is unavailable".to_string())?;
            let nodes = raw
                .remove_child_nodes(body_id, &indices)
                .map_err(|error| error.to_string())?;
            let target = if target > last {
                target - indices.len()
            } else {
                target
            };
            for (offset, node) in nodes.into_iter().enumerate() {
                raw.insert_node_preserving_ids(body_id, target + offset, node)
                    .map_err(|error| error.to_string())?;
            }
            raw.rebuild_index();
        }
        let document = self
            .document_mut()
            .ok_or_else(|| "document is unavailable".to_string())?;
        if let Some(body) = document.body.as_mut() {
            let block: Vec<BodyElement> = body.elements.drain(start..=end).collect();
            let at = if before > end { before - count } else { before };
            for (offset, element) in block.into_iter().enumerate() {
                body.elements.insert(at + offset, element);
            }
        }
        for bookmark in &mut document.bookmarks {
            bookmark.start_paragraph = moved(bookmark.start_paragraph);
            bookmark.end_paragraph = moved(bookmark.end_paragraph);
        }
        for field in &mut document.toc_entry_fields {
            field.paragraph = moved(field.paragraph);
        }
        Self::rebuild_section_ranges(document);
        document.resolve_structural_fields();
        self.rebuild_paragraph_surfaces();
        Ok(())
    }

    // ---- the bibliography's catalog -----------------------------------------

    /// The bibliography style the catalog names (`StyleName`, `APA`), when
    /// the document has a catalog.
    pub fn bibliography_style(&self) -> Option<String> {
        let path = self.bibliography_sources_part_path()?;
        let xml = self.read_xml_part_content(&path)?;
        let parsed = DocxXmlDocument::parse(&xml).ok()?;
        parsed
            .root()
            .attributes
            .iter()
            .find(|attribute| attribute.name == "StyleName")
            .map(|attribute| attribute.value.clone())
    }

    /// Sets the catalog's style — `StyleName` and the `SelectedStyle`
    /// stylesheet Word applies — creating the catalog's root when the
    /// document has no sources yet is left to the first source.
    pub fn set_bibliography_style(
        &mut self,
        style_name: &str,
        selected_style: &str,
    ) -> Result<(), String> {
        Self::validate_field_text(style_name)?;
        Self::validate_field_text(selected_style)?;
        let path = self
            .bibliography_sources_part_path()
            .ok_or_else(|| "the document has no sources".to_string())?;
        let xml = self
            .read_xml_part_content(&path)
            .ok_or_else(|| "bibliography source part is unavailable".to_string())?;
        let mut parsed = DocxXmlDocument::parse(&xml).map_err(|error| error.to_string())?;
        let root_id = parsed.root().id;
        let root = parsed
            .element_mut(root_id)
            .ok_or_else(|| "bibliography source root is unavailable".to_string())?;
        for (name, value) in [("SelectedStyle", selected_style), ("StyleName", style_name)] {
            match root
                .attributes
                .iter_mut()
                .find(|attribute| attribute.name == name)
            {
                Some(attribute) => attribute.value = value.to_string(),
                None => root.attributes.push(XmlAttribute {
                    name: name.to_string(),
                    value: value.to_string(),
                }),
            }
        }
        let written = parsed.to_string().map_err(|error| error.to_string())?;
        self.upsert_xml_part_content(&path, written);
        Ok(())
    }

    /// Adds a source to the catalog (資料文献の管理's コピー into the
    /// current list).
    pub fn add_citation_source_entry(&mut self, source: CitationSourceInfo) -> Result<(), String> {
        self.add_citation_source(source)
    }

    /// Removes a source from the catalog by its tag.
    pub fn remove_citation_source(&mut self, tag: &str) -> Result<(), String> {
        let path = self
            .bibliography_sources_part_path()
            .ok_or_else(|| "the document has no sources".to_string())?;
        let xml = self
            .read_xml_part_content(&path)
            .ok_or_else(|| "bibliography source part is unavailable".to_string())?;
        let mut parsed = DocxXmlDocument::parse(&xml).map_err(|error| error.to_string())?;
        let root_id = parsed.root().id;
        let index = parsed
            .root()
            .children
            .iter()
            .position(|child| match child {
                XmlNode::Element(source) => {
                    Self::is_bibliography_element(source, "Source", &[parsed.root()])
                        && Self::xml_descendant_text(source, "Tag", &[parsed.root()]).as_deref()
                            == Some(tag)
                }
                _ => false,
            })
            .ok_or_else(|| format!("citation source {tag} was not found"))?;
        parsed
            .remove_child_nodes(root_id, &[index])
            .map_err(|error| error.to_string())?;
        let written = parsed.to_string().map_err(|error| error.to_string())?;
        self.upsert_xml_part_content(&path, written);
        Ok(())
    }

    /// Replaces a source — edited in 資料文献の編集 — keeping its place.
    pub fn replace_citation_source(
        &mut self,
        tag: &str,
        source: CitationSourceInfo,
    ) -> Result<(), String> {
        let source = Self::normalize_citation_source(source)?;
        let path = self
            .bibliography_sources_part_path()
            .ok_or_else(|| "the document has no sources".to_string())?;
        let original = self
            .read_xml_part_content(&path)
            .ok_or_else(|| "bibliography source part is unavailable".to_string())?;
        let parsed = DocxXmlDocument::parse(&original).map_err(|error| error.to_string())?;
        let target = parsed
            .root()
            .children
            .iter()
            .filter_map(|node| match node {
                XmlNode::Element(element) => Some(element),
                _ => None,
            })
            .position(|element| {
                Self::is_bibliography_element(element, "Source", &[parsed.root()])
                    && Self::xml_descendant_text(element, "Tag", &[parsed.root()]).as_deref()
                        == Some(tag)
            })
            .ok_or_else(|| format!("citation source {tag} was not found"))?;
        if source.tag != tag
            && self
                .citation_sources()
                .iter()
                .any(|entry| entry.tag == source.tag)
        {
            return Err(format!(
                "citation source tag already exists: {}",
                source.tag
            ));
        }
        let prefix = parsed
            .root()
            .name
            .strip_suffix(":Sources")
            .unwrap_or_default();
        let entry = Self::bibliography_source_entry_xml(&source, prefix);
        let mut reader = quick_xml::Reader::from_str(&original);
        let (mut depth, mut child) = (0, 0);
        loop {
            let start = reader.buffer_position() as usize;
            match reader.read_event().map_err(|error| error.to_string())? {
                quick_xml::events::Event::Start(element) => {
                    if depth == 1 {
                        if child == target {
                            reader
                                .read_to_end(element.name())
                                .map_err(|error| error.to_string())?;
                            let end = reader.buffer_position() as usize;
                            let mut updated = String::with_capacity(original.len() + entry.len());
                            updated.push_str(&original[..start]);
                            updated.push_str(&entry);
                            updated.push_str(&original[end..]);
                            self.upsert_xml_part_content(&path, updated);
                            return Ok(());
                        }
                        child += 1;
                    }
                    depth += 1;
                }
                quick_xml::events::Event::Empty(_) if depth == 1 => child += 1,
                quick_xml::events::Event::End(_) => depth -= 1,
                quick_xml::events::Event::Eof => {
                    return Err("citation source XML is unavailable".to_string());
                }
                _ => {}
            }
        }
    }

    // ---- tables of contents ------------------------------------------------

    /// ページ番号だけを更新する: the page numbers a table of contents
    /// shows, written as `pages` (bookmark → page) gives them, its entries
    /// otherwise left as they are. Returns how many numbers changed.
    pub fn refresh_toc_page_numbers(
        &mut self,
        index: usize,
        pages: &HashMap<String, String>,
    ) -> Result<usize, String> {
        let block = self
            .tables_of_contents()
            .into_iter()
            .nth(index)
            .ok_or_else(|| "no table of contents found to update".to_string())?;
        // Validate the whole update before changing any cached result or XML.
        for page in pages.values() {
            Self::validate_field_text(page)?;
        }
        let mut changed = 0;
        for paragraph in block.start..=block.end {
            let mut paragraph_changed = false;
            let mut previous = None;
            let mut counted = false;
            if let Some(model) = self.paragraph_mut(paragraph) {
                for run in &mut model.runs {
                    let Some(field) = run.field.as_mut() else {
                        previous = None;
                        continue;
                    };
                    // A `\p` result is relative text, not a page number.
                    let RunFieldKind::PageRef {
                        name,
                        relative_position: false,
                        ..
                    } = &field.kind
                    else {
                        previous = None;
                        continue;
                    };
                    let key = (name.clone(), field.source_field_id);
                    let continuation = previous.as_ref() == Some(&key);
                    previous = Some(key);
                    if !continuation {
                        counted = false;
                    }
                    let Some(page) = pages.get(name) else {
                        continue;
                    };
                    // PAGEREF results are editable run text, including when
                    // loaded from a generated TOC. Formatted fragments of one
                    // result receive the number once, as the saved XML does.
                    let text = if continuation { "" } else { page.as_str() };
                    if run.saved_result() != text || run.cached_display_text() != text {
                        run.set_field_result(text);
                        paragraph_changed = true;
                        if !counted {
                            changed += 1;
                            counted = true;
                        }
                    }
                }
            }
            if paragraph_changed {
                self.sync_paragraph_text_preserving_drawings(paragraph);
            }
        }
        Ok(changed)
    }

    /// 手動作成目次: a 目次 heading and lines for levels 1 to 3 to type
    /// over, set as the generated contents are but not a field — nothing
    /// updates them.
    pub fn insert_manual_table_of_contents(
        &mut self,
        after_paragraph: usize,
        heading: &str,
        lines: &[(u8, String, String)],
        leader: &str,
    ) -> Result<SelectionRange, String> {
        Self::validate_tab_leader(leader)?;
        Self::validate_field_text(heading)?;
        for (_, text, page) in lines {
            Self::validate_field_text(text)?;
            Self::validate_field_text(page)?;
        }
        let (body_index, location) = self
            .top_level_body_index(after_paragraph)
            .map(|element| self.block_place(element, true))
            .ok_or_else(|| "the contents go after top-level body paragraphs".to_string())?;
        let tab_twips = self.field_tab_position_twips_at(body_index) - 10;
        let mut style_id = |style: ReferenceStyle| {
            let id = self
                .ensure_reference_style(style)
                .unwrap_or_else(|| style.western_id());
            xml_escape_attr(&id)
        };
        let mut paragraphs = format!(
            "<w:p><w:pPr><w:pStyle w:val=\"{}\"/></w:pPr><w:r><w:t xml:space=\"preserve\">{}</w:t></w:r></w:p>",
            style_id(ReferenceStyle::TocHeading),
            xml_escape_text(heading)
        );
        for (level, text, page) in lines {
            paragraphs.push_str(&format!(
                "<w:p><w:pPr><w:pStyle w:val=\"{}\"/><w:tabs><w:tab w:val=\"right\" w:leader=\"{leader}\" w:pos=\"{tab_twips}\"/></w:tabs></w:pPr><w:r><w:t xml:space=\"preserve\">{}</w:t></w:r><w:r><w:tab/></w:r><w:r><w:t>{}</w:t></w:r></w:p>",
                style_id(ReferenceStyle::Toc(*level)),
                xml_escape_text(text),
                xml_escape_text(page)
            ));
        }
        let count = self.insert_generated_paragraphs(body_index, location, &paragraphs, None)?;
        self.record_inserted_blocks(body_index, count)?;
        let first = self
            .bookmark_surface_index(body_index + 1)
            .or_else(|| self.bookmark_surface_index(body_index))
            .ok_or_else(|| "the inserted contents are unavailable".to_string())?;
        Ok(SelectionRange::collapsed(
            self.model_to_rendered_text_position(TextPosition::new(first, 0)),
        ))
    }

    // ---- captions ------------------------------------------------------------

    /// 図表番号の挿入 with its choices: the caption above or below the
    /// paragraph `anchor`, its number in a format, after the chapter's
    /// number when one is asked for. Returns the caret at the caption's end.
    pub fn insert_caption_with(
        &mut self,
        anchor: usize,
        options: &CaptionOptions,
    ) -> Result<SelectionRange, String> {
        let caret = self.insert_caption_paragraph(
            anchor,
            &options.label,
            &options.description,
            options.above,
        )?;
        let caption = caret.focus.paragraph;
        let label = options.label.trim().to_string();
        // Rebuild the caption's runs from the plain one: label, chapter,
        // number, text.
        let model = self
            .paragraph_mut(caption)
            .ok_or_else(|| "the caption is unavailable".to_string())?;
        let template = model
            .runs
            .first()
            .cloned()
            .ok_or_else(|| "the caption is empty".to_string())?;
        let seq_index = model
            .runs
            .iter()
            .position(|run| {
                matches!(
                    run.field.as_ref().map(|field| &field.kind),
                    Some(RunFieldKind::Seq { .. })
                )
            })
            .ok_or_else(|| "the caption has no number".to_string())?;
        let mut seq = model.runs[seq_index].clone();
        let rest: Vec<Run> = model.runs[seq_index + 1..]
            .iter()
            .skip_while(|run| run.field.as_ref().is_some_and(|field| field.continues))
            .cloned()
            .collect();
        if let Some(RunFieldKind::Seq {
            number_format,
            restart_after_heading,
            ..
        }) = seq.field.as_mut().map(|field| &mut field.kind)
        {
            *number_format = Some(options.number_format);
            *restart_after_heading = options.chapter.as_ref().map(|(level, _, _)| *level);
        }
        seq.node_id = None;
        seq.text_node_id = None;
        let piece = |text: &str| {
            let mut run = template.clone();
            run.text = text.to_string();
            run.field = None;
            run.node_id = None;
            run.text_node_id = None;
            run.revision_node_id = None;
            run
        };
        let mut runs = Vec::new();
        if !options.exclude_label {
            runs.push(piece(&format!("{label} ")));
        }
        if let Some((level, separator, number)) = &options.chapter {
            let mut chapter = piece(number);
            chapter.field = Some(
                RunField::new(RunFieldKind::Unsupported {
                    instruction: format!("STYLEREF {level} \\s"),
                })
                .with_resolved_value(Some(number.clone())),
            );
            runs.push(chapter);
            runs.push(piece(separator));
        }
        runs.push(seq);
        for mut run in rest {
            run.node_id = None;
            run.text_node_id = None;
            runs.push(run);
        }
        model.runs = runs;
        // Written again from the model, field and all.
        let paragraph_id = model.node_id;
        if let (Some(raw), Some(paragraph_id)) = (self.raw_document.as_mut(), paragraph_id) {
            if let Some(element) = raw.element_mut(paragraph_id) {
                element.children.retain(
                    |child| matches!(child, XmlNode::Element(element) if element.name == "w:pPr"),
                );
            }
            raw.rebuild_index_for_subtree(paragraph_id);
        }
        self.sync_paragraph_text_preserving_drawings(caption);
        if let Some(document) = self.document_mut() {
            document.resolve_structural_fields();
        }
        self.save_caption_numbers();
        let caption = (0..self.paragraph_count())
            .find(|&index| {
                self.paragraph(index)
                    .is_some_and(|paragraph| paragraph.node_id == paragraph_id)
            })
            .unwrap_or(caption);
        self.record_inserted_caption(caption)?;
        let end = self.paragraph(caption).map(paragraph_text_len).unwrap_or(0);
        Ok(SelectionRange::collapsed(
            self.model_to_rendered_text_position(TextPosition::new(caption, end)),
        ))
    }
}
