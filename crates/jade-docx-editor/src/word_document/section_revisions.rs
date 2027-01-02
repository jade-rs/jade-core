//! Section properties changed with changes tracked (`w:sectPrChange`,
//! ECMA-376 Part 1 §17.13.5.32): the section's earlier properties, kept in
//! its own `w:sectPr`. Recorded when a tracked section break gives the
//! section it starts a new start type, listed with the other changes, and
//! decided — accepted, the record goes; rejected, the earlier properties
//! come back.

use super::review_tools::{child, local};
use super::*;
use jade_docx_headless_api::HeadlessRevisionSnapshot;

/// The revision kind a section properties change is listed and targeted as.
pub(crate) const SECTION_FORMAT: &str = "sectionFormat";

/// What a `w:sectPrChange` can state of a `w:sectPr` (`CT_SectPrBase`): all
/// of it but the header and footer references and the change record.
fn recordable_children(sect_pr: &XmlElement) -> impl Iterator<Item = &XmlElement> {
    sect_pr.children.iter().filter_map(|node| match node {
        XmlNode::Element(element)
            if !matches!(
                local(&element.name),
                "headerReference" | "footerReference" | "sectPrChange"
            ) =>
        {
            Some(element)
        }
        _ => None,
    })
}

/// Whether two elements say the same, node ids aside.
pub(super) fn same_markup(a: &XmlElement, b: &XmlElement) -> bool {
    a.name == b.name
        && a.attributes.len() == b.attributes.len()
        && a.attributes
            .iter()
            .zip(&b.attributes)
            .all(|(a, b)| a.name == b.name && a.value == b.value)
        && a.children.len() == b.children.len()
        && a.children.iter().zip(&b.children).all(|pair| match pair {
            (XmlNode::Element(a), XmlNode::Element(b)) => same_markup(a, b),
            (XmlNode::Element(_), _) | (_, XmlNode::Element(_)) => false,
            (a, b) => format!("{a:?}") == format!("{b:?}"),
        })
}

impl WordDocument {
    /// The section ends the document can hold a section properties change
    /// on: each top-level body paragraph's `w:sectPr` and the body's own,
    /// with the paragraph a change there is listed at (the body's at the
    /// last top-level paragraph).
    fn section_change_sites(&self) -> Vec<(usize, XmlNodeId)> {
        let Some(raw) = self.raw_document.as_ref() else {
            return Vec::new();
        };
        let mut sites = Vec::new();
        let mut last_body_paragraph = None;
        for index in 0..self.paragraph_count() {
            if !self.is_top_level_body_paragraph_surface(index) {
                continue;
            }
            last_body_paragraph = Some(index);
            if let Some(sect_pr) = self
                .paragraph(index)
                .and_then(|paragraph| paragraph.node_id)
                .and_then(|id| Self::paragraph_section_properties_id(raw, id))
            {
                sites.push((index, sect_pr));
            }
        }
        let body_sect_pr = Self::find_body_element_id(raw)
            .and_then(|body| raw.element(body))
            .and_then(|body| child(body, "sectPr"))
            .map(|sect_pr| sect_pr.id);
        if let (Some(paragraph), Some(sect_pr)) = (last_body_paragraph, body_sect_pr) {
            sites.push((paragraph, sect_pr));
        }
        sites
    }

