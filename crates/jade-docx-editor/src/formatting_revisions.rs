//! OOXML property revisions are separate from insertion/deletion wrappers.
use super::*;
use jade_docx_headless_api::HeadlessRevisionSnapshot;

fn child<'a>(element: &'a XmlElement, name: &str) -> Option<&'a XmlElement> {
    element.children.iter().find_map(|node| match node {
        XmlNode::Element(element) if element.name == name => Some(element),
        _ => None,
    })
}
fn elements(element: &XmlElement) -> impl Iterator<Item = &XmlElement> {
    element.children.iter().filter_map(|node| match node {
        XmlNode::Element(element) => Some(element),
        _ => None,
    })
}
fn attr(element: &XmlElement, name: &str) -> Option<String> {
    element
        .attributes
        .iter()
        .find(|attribute| attribute.name == name)
        .map(|attribute| attribute.value.clone())
}
fn without_changes(mut element: XmlElement) -> XmlElement {
    element.children.retain(|node| !matches!(node, XmlNode::Element(e) if e.name == "w:rPrChange" || e.name == "w:pPrChange"));
    element
}
/// Whether `element`, in the `w:rPr` of a paragraph mark, says that the mark
/// was put in or taken out, which is no part of what the mark looks like.
fn is_mark_revision(element: &XmlElement) -> bool {
    matches!(
        element.name.as_str(),
        "w:ins" | "w:del" | "w:moveFrom" | "w:moveTo"
    )
}
/// What a `w:rPr` or `w:pPr` says, for telling whether an edit changed it.
/// Its direct properties are a set, so each is compared whatever its place:
/// the half of a split run that an edit left alone has its `w:rPr` written
/// again, and `w:szCs` coming back before `w:sz` is no formatting change.
/// Preserve order inside properties, including AlternateContent choices:
/// the first supported choice determines the effective formatting.
fn signature(element: Option<&XmlElement>) -> String {
    fn visit(element: &XmlElement, out: &mut String) {
        out.push_str(&element.name);
        for attribute in &element.attributes {
            out.push_str(&attribute.name);
            out.push('=');
            out.push_str(&attribute.value);
            out.push(';');
        }
        let mut children = Vec::new();
        for node in &element.children {
            match node {
                XmlNode::Element(e)
                    if e.name == "w:rPrChange"
                        || e.name == "w:pPrChange"
                        || element.name == "w:rPr" && is_mark_revision(e)
                        || element.name == "w:pPr"
                            && matches!(e.name.as_str(), "w:rPr" | "w:sectPr") => {}
                XmlNode::Element(e) => {
                    let mut child = String::from("[");
                    visit(e, &mut child);
                    child.push(']');
                    children.push(child);
                }
                other => children.push(format!("{other:?}")),
            }
        }
        if matches!(element.name.as_str(), "w:rPr" | "w:pPr") {
            children.sort_unstable();
        }
        children.into_iter().for_each(|child| out.push_str(&child));
    }
    let mut result = String::new();
    if let Some(element) = element {
        visit(element, &mut result);
        // One without a property says as much as none.
        if result == element.name {
            result.clear();
        }
    }
    result
}

/// Avoid building signatures for unchanged property trees. If the tree changed
/// order, fall back to the signature's formatting-specific comparison.
fn formatting_changed(before: Option<&XmlElement>, after: Option<&XmlElement>) -> bool {
    fn equal(left: &XmlElement, right: &XmlElement) -> bool {
        left.name == right.name
            && left.attributes.len() == right.attributes.len()
            && left
                .attributes
                .iter()
                .zip(&right.attributes)
                .all(|(left, right)| left.name == right.name && left.value == right.value)
            && left.children.len() == right.children.len()
            && left
                .children
                .iter()
                .zip(&right.children)
                .all(|(left, right)| match (left, right) {
                    (XmlNode::Element(left), XmlNode::Element(right)) => equal(left, right),
                    (XmlNode::Text(left), XmlNode::Text(right))
                    | (XmlNode::CData(left), XmlNode::CData(right))
                    | (XmlNode::Comment(left), XmlNode::Comment(right)) => left == right,
                    _ => false,
                })
    }
    match (before, after) {
        (None, None) => false,
        (Some(before), Some(after)) if equal(before, after) => false,
        _ => signature(before) != signature(after),
    }
}

type RunChanges = HashMap<XmlNodeId, (Box<crate::document::RunPropertiesChange>, XmlElement)>;

/// The locations and note bindings before a tracked formatting command.
pub(crate) struct FormattingBefore {
    paragraphs: Vec<(usize, OriginalParagraph)>,
    notes: NoteParts,
}

enum OriginalParagraph {
    /// Body and text-box paragraphs already live in the command's undo snapshot.
    Surface(ParagraphSurface),
    /// Notes need a temporary model bound to the old notes part.
    Note(NoteKind, Box<Paragraph>),
}