    /// Records, on the `w:sectPr` of the section a tracked break at
    /// `following_paragraph` started, what that section said before the
    /// break: the earlier half's properties, which the break copied from
    /// it. Nothing when the break left them as they were, or when the
    /// section already holds a change (Reject goes back to before it).
    pub(crate) fn record_split_section_change(
        &mut self,
        following_paragraph: usize,
    ) -> Result<(), String> {
        let session = self
            .recording_revision_session()
            .ok_or("section break has no revision session")?;
        // A paragraph that is left with an equation alone is in no section of
        // its own reckoning; the one the break ends is.
        let section = self
            .section_index_for_paragraph(following_paragraph)
            .or_else(|| {
                let ended = self.story_neighbor(following_paragraph, false)?;
                Some(self.section_index_for_paragraph(ended)? + 1)
            })
            .filter(|section| *section > 0)
            .ok_or("section break has no section before it")?;
        let (Some(before_id), Some(after_id)) = (
            self.sect_pr_id_for_section(Some(section - 1))?,
            self.sect_pr_id_for_section(Some(section))?,
        ) else {
            return Ok(());
        };
        let raw = self
            .raw_document
            .as_ref()
            .ok_or("section break has no raw XML document")?;
        let before = raw
            .element(before_id)
            .ok_or("section properties were lost")?;
        let after = raw
            .element(after_id)
            .ok_or("section properties were lost")?;
        let previous: Vec<XmlElement> = recordable_children(before).cloned().collect();
        let unchanged = previous.len() == recordable_children(after).count()
            && previous
                .iter()
                .zip(recordable_children(after))
                .all(|(a, b)| same_markup(a, b));
        if unchanged || child(after, "sectPrChange").is_some() {
            return Ok(());
        }
        let previous_attributes = before.attributes.clone();
        let mut attributes = vec![XmlAttribute {
            name: "w:id".into(),
            value: self.allocate_revision_id().to_string(),
        }];
        for (name, value) in [
            ("w:author", session.author),
            ("w:date", session.date),
            ("w16du:dateUtc", session.date_utc),
        ] {
            if let Some(value) = value {
                attributes.push(XmlAttribute {
                    name: name.into(),
                    value,
                });
            }
        }
        let raw = self
            .raw_document
            .as_mut()
            .ok_or("section break has no raw XML document")?;
        let previous = raw.create_element(
            "w:sectPr",
            previous_attributes,
            previous.into_iter().map(XmlNode::Element).collect(),
        );
        let change = raw.create_element(
            "w:sectPrChange",
            attributes,
            vec![XmlNode::Element(previous)],
        );
        // Last, where the schema puts it.
        let at = raw
            .element(after_id)
            .map_or(0, |sect_pr| sect_pr.children.len());
        raw.insert_node(after_id, at, XmlNode::Element(change))
            .map_err(|error| error.to_string())?;
        Ok(())
    }

    /// Each `w:sectPrChange`, with the `w:sectPr` holding it, listed at its
    /// section's last paragraph, at the paragraph mark the section
    /// properties hang on.
    fn section_changes(&self) -> Vec<(XmlNodeId, HeadlessRevisionSnapshot)> {
        let Some(raw) = self.raw_document.as_ref() else {
            return Vec::new();
        };
        self.section_change_sites()
            .into_iter()
            .filter_map(|(paragraph, sect_pr)| {
                let change = child(raw.element(sect_pr)?, "sectPrChange")?;
                let attribute = |name: &str| {
                    change
                        .attributes
                        .iter()
                        .find(|attribute| attribute.name == name)
                        .map(|attribute| attribute.value.clone())
                };
                let end = self
                    .paragraph(paragraph)?
                    .runs
                    .iter()
                    .map(|run| run.text.len())
                    .sum();
                let snapshot = HeadlessRevisionSnapshot {
                    id: attribute("w:id"),
                    kind: SECTION_FORMAT.into(),
                    author: attribute("w:author"),
                    date: attribute("w:date"),
                    date_utc: attribute("w16du:dateUtc"),
                    paragraph,
                    start_offset: end,
                    end_offset: end,
                    text: String::new(),
                    paragraph_mark: false,
                };
                Some((sect_pr, snapshot))
            })
            .collect()
    }

    pub(crate) fn section_revision_snapshots(&self) -> Vec<HeadlessRevisionSnapshot> {
        self.section_changes()
            .into_iter()
            .map(|(_, snapshot)| snapshot)
            .collect()
    }