/// Note XML is reparsed on each edit. Bind only a temporary paragraph clone:
/// storing these part-local IDs on the live model would alias body IDs.
pub(super) fn bind_note_paragraph(
    paragraph: &Paragraph,
    raw: &DocxXmlDocument,
    id: XmlNodeId,
) -> Paragraph {
    let xml = raw.element(id).expect("note paragraph XML");
    let mut bound = paragraph.clone();
    attach_paragraph_xml_ids(&mut bound, xml, raw);
    bound
}

fn record_paragraph_changes(
    old: &Paragraph,
    current: &Paragraph,
    old_raw: &DocxXmlDocument,
    raw: &mut DocxXmlDocument,
    session: &RevisionSession,
    next_revision_id: &mut u32,
    seen_ids: &mut std::collections::HashSet<String>,
) -> RunChanges {
    let mut pending = Vec::new();
    let Some(parent) = current.node_id.and_then(|id| raw.element(id)) else {
        return HashMap::new();
    };
    let old_ppr = old
        .node_id
        .and_then(|id| old_raw.element(id))
        .and_then(|element| child(element, "w:pPr"));
    if formatting_changed(old_ppr, child(parent, "w:pPr")) {
        pending.push((parent.id, "w:pPr", "w:pPrChange", old_ppr.cloned(), None));
    }
    // Paragraph-mark character formatting has its own rPrChange, separate
    // from paragraph properties and the paragraph's text runs.
    let mark_parent = child(parent, "w:pPr").map(|p| p.id);
    if let Some(mark_parent) = mark_parent {
        let old_mark = old_ppr.and_then(|p| child(p, "w:rPr"));
        let current_mark = raw.element(mark_parent).and_then(|p| child(p, "w:rPr"));
        if formatting_changed(old_mark, current_mark) {
            let mut original = old
                .properties
                .as_ref()
                .and_then(|p| p.mark_run_properties.clone())
                .unwrap_or_default();
            if let Some(change) = original.change.take() {
                original = change.previous;
            }
            pending.push((
                mark_parent,
                "w:rPr",
                "w:rPrChange",
                old_mark.cloned(),
                Some(original),
            ));
        }
    }
    let mut offset = 0usize;
    let mut source_offset = 0usize;
    let mut sources = old.runs.as_slice();
    for run in &current.runs {
        let start = offset;
        offset += run.text.len();
        let source = loop {
            let Some((source, remaining)) = sources.split_first() else {
                break None;
            };
            let source_end = source_offset + source.text.len();
            if start < source_end {
                // Keep a text run available for any later split fragments.
                break (!run.text.is_empty()).then_some(source);
            }
            sources = remaining;
            // Each zero-width run at this offset uses the next old reference.
            if run.text.is_empty() && source.text.is_empty() && source_offset == start {
                break Some(source);
            }
            source_offset = source_end;
        };
        let Some(source) = source else {
            continue;
        };
        let Some(parent) = run.node_id.and_then(|id| raw.element(id)) else {
            continue;
        };
        let old_rpr = source
            .node_id
            .and_then(|id| old_raw.element(id))
            .and_then(|element| child(element, "w:rPr"));
        if formatting_changed(old_rpr, child(parent, "w:rPr")) {
            let mut original = source.properties.clone().unwrap_or_default();
            if let Some(change) = original.change.take() {
                original = change.previous;
            }
            pending.push((
                parent.id,
                "w:rPr",
                "w:rPrChange",
                old_rpr.cloned(),
                Some(original),
            ));
        }
    }
    let mut run_changes = HashMap::new();
    for (parent_id, property_name, change_name, previous, original_model) in pending {
        let revision_id = next_revision_id.to_string();
        *next_revision_id = next_revision_id.saturating_add(1);
        // Further edits to an unreviewed property retain its original value.
        // Only the pre-command XML is authoritative. The command's model
        // stamp may contain inherited properties and omit unmodeled XML.
        let existing = previous
            .as_ref()
            .and_then(|props| child(props, change_name))
            .cloned();
        let change = if let Some(existing) = existing {
            raw.create_element(change_name, existing.attributes, existing.children)
        } else {
            let mut original = previous
                .map(without_changes)
                .unwrap_or_else(|| raw.create_element(property_name, Vec::new(), Vec::new()));
            // CT_PPrBase excludes paragraph-mark and section properties.
            // Their current values stay outside the paragraph-format revision.
            if change_name == "w:rPrChange" {
                original
                    .children
                    .retain(|node| !matches!(node, XmlNode::Element(e) if is_mark_revision(e)));
            }
            if property_name == "w:pPr" {
                original.children.retain(|node| {
                    !matches!(node, XmlNode::Element(e)
                        if e.name == "w:rPr" || e.name == "w:sectPr")
                });
            }
            let mut attributes = vec![XmlAttribute {
                name: "w:id".into(),
                value: revision_id,
            }];
            for (name, value) in [
                ("w:author", &session.author),
                ("w:date", &session.date),
                ("w16du:dateUtc", &session.date_utc),
            ] {
                if let Some(value) = value {
                    attributes.push(XmlAttribute {
                        name: name.into(),
                        value: value.clone(),
                    });
                }
            }
            raw.create_element(change_name, attributes, vec![XmlNode::Element(original)])
        };
        if let Some(previous) = original_model {
            run_changes.insert(
                parent_id,
                (
                    Box::new(crate::document::RunPropertiesChange {
                        id: attr(&change, "w:id"),
                        author: attr(&change, "w:author"),
                        date: attr(&change, "w:date"),
                        previous,
                    }),
                    change.clone(),
                ),
            );
        }
        let mut properties = raw
            .element(parent_id)
            .and_then(|parent| child(parent, property_name))
            .cloned()
            .unwrap_or_else(|| raw.create_element(property_name, Vec::new(), Vec::new()));
        properties
            .children
            .retain(|node| !matches!(node, XmlNode::Element(e) if e.name == change_name));
        properties.children.push(XmlNode::Element(change));
        if let Some(parent) = raw.element_mut(parent_id) {
            parent
                .children
                .retain(|node| !matches!(node, XmlNode::Element(e) if e.name == property_name));
            parent.children.insert(0, XmlNode::Element(properties));
            raw.rebuild_index_for_subtree(parent_id);
        }
    }
    // Splitting a previously formatted run copies its review stamp. Keep the
    // first identity stable and allocate a distinct identity for each fragment
    // before exposing revisions to callers (not only during DOCX export).
    let targets = std::iter::once((current.node_id, "w:pPr", "w:pPrChange", None))
        .chain(std::iter::once((
            mark_parent,
            "w:rPr",
            "w:rPrChange",
            current
                .properties
                .as_ref()
                .and_then(|p| p.mark_run_properties.as_ref())
                .and_then(|p| p.change.as_ref()),
        )))
        .chain(current.runs.iter().map(|run| {
            let model = run.properties.as_ref().and_then(|p| p.change.as_ref());
            (run.node_id, "w:rPr", "w:rPrChange", model)
        }));
    for (parent_id, property_name, change_name, model) in targets {
        let Some(parent_id) = parent_id else {
            continue;
        };
        let Some(properties) = raw.element(parent_id).and_then(|p| child(p, property_name)) else {
            continue;
        };
        let Some(id) = child(properties, change_name).and_then(|change| attr(change, "w:id"))
        else {
            continue;
        };
        // Serializing a note part may already have assigned fresh IDs to
        // split fragments. Those part-local repairs do not advance the
        // document allocator, so reserve every observed ID before allocating
        // a replacement for a collision with another story.
        if let Ok(value) = id.parse::<u32>() {
            *next_revision_id = (*next_revision_id).max(value.saturating_add(1));
        }
        if seen_ids.insert(id) {
            continue;
        }
        let id = next_revision_id.to_string();
        *next_revision_id = next_revision_id.saturating_add(1);
        seen_ids.insert(id.clone());
        let mut properties = properties.clone();
        let change = properties
            .children
            .iter_mut()
            .find_map(|node| match node {
                XmlNode::Element(e) if e.name == change_name => Some(e),
                _ => None,
            })
            .expect("properties contain the duplicate change");
        if let Some(attribute) = change.attributes.iter_mut().find(|a| a.name == "w:id") {
            attribute.value = id.clone();
        }
        if let Some(mut model) = run_changes
            .get(&parent_id)
            .map(|(model, _)| model)
            .or(model)
            .cloned()
        {
            model.id = Some(id);
            run_changes.insert(parent_id, (model, change.clone()));
        }
        if let Some(parent) = raw.element_mut(parent_id) {
            parent
                .children
                .retain(|node| !matches!(node, XmlNode::Element(e) if e.name == property_name));
            parent.children.insert(0, XmlNode::Element(properties));
            raw.rebuild_index_for_subtree(parent_id);
        }
    }
    run_changes
}

impl WordDocument {
    pub(crate) fn formatting_before(&self) -> FormattingBefore {
        let mut notes = NoteParts::default();
        let paragraphs = self
            .paragraph_surfaces
            .iter()
            .enumerate()
            .filter_map(|(index, surface)| match surface {
                ParagraphSurface::Note { kind, .. } => {
                    let paragraph = self.paragraph(index)?;
                    let (raw, id) = self.note_paragraph_xml_in(index, &mut notes)?;
                    let bound = Box::new(bind_note_paragraph(paragraph, raw, id));
                    Some((index, OriginalParagraph::Note(*kind, bound)))
                }
                ParagraphSurface::Math(_) => None,
                _ => Some((index, OriginalParagraph::Surface(surface.clone()))),
            })
            .collect();
        FormattingBefore { paragraphs, notes }
    }

    pub(crate) fn record_formatting_changes(
        &mut self,
        before: &FormattingBefore,
        old_document: &Document,
        old_raw: &DocxXmlDocument,
    ) -> Result<(), String> {
        let Some(session) = self.recording_revision_session() else {
            return Ok(());
        };
        let mut seen_ids = std::collections::HashSet::new();
        let mut notes = NoteParts::default();
        for (index, original) in &before.paragraphs {
            let (old, kind) = match original {
                OriginalParagraph::Surface(surface) => {
                    let Some(old) = Self::paragraph_on_surface(old_document, surface) else {
                        continue;
                    };
                    (old, None)
                }
                OriginalParagraph::Note(kind, bound) => (bound.as_ref(), Some(kind)),
            };
            let Some(current) = self.document.as_deref().and_then(|doc| {
                Self::paragraph_on_surface(doc, self.paragraph_surfaces.get(*index)?)
            }) else {
                continue;
            };
            let (old_raw, raw, bound_note) = if let Some(kind) = kind {
                let old_part = match kind {
                    NoteKind::Footnote => &before.notes.footnotes,
                    NoteKind::Endnote => &before.notes.endnotes,
                };
                let (_, old_raw) = old_part
                    .as_ref()
                    .and_then(Option::as_ref)
                    .ok_or("original note XML is missing")?;
                let (raw, id) = self
                    .note_paragraph_xml_mut_in(*index, &mut notes)
                    .ok_or("note paragraph XML is missing")?;
                let bound = bind_note_paragraph(current, raw, id);
                (old_raw, raw, Some(bound))
            } else {
                let Some(raw) = self.raw_document.as_mut() else {
                    continue;
                };
                (old_raw, raw, None)
            };
            let current = bound_note.as_ref().unwrap_or(current);
            let mut changes = record_paragraph_changes(
                old,
                current,
                old_raw,
                raw,
                &session,
                &mut self.next_revision_id,
                &mut seen_ids,
            );
            let paragraph_properties = current
                .node_id
                .and_then(|id| raw.element(id))
                .and_then(|paragraph| child(paragraph, "w:pPr"));
            let mark_parent = paragraph_properties.map(|properties| properties.id);
            let note_change = kind.map(|_| {
                let change = paragraph_properties.and_then(|props| child(props, "w:pPrChange"));
                (
                    change.is_some(),
                    change.and_then(|change| attr(change, "w:author")),
                )
            });
            // Preserve the stamp in the semantic model too: the next run
            // serialization must not erase a direct OOXML property revision.
            if changes.is_empty() && note_change.is_none() {
                continue;
            }
            if let Some(paragraph) = self.paragraph_mut(*index) {
                if let Some((change, raw_change)) = mark_parent.and_then(|id| changes.remove(&id)) {
                    let properties = paragraph
                        .properties
                        .get_or_insert_with(Default::default)
                        .mark_run_properties
                        .get_or_insert_with(Default::default);
                    properties.change = Some(change);
                    properties.preserved_rpr.0.retain(
                        |node| !matches!(node, XmlNode::Element(e) if e.name == "w:rPrChange"),
                    );
                    properties
                        .preserved_rpr
                        .0
                        .push(XmlNode::Element(raw_change));
                }
                for (ordinal, run) in paragraph.runs.iter_mut().enumerate() {
                    if changes.is_empty() {
                        break;
                    }
                    let id = if let Some(bound) = &bound_note {
                        bound.runs.get(ordinal).and_then(|run| run.node_id)
                    } else {
                        run.node_id
                    };
                    if let Some((change, raw_change)) = id.and_then(|id| changes.remove(&id)) {
                        let properties = run.properties.get_or_insert_with(Default::default);
                        properties.change = Some(change);
                        properties.preserved_rpr.0.retain(
                            |node| !matches!(node, XmlNode::Element(e) if e.name == "w:rPrChange"),
                        );
                        properties
                            .preserved_rpr
                            .0
                            .push(XmlNode::Element(raw_change));
                    }
                }
                if let Some((has_change, author)) = note_change {
                    let props = paragraph.properties.get_or_insert_with(Default::default);
                    props.has_format_change = has_change;
                    props.format_change_author = author.map(Into::into);
                }
            }
        }
        self.write_formatting_note_parts(notes)
    }