    /// Accepts or rejects the section properties changes listed in
    /// paragraphs `start..=end` that `ids` and `targets` select. A rejected
    /// change gives the section back the properties it holds; the section
    /// keeps its header and footer references, which the change does not
    /// state.
    pub(super) fn decide_section_revisions(
        &mut self,
        decision: RevisionDecision,
        start: usize,
        end: usize,
        ids: Option<RevisionIdFilter<'_>>,
        targets: Option<&RevisionTargets>,
    ) -> Result<usize, String> {
        let selected: Vec<XmlNodeId> = self
            .section_changes()
            .into_iter()
            .filter(|(_, revision)| {
                start <= revision.paragraph
                    && revision.paragraph <= end
                    && ids.is_none_or(|filter| filter.matches(revision.id.as_deref()))
                    && targets.is_none_or(|targets| {
                        targets.contains_format(
                            revision.paragraph,
                            revision.start_offset,
                            revision.end_offset,
                            revision.id.as_deref(),
                            SECTION_FORMAT,
                        )
                    })
            })
            .map(|(sect_pr, _)| sect_pr)
            .collect();
        if selected.is_empty() {
            return Ok(0);
        }
        let raw = self
            .raw_document
            .as_mut()
            .ok_or("section revision has no raw XML document")?;
        for sect_pr_id in &selected {
            let Some(sect_pr) = raw.element_mut(*sect_pr_id) else {
                continue;
            };
            let Some(position) = sect_pr.children.iter().position(
                |node| matches!(node, XmlNode::Element(e) if local(&e.name) == "sectPrChange"),
            ) else {
                continue;
            };
            let XmlNode::Element(change) = sect_pr.children.remove(position) else {
                continue;
            };
            // A change that records no earlier properties (its `w:sectPr`
            // is optional) has nothing to give back: only the record goes.
            let previous = change.children.into_iter().find_map(|node| match node {
                XmlNode::Element(element) if local(&element.name) == "sectPr" => {
                    Some(element.children)
                }
                _ => None,
            });
            if let (RevisionDecision::Reject, Some(previous)) = (decision, previous) {
                sect_pr.children.retain(|node| {
                    matches!(node, XmlNode::Element(e)
                        if matches!(local(&e.name), "headerReference" | "footerReference"))
                });
                sect_pr.children.extend(previous);
            }
            raw.rebuild_index_for_subtree(*sect_pr_id);
        }
        self.refresh_section_properties_from_xml(&selected)?;
        self.refresh_revision_counter();
        Ok(selected.len())
    }

    /// Reads the sections ending in `sect_prs` from the XML again.
    fn refresh_section_properties_from_xml(
        &mut self,
        sect_prs: &[XmlNodeId],
    ) -> Result<(), String> {
        let Some(raw) = self.raw_document.as_ref() else {
            return Ok(());
        };
        let xml = raw.to_string().map_err(|error| error.to_string())?;
        let mut parsed = DocumentParser::new()
            .parse_document_xml(&xml)
            .map_err(|error| error.to_string())?;
        attach_document_xml_ids(&mut parsed, raw).map_err(|error| format!("{error:?}"))?;
        let body_sect_pr = Self::find_body_element_id(raw)
            .and_then(|body| raw.element(body))
            .and_then(|body| child(body, "sectPr"))
            .map(|sect_pr| sect_pr.id);
        let mut sections: HashMap<XmlNodeId, Option<SectionProperties>> = HashMap::new();
        for element in parsed.body.iter().flat_map(|body| &body.elements) {
            if let BodyElement::Paragraph(paragraph) = element {
                let Some(id) = paragraph.node_id else {
                    continue;
                };
                if Self::paragraph_section_properties_id(raw, id)
                    .is_some_and(|sect_pr| sect_prs.contains(&sect_pr))
                {
                    sections.insert(
                        id,
                        paragraph
                            .properties
                            .as_ref()
                            .and_then(|properties| properties.section.clone()),
                    );
                }
            }
        }
        let default_section = body_sect_pr
            .filter(|id| sect_prs.contains(id))
            .map(|_| parsed.default_section.clone());
        let document = self
            .document_mut()
            .ok_or_else(|| "document is unavailable".to_string())?;
        if let Some(body) = document.body.as_mut() {
            for element in &mut body.elements {
                if let BodyElement::Paragraph(paragraph) = element {
                    if let Some(section) = paragraph.node_id.and_then(|id| sections.remove(&id)) {
                        paragraph
                            .properties
                            .get_or_insert_with(ParagraphProperties::default)
                            .section = section;
                    }
                }
            }
        }
        if let Some(section) = default_section {
            document.default_section = section;
        }
        Self::rebuild_section_ranges(document);
        Ok(())
    }
}