    /// Serializes each note part once after the revision pass.
    fn write_formatting_note_parts(&mut self, notes: NoteParts) -> Result<(), String> {
        for (part, raw) in [notes.footnotes, notes.endnotes]
            .into_iter()
            .filter_map(Option::flatten)
        {
            self.upsert_xml_part_content(
                &part,
                raw.to_string().map_err(|error| error.to_string())?,
            );
        }
        Ok(())
    }

    pub(crate) fn formatting_revision_snapshots(&self) -> Vec<HeadlessRevisionSnapshot> {
        let Some(raw) = self.raw_document.as_ref() else {
            return Vec::new();
        };
        let mut result = Vec::new();
        // Each notes part is parsed once, not once per note paragraph.
        let mut note_parts = NoteParts::default();
        for index in 0..self.paragraph_count() {
            let Some(paragraph) = self.paragraph(index) else {
                continue;
            };
            let note = self.note_paragraph_xml_in(index, &mut note_parts);
            let bound = note.map(|(raw, id)| bind_note_paragraph(paragraph, raw, id));
            let paragraph = bound.as_ref().unwrap_or(paragraph);
            let raw = note.map(|(raw, _)| raw).unwrap_or(raw);
            let text: String = paragraph.runs.iter().map(|run| run.text.as_str()).collect();
            let mut append = |parent_id: Option<XmlNodeId>,
                              property: &str,
                              change: &str,
                              kind: &str,
                              start: usize,
                              end: usize,
                              text: String,
                              paragraph_mark: bool| {
                let Some(change) = parent_id
                    .and_then(|id| raw.element(id))
                    .and_then(|parent| child(parent, property))
                    .and_then(|props| child(props, change))
                else {
                    return;
                };
                result.push(HeadlessRevisionSnapshot {
                    id: attr(change, "w:id"),
                    kind: kind.into(),
                    author: attr(change, "w:author"),
                    date: attr(change, "w:date"),
                    date_utc: attr(change, "w16du:dateUtc"),
                    paragraph: index,
                    start_offset: start,
                    end_offset: end,
                    text,
                    paragraph_mark,
                });
            };
            append(
                paragraph.node_id,
                "w:pPr",
                "w:pPrChange",
                "paragraphFormat",
                0,
                text.len(),
                text,
                false,
            );
            let mut offset = 0;
            for run in &paragraph.runs {
                append(
                    run.node_id,
                    "w:rPr",
                    "w:rPrChange",
                    "runFormat",
                    offset,
                    offset + run.text.len(),
                    run.text.clone(),
                    false,
                );
                offset += run.text.len();
            }
            append(
                paragraph
                    .node_id
                    .and_then(|id| raw.element(id))
                    .and_then(|p| child(p, "w:pPr"))
                    .map(|p| p.id),
                "w:rPr",
                "w:rPrChange",
                "runFormat",
                offset,
                offset,
                String::new(),
                true,
            );
        }
        result
    }

    pub(super) fn decide_formatting_revisions(
        &mut self,
        decision: RevisionDecision,
        start: usize,
        end: usize,
        ids: Option<RevisionIdFilter<'_>>,
        targets: Option<&RevisionTargets>,
    ) -> Result<usize, String> {
        let selected = self
            .formatting_revision_snapshots()
            .into_iter()
            .filter(|revision| {
                start <= revision.paragraph
                    && revision.paragraph <= end
                    && ids.is_none_or(|filter| filter.matches(revision.id.as_deref()))
                    && targets.is_none_or(|targets| {
                        targets.contains_format(
                            revision.paragraph,
                            revision.start_offset,
                            revision.end_offset,
                            revision.id.as_deref(),
                            &revision.kind,
                        )
                    })
            })
            .collect::<Vec<_>>();
        let mut note_parts = NoteParts::default();
        for revisions in selected.chunk_by(|a, b| a.paragraph == b.paragraph) {
            let index = revisions[0].paragraph;
            let paragraph = self
                .paragraph(index)
                .ok_or("formatting revision paragraph missing")?;
            let mut note = self.note_paragraph_xml_mut_in(index, &mut note_parts);
            let bound = note
                .as_ref()
                .map(|(raw, id)| bind_note_paragraph(paragraph, raw, *id));
            for revision in revisions {
                let paragraph = bound
                    .as_ref()
                    .or_else(|| self.paragraph(index))
                    .ok_or("formatting revision paragraph missing")?;
                let raw = note
                    .as_ref()
                    .map(|(raw, _)| &**raw)
                    .or(self.raw_document.as_ref());
                let (parent, property, change) = if revision.kind == "paragraphFormat" {
                    (paragraph.node_id, "w:pPr", "w:pPrChange")
                } else if revision.paragraph_mark {
                    (
                        paragraph
                            .node_id
                            .and_then(|id| raw?.element(id))
                            .and_then(|p| child(p, "w:pPr"))
                            .map(|p| p.id),
                        "w:rPr",
                        "w:rPrChange",
                    )
                } else {
                    let mut offset = 0;
                    let run = paragraph.runs.iter().find(|run| {
                        let from = offset;
                        offset += run.text.len();
                        from == revision.start_offset
                            && offset == revision.end_offset
                            && run.node_id.and_then(|id| {
                                let raw = raw?;
                                let change =
                                    child(child(raw.element(id)?, "w:rPr")?, "w:rPrChange")?;
                                attr(change, "w:id")
                            }) == revision.id
                    });
                    (run.and_then(|run| run.node_id), "w:rPr", "w:rPrChange")
                };
                let raw = if let Some((raw, _)) = note.as_mut() {
                    &mut **raw
                } else if let Some(raw) = self.raw_document.as_mut() {
                    raw
                } else {
                    continue;
                };
                let props = parent
                    .and_then(|id| raw.element(id))
                    .and_then(|parent| child(parent, property))
                    .cloned()
                    .ok_or("formatting revision properties missing")?;
                let mut replacement = if decision == RevisionDecision::Reject {
                    child(&props, change)
                        .and_then(|change| child(change, property))
                        .cloned()
                        .unwrap_or_else(|| raw.create_element(property, Vec::new(), Vec::new()))
                } else {
                    props.clone()
                };
                if decision == RevisionDecision::Reject && property == "w:pPr" {
                    // Reject paragraph formatting without deleting the independently
                    // tracked paragraph mark or the paragraph's section boundary.
                    replacement.children.extend(props.children.iter().filter(|node|
                        matches!(node, XmlNode::Element(e) if e.name == "w:rPr" || e.name == "w:sectPr")
                    ).cloned());
                }
                if decision == RevisionDecision::Reject && revision.paragraph_mark {
                    // Whether the mark was put in or taken out is decided apart.
                    let mark: Vec<_> = elements(&props)
                        .filter(|e| is_mark_revision(e) && child(&replacement, &e.name).is_none())
                        .cloned()
                        .map(XmlNode::Element)
                        .collect();
                    replacement.children.splice(0..0, mark);
                }
                replacement.id = props.id;
                replacement
                    .children
                    .retain(|node| !matches!(node, XmlNode::Element(e) if e.name == change));
                if let Some(parent_id) = parent {
                    if let Some(node) = raw.element_mut(parent_id).and_then(|parent| {
                        parent
                            .children
                            .iter_mut()
                            .find(|node| matches!(node, XmlNode::Element(e) if e.name == property))
                    }) {
                        *node = XmlNode::Element(replacement);
                        raw.rebuild_index_for_subtree(parent_id);
                    }
                }
            }
        }
        self.write_formatting_note_parts(note_parts)?;
        if !selected.is_empty() {
            self.refresh_formatting_from_xml()?;
            self.refresh_revision_counter();
        }
        Ok(selected.len())
    }

    /// Reparse properties only: resolved fields, images, notes and editing state
    /// remain attached to their existing semantic nodes.
    fn refresh_formatting_from_xml(&mut self) -> Result<(), String> {
        let Some(raw) = self.raw_document.as_ref() else {
            return Ok(());
        };
        let xml = raw.to_string().map_err(|error| error.to_string())?;
        let mut parsed = DocumentParser::new()
            .parse_document_xml(&xml)
            .map_err(|error| error.to_string())?;
        if let Some(body) = parsed.body.as_mut() {
            Self::capture_direct_run_fonts(&mut body.elements);
        }
        attach_document_xml_ids(&mut parsed, raw).map_err(|error| format!("{error:?}"))?;
        attach_text_box_xml_ids(&mut parsed, raw);
        if let Some(body) = parsed.body.as_mut() {
            Self::capture_preserved_run_props(&mut body.elements, raw);
        }
        for kind in [NoteKind::Footnote, NoteKind::Endnote] {
            if let Ok(part) = self.resolve_existing_notes_part_path(kind) {
                if let Some(xml) = self.read_xml_part_content(&part) {
                    let mut notes = DocumentParser::new()
                        .parse_notes_xml(&xml, kind.note_tag().as_bytes())
                        .map_err(|error| error.to_string())?;
                    Self::capture_note_run_props(&mut notes, &xml, kind.note_tag());
                    let notes = notes
                        .into_iter()
                        .filter(|note| {
                            self.document.as_ref().is_some_and(|document| match kind {
                                NoteKind::Footnote => document.footnotes.contains_key(&note.id),
                                NoteKind::Endnote => document.endnotes.contains_key(&note.id),
                            })
                        })
                        .map(|note| (note.id.clone(), note))
                        .collect();
                    match kind {
                        NoteKind::Footnote => parsed.footnotes = notes,
                        NoteKind::Endnote => parsed.endnotes = notes,
                    }
                }
            }
        }
        if let Some(styles) = self.styles_part.as_ref() {
            Self::apply_style_paragraph_defaults_to_document(
                &mut parsed,
                styles,
                self.loaded_document_settings()
                    .compat
                    .setting_on("overrideTableStyleFontSizeAndJustification"),
            );
            Self::apply_table_styles_to_document(&mut parsed, styles);
            Self::apply_style_numbering_to_document(&mut parsed, styles);
            Self::apply_run_font_defaults_to_document(&mut parsed, styles);
        }
        if let Some(theme) = self.loaded_theme_part() {
            Self::apply_theme_to_document(
                &mut parsed,
                &theme,
                &self.loaded_document_settings().color_scheme_mapping,
            );
        }
        let original = self.document.replace(Rc::new(parsed));
        self.rebuild_paragraph_surfaces();
        let properties = (0..self.paragraph_count())
            .filter_map(|index| Some((self.paragraph_surfaces.get(index)?, self.paragraph(index)?)))
            .map(|(surface, paragraph)| {
                (
                    paragraph.node_id,
                    surface.clone(),
                    paragraph.properties.clone(),
                    paragraph
                        .runs
                        .iter()
                        .map(|run| (run.node_id, run.properties.clone()))
                        .collect::<Vec<_>>(),
                )
            })
            .collect::<Vec<_>>();
        self.document = original;
        self.rebuild_paragraph_surfaces();
        let mut unbound_runs = Vec::new();
        for index in 0..self.paragraph_count() {
            let surface = self.paragraph_surfaces.get(index).cloned();
            if let Some(paragraph) = self.paragraph_mut(index) {
                // A text box or note paragraph has no XML id: it is found by
                // where it sits. Not by its index — the parse leaves out the
                // paragraph a load gives a textless shape, so every unbound
                // paragraph after one took the formatting of the next.
                let saved = properties.iter().find(|(id, saved_surface, _, _)| {
                    if paragraph.node_id.is_none() {
                        id.is_none() && Some(saved_surface) == surface.as_ref()
                    } else {
                        *id == paragraph.node_id
                    }
                });
                if let Some((_, _, props, runs)) = saved {
                    paragraph.properties = props.clone();
                    for (run_index, run) in paragraph.runs.iter_mut().enumerate() {
                        let saved = if paragraph.node_id.is_none() {
                            runs.get(run_index)
                        } else {
                            run.node_id.and_then(|node_id| {
                                runs.iter().find(|(id, _)| *id == Some(node_id))
                            })
                        };
                        match saved {
                            Some((_, props)) => run.properties = props.clone(),
                            // A run with no XML of its own (an empty paragraph's)
                            // is not in the reparse. It kept the fonts its old
                            // style gave it, which the next text typed there
                            // took: refilled below from the style it has now.
                            None => {
                                if let Some(props) = run.properties.as_mut() {
                                    props.keep_only_stated_font_properties();
                                    unbound_runs.push(index);
                                }
                            }
                        }
                    }
                }
            }
        }
        // A section-ending paragraph's section was read again with the rest.
        if let Some(document) = self.document_mut() {
            Self::rebuild_section_ranges(document);
        }
        unbound_runs.dedup();
        if !unbound_runs.is_empty() {
            let theme = self.loaded_theme_part();
            for index in unbound_runs {
                self.apply_run_font_defaults_at(index);
                if let Some(theme) = theme.as_ref() {
                    self.apply_theme_fonts_at(index, theme);
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod signature_tests {
    use super::*;

    fn changed(before: &str, after: &str) -> bool {
        let before = DocxXmlDocument::parse(before).unwrap();
        let after = DocxXmlDocument::parse(after).unwrap();
        formatting_changed(Some(before.root()), Some(after.root()))
    }

    #[test]
    fn property_signature_ignores_top_level_property_order() {
        assert!(!changed(
            "<w:rPr><w:sz w:val=\"24\"/><w:szCs w:val=\"24\"/></w:rPr>",
            "<w:rPr><w:szCs w:val=\"24\"/><w:sz w:val=\"24\"/></w:rPr>",
        ));
    }

    #[test]
    fn property_signature_preserves_alternate_content_choice_precedence() {
        // The first supported Choice wins. Changing its place changes the
        // selected formatting, even though the same child elements remain.
        let before = "<w:rPr><mc:AlternateContent><mc:Choice Requires=\"w14\"><w:b/></mc:Choice><mc:Choice Requires=\"w14\"><w:i/></mc:Choice><mc:Fallback/></mc:AlternateContent></w:rPr>";
        let after = "<w:rPr><mc:AlternateContent><mc:Choice Requires=\"w14\"><w:i/></mc:Choice><mc:Choice Requires=\"w14\"><w:b/></mc:Choice><mc:Fallback/></mc:AlternateContent></w:rPr>";
        assert!(!changed(before, before));
        assert!(changed(before, after));
    }

    #[test]
    fn recording_format_changes_keeps_revision_paths_without_full_index_rebuilds() {
        let paragraph = |changed| {
            let (alignment, mark_size, run_properties) = if changed {
                ("right", 28, "<w:rPr><w:b/></w:rPr>")
            } else {
                ("left", 20, "")
            };
            let runs = format!("<w:r>{run_properties}<w:t>日本語</w:t></w:r>").repeat(30);
            let existing = r#"<w:r><w:rPr><w:i/><w:rPrChange w:id="7"><w:rPr/></w:rPrChange></w:rPr><w:t>copied</w:t></w:r>"#;
            let xml = format!(
                r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body><w:p><w:pPr><w:jc w:val="{alignment}"/><w:rPr><w:sz w:val="{mark_size}"/></w:rPr></w:pPr><w:hyperlink w:anchor="target">{existing}{existing}{runs}</w:hyperlink></w:p><w:p><w:r><w:t>untouched</w:t></w:r></w:p></w:body></w:document>"#
            );
            let raw = DocxXmlDocument::parse(&xml).unwrap();
            let mut document = DocumentParser::new().parse_document_xml(&xml).unwrap();
            attach_document_xml_ids(&mut document, &raw).unwrap();
            let BodyElement::Paragraph(paragraph) = document.body.unwrap().elements.remove(0)
            else {
                panic!("missing test paragraph");
            };
            (raw, paragraph)
        };
        let (old_raw, old) = paragraph(false);
        let (mut raw, current) = paragraph(true);
        let before_xml = raw.to_string().unwrap();
        raw.begin_edit_journal();
        let walks_before = DocxXmlDocument::full_index_rebuilds();
        let mut next_id = 100;
        let mut seen = std::collections::HashSet::new();
        let changes = record_paragraph_changes(
            &old,
            &current,
            &old_raw,
            &mut raw,
            &RevisionSession::default(),
            &mut next_id,
            &mut seen,
        );

        let current_xml = raw.element(current.node_id.unwrap()).unwrap();
        let properties = child(current_xml, "w:pPr").unwrap();
        let paragraph_change = child(properties, "w:pPrChange").unwrap();
        let mark_properties = child(properties, "w:rPr").unwrap();
        let mark_change = child(mark_properties, "w:rPrChange").unwrap();
        assert_eq!(raw.parent_id(paragraph_change.id), Some(properties.id));
        assert_eq!(raw.parent_id(mark_change.id), Some(mark_properties.id));
        let link = child(current_xml, "w:hyperlink").unwrap();
        let run_changes: Vec<_> = link
            .children
            .iter()
            .filter_map(|node| match node {
                XmlNode::Element(run) => child(child(run, "w:rPr")?, "w:rPrChange"),
                _ => None,
            })
            .collect();
        assert_eq!(run_changes.len(), 32);
        assert_eq!(attr(run_changes[0], "w:id").as_deref(), Some("7"));
        assert_ne!(attr(run_changes[1], "w:id").as_deref(), Some("7"));
        for change in run_changes
            .into_iter()
            .chain([paragraph_change, mark_change])
        {
            assert_eq!(raw.element(change.id).unwrap().name, change.name);
        }
        assert_eq!(seen.len(), 34);
        assert_eq!(changes.len(), 32);
        assert_eq!(DocxXmlDocument::full_index_rebuilds(), walks_before);

        let journal = raw.finish_edit_journal().unwrap();
        raw.roll_back(journal).unwrap();
        assert_eq!(raw.to_string().unwrap(), before_xml);
        for run in current.runs {
            assert_eq!(raw.element(run.node_id.unwrap()).unwrap().name, "w:r");
        }
    }

    #[test]
    fn split_text_and_note_marks_at_the_same_offset_keep_their_formatting_baselines() {
        let paragraph = |runs: &str| {
            let xml = format!(
                r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body><w:p>{runs}</w:p></w:body></w:document>"#
            );
            let raw = DocxXmlDocument::parse(&xml).unwrap();
            let mut document = DocumentParser::new().parse_document_xml(&xml).unwrap();
            attach_document_xml_ids(&mut document, &raw).unwrap();
            let BodyElement::Paragraph(paragraph) = document.body.unwrap().elements.remove(0)
            else {
                panic!("missing test paragraph");
            };
            (raw, paragraph)
        };
        let (old_raw, old) = paragraph(concat!(
            r#"<w:r><w:rPr><w:b/></w:rPr><w:t>日本語</w:t></w:r>"#,
            r#"<w:r><w:rPr><w:i/></w:rPr><w:footnoteReference w:id="1"/></w:r>"#,
            r#"<w:r><w:rPr><w:color w:val="008800"/></w:rPr><w:footnoteReference w:id="2"/></w:r>"#,
            r#"<w:r><w:rPr><w:u w:val="single"/></w:rPr><w:t>A</w:t></w:r>"#,
            r#"<w:r><w:rPr><w:b/></w:rPr><w:t>BC</w:t></w:r>"#,
        ));
        let (mut raw, current) = paragraph(concat!(
            r#"<w:r><w:rPr><w:b/></w:rPr><w:t>日</w:t></w:r>"#,
            r#"<w:r><w:rPr><w:smallCaps/></w:rPr><w:footnoteReference w:id="3"/></w:r>"#,
            r#"<w:r><w:rPr><w:strike/></w:rPr><w:t>本語</w:t></w:r>"#,
            r#"<w:r><w:rPr><w:b/></w:rPr><w:footnoteReference w:id="1"/></w:r>"#,
            r#"<w:r><w:rPr><w:i/></w:rPr><w:footnoteReference w:id="2"/></w:r>"#,
            r#"<w:r><w:rPr><w:smallCaps/></w:rPr><w:footnoteReference w:id="4"/></w:r>"#,
            r#"<w:r><w:rPr><w:strike/></w:rPr><w:t>ABC</w:t></w:r>"#,
        ));
        let mut next_revision_id = 10;
        let mut seen_ids = std::collections::HashSet::new();
        let changes = record_paragraph_changes(
            &old,
            &current,
            &old_raw,
            &mut raw,
            &RevisionSession::default(),
            &mut next_revision_id,
            &mut seen_ids,
        );
        let previous: Vec<_> = current
            .runs
            .iter()
            .map(|run| {
                let (_, change) = changes.get(&run.node_id.unwrap())?;
                let previous = child(change, "w:rPr")?;
                previous.children.iter().find_map(|node| match node {
                    XmlNode::Element(element) => Some(element.name.as_str()),
                    _ => None,
                })
            })
            .collect();
        assert_eq!(
            previous,
            [
                None,
                None,
                Some("w:b"),
                Some("w:i"),
                Some("w:color"),
                None,
                Some("w:u"),
            ]
        );
    }
}
