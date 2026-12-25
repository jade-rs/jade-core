use crate::document::{
    BorderEdge, DropCap, DropCapKind, Indent, ParagraphBorders, RunProperties, Shading, Spacing,
    TabStop,
};
use crate::docx_xml::{DocxXmlDocument, XmlAttribute, XmlElement, XmlNode, XmlNodeId};
use crate::word_document::WordDocument;

pub(crate) fn sync_paragraph_alignment_xml(
    word_doc: &mut WordDocument,
    paragraph_index: usize,
    alignment: Option<&str>,
) {
    sync_paragraph_properties_xml(word_doc, paragraph_index, |raw, paragraph_properties| {
        set_paragraph_alignment_xml(raw, paragraph_properties, alignment);
    });
}

/// Update only the alignment property, preserving other paragraph XML.
pub(crate) fn set_paragraph_alignment_xml(
    raw: &mut DocxXmlDocument,
    properties: &mut XmlElement,
    alignment: Option<&str>,
) {
    match alignment.and_then(normalize_alignment) {
        Some(value) => upsert_paragraph_property_child_with_value(raw, properties, "w:jc", &value),
        None => remove_paragraph_property_child(properties, "w:jc"),
    }
}

pub(crate) fn sync_paragraph_bidi_xml(
    word_doc: &mut WordDocument,
    paragraph_index: usize,
    bidi: Option<bool>,
) {
    sync_paragraph_properties_xml(
        word_doc,
        paragraph_index,
        |raw, paragraph_properties| match bidi {
            Some(value) => upsert_paragraph_property_child_with_value(
                raw,
                paragraph_properties,
                "w:bidi",
                if value { "1" } else { "0" },
            ),
            None => remove_paragraph_property_child(paragraph_properties, "w:bidi"),
        },
    );
}

/// Store an explicit value so enabling overrides an inherited off setting.
pub(crate) fn sync_paragraph_snap_to_grid_xml(
    word_doc: &mut WordDocument,
    paragraph_index: usize,
    snap: bool,
) {
    sync_paragraph_properties_xml(word_doc, paragraph_index, |raw, paragraph_properties| {
        upsert_paragraph_property_child_with_value(
            raw,
            paragraph_properties,
            "w:snapToGrid",
            if snap { "1" } else { "0" },
        );
    });
}

/// Sets (`Some`) or removes (`None`) a `w:val` paragraph property such as
/// `w:kinsoku` or `w:autoSpaceDE`, keeping the rest of the paragraph's XML.
pub(crate) fn sync_paragraph_value_xml(
    word_doc: &mut WordDocument,
    paragraph_index: usize,
    tag: &str,
    value: Option<&str>,
) {
    sync_paragraph_properties_xml(
        word_doc,
        paragraph_index,
        |raw, paragraph_properties| match value {
            Some(value) => {
                upsert_paragraph_property_child_with_value(raw, paragraph_properties, tag, value)
            }
            None => remove_paragraph_property_child(paragraph_properties, tag),
        },
    );
}

pub(crate) fn sync_paragraph_style_xml(
    word_doc: &mut WordDocument,
    paragraph_index: usize,
    style_id: Option<&str>,
) {
    let style_id = style_id.map(|value| value.to_string());
    sync_paragraph_properties_xml(word_doc, paragraph_index, |raw, paragraph_properties| {
        match style_id.as_deref() {
            Some(value) if !value.is_empty() => {
                upsert_paragraph_property_child_with_value(
                    raw,
                    paragraph_properties,
                    "w:pStyle",
                    value,
                );
            }
            _ => {
                remove_paragraph_property_child(paragraph_properties, "w:pStyle");
            }
        }
    });
}

pub(crate) fn sync_paragraph_drop_cap_xml(
    word_doc: &mut WordDocument,
    paragraph_index: usize,
    drop_cap: Option<DropCap>,
) {
    sync_paragraph_properties_xml(word_doc, paragraph_index, |raw, paragraph_properties| {
        remove_paragraph_property_child(paragraph_properties, "w:framePr");
        let Some(drop_cap) = drop_cap else {
            return;
        };
        let kind = match drop_cap.kind {
            DropCapKind::Drop => "drop",
            DropCapKind::Margin => "margin",
        };
        let child = raw.create_element(
            "w:framePr",
            vec![
                XmlAttribute {
                    name: "w:dropCap".to_string(),
                    value: kind.to_string(),
                },
                XmlAttribute {
                    name: "w:lines".to_string(),
                    value: drop_cap.lines.clamp(1, 10).to_string(),
                },
                XmlAttribute {
                    name: "w:wrap".to_string(),
                    value: "around".to_string(),
                },
                XmlAttribute {
                    name: "w:vAnchor".to_string(),
                    value: "text".to_string(),
                },
                XmlAttribute {
                    name: "w:hAnchor".to_string(),
                    value: "text".to_string(),
                },
            ],
            Vec::new(),
        );
        paragraph_properties
            .children
            .insert(0, XmlNode::Element(child));
    });
}

/// Writes paragraph `paragraph_index`'s `w:framePr` for a text frame, or
/// removes it.
pub(crate) fn sync_paragraph_frame_xml(
    word_doc: &mut WordDocument,
    paragraph_index: usize,
    frame: Option<&crate::document::ParagraphFrame>,
) {
    sync_paragraph_properties_xml(word_doc, paragraph_index, |raw, paragraph_properties| {
        remove_paragraph_property_child(paragraph_properties, "w:framePr");
        let Some(frame) = frame else {
            return;
        };
        let child = raw.create_element(
            "w:framePr",
            crate::commands::set_paragraph_frame::frame_attributes(frame)
                .into_iter()
                .map(|(name, value)| XmlAttribute {
                    name: name.to_string(),
                    value,
                })
                .collect(),
            Vec::new(),
        );
        insert_paragraph_property_child(paragraph_properties, child);
    });
}

/// Direct attributes named by an edit, rather than every materialized style value.
#[derive(Clone, Copy)]
pub(crate) struct IndentXmlChange {
    pub left: bool,
    pub right: bool,
    pub special: bool,
    pub bidi: bool,
}

impl IndentXmlChange {
    fn includes(self, name: &str) -> bool {
        match name {
            "w:left" | "w:leftChars" => self.left,
            "w:right" | "w:rightChars" => self.right,
            "w:start" | "w:startChars" => {
                if self.bidi {
                    self.right
                } else {
                    self.left
                }
            }
            "w:end" | "w:endChars" => {
                if self.bidi {
                    self.left
                } else {
                    self.right
                }
            }
            "w:firstLine" | "w:firstLineChars" | "w:hanging" | "w:hangingChars" => self.special,
            _ => false,
        }
    }
}

pub(crate) fn sync_paragraph_indent_xml(
    word_doc: &mut WordDocument,
    paragraph_index: usize,
    indent: Option<&Indent>,
    change: IndentXmlChange,
) {
    let indent = indent.cloned();
    sync_paragraph_properties_xml(word_doc, paragraph_index, |raw, paragraph_properties| {
        set_paragraph_indent_xml_inner(raw, paragraph_properties, indent.as_ref(), Some(change));
    });
}

/// Word's Ctrl+Q: removes every managed direct-formatting child of `w:pPr`
/// while leaving `w:pStyle`, `w:numPr`, `w:rPr`, and section properties in
/// place.
pub(crate) fn sync_reset_paragraph_formatting_xml(
    word_doc: &mut WordDocument,
    paragraph_index: usize,
) {
    sync_paragraph_properties_xml(word_doc, paragraph_index, |_raw, paragraph_properties| {
        reset_paragraph_formatting_xml(paragraph_properties);
    });
}

pub(crate) fn reset_paragraph_formatting_xml(paragraph_properties: &mut XmlElement) {
    for tag in [
        "w:jc",
        "w:ind",
        "w:spacing",
        "w:shd",
        "w:pBdr",
        "w:tabs",
        "w:mirrorIndents",
        "w:textAlignment",
        "w:framePr",
        "w:contextualSpacing",
    ] {
        remove_paragraph_property_child(paragraph_properties, tag);
    }
}

/// Writes an on/off paragraph property (`w:keepNext`, `w:keepLines`,
/// `w:pageBreakBefore`, `w:widowControl`) as direct formatting: the bare
/// element for on, `w:val="0"` for off — which overrides a style that turns
/// it on — in its `CT_PPrBase` place.
pub(crate) fn sync_paragraph_toggle_xml(
    word_doc: &mut WordDocument,
    paragraph_index: usize,
    tag: &'static str,
    on: bool,
) {
    sync_paragraph_properties_xml(word_doc, paragraph_index, |raw, paragraph_properties| {
        remove_paragraph_property_child(paragraph_properties, tag);
        let attributes = if on {
            Vec::new()
        } else {
            vec![XmlAttribute {
                name: "w:val".to_string(),
                value: "0".to_string(),
            }]
        };
        let child = raw.create_element(tag, attributes, Vec::new());
        insert_paragraph_property_child(paragraph_properties, child);
    });
}

/// Puts `child` in the paragraph's `w:pPr` in its `CT_PPrBase` place,
/// replacing one of the same name, or takes that one away (`None`).
pub(crate) fn sync_paragraph_child_xml(
    word_doc: &mut WordDocument,
    paragraph_index: usize,
    tag: &'static str,
    attributes: Option<Vec<XmlAttribute>>,
) {
    sync_paragraph_properties_xml(word_doc, paragraph_index, |raw, paragraph_properties| {
        remove_paragraph_property_child(paragraph_properties, tag);
        if let Some(attributes) = attributes.clone() {
            let child = raw.create_element(tag, attributes, Vec::new());
            insert_paragraph_property_child(paragraph_properties, child);
        }
    });
}

/// Clearing a visual property must also suppress a value supplied by the style.
/// Removing its XML alone would reveal that inherited value on the next load.
pub(crate) fn paragraph_shading_override(
    document: &WordDocument,
    index: usize,
    shading: Option<Shading>,
) -> Option<Shading> {
    shading.or_else(|| {
        inherited_visual_properties(document, index)
            .shading
            .map(|_| Shading {
                val: Some("nil".into()),
                color: None,
                fill: None,
                ..Default::default()
            })
    })
}

pub(crate) fn paragraph_borders_override(
    document: &WordDocument,
    index: usize,
    borders: Option<ParagraphBorders>,
) -> Option<ParagraphBorders> {
    let borders = borders.filter(|borders| !borders.is_empty());
    if inherited_visual_properties(document, index)
        .borders
        .is_none()
    {
        return borders;
    }
    let nil = Some(BorderEdge {
        val: Some("nil".into()),
        ..Default::default()
    });
    let disabled = ParagraphBorders {
        top: nil.clone(),
        bottom: nil.clone(),
        left: nil.clone(),
        right: nil.clone(),
        between: nil.clone(),
        bar: nil,
    };
    // The command accepts a complete effective box, not a partial style patch.
    // Suppress omitted edges so Word cannot recover them from the style.
    let mut borders = borders.unwrap_or_default();
    borders.inherit_missing_from(&disabled);
    Some(borders)
}

fn inherited_visual_properties(
    document: &WordDocument,
    index: usize,
) -> crate::document::ParagraphProperties {
    let style = document
        .paragraph(index)
        .and_then(|paragraph| paragraph.properties.as_ref())
        .and_then(|properties| properties.style.as_deref());
    document
        .inherited_paragraph_properties(index, style)
        .unwrap_or_default()
}

pub(crate) fn sync_paragraph_shading_xml(
    word_doc: &mut WordDocument,
    paragraph_index: usize,
    shading: Option<&Shading>,
) {
    let shading = shading.cloned();
    sync_paragraph_properties_xml(word_doc, paragraph_index, |raw, paragraph_properties| {
        set_paragraph_shading_xml(raw, paragraph_properties, shading.as_ref());
    });
}

pub(crate) fn set_paragraph_shading_xml(
    raw: &mut DocxXmlDocument,
    paragraph_properties: &mut XmlElement,
    shading: Option<&Shading>,
) {
    remove_paragraph_property_child(paragraph_properties, "w:shd");
    let Some(shading) = shading else {
        return;
    };
    let mut attributes = Vec::new();
    if let Some(value) = shading.val.as_deref() {
        attributes.push(XmlAttribute {
            name: "w:val".to_string(),
            value: value.to_string(),
        });
    }
    if let Some(color) = shading.color.as_deref() {
        attributes.push(XmlAttribute {
            name: "w:color".to_string(),
            value: color.trim_start_matches('#').to_string(),
        });
    }
    if let Some(fill) = shading.fill.as_deref() {
        attributes.push(XmlAttribute {
            name: "w:fill".to_string(),
            value: fill.trim_start_matches('#').to_string(),
        });
    }
    for (name, value) in shading.theme_attributes() {
        attributes.push(XmlAttribute {
            name: name.to_string(),
            value: value.to_string(),
        });
    }
    if attributes.is_empty() {
        return;
    }
    let child = raw.create_element("w:shd", attributes, Vec::new());
    insert_paragraph_property_child(paragraph_properties, child);
}

pub(crate) fn sync_paragraph_borders_xml(
    word_doc: &mut WordDocument,
    paragraph_index: usize,
    borders: Option<&ParagraphBorders>,
) {
    let borders = borders.cloned();
    sync_paragraph_properties_xml(word_doc, paragraph_index, |raw, paragraph_properties| {
        remove_paragraph_property_child(paragraph_properties, "w:pBdr");
        let Some(borders) = borders.as_ref() else {
            return;
        };
        let mut children = Vec::new();
        for (name, edge) in [
            ("w:top", borders.top.as_ref()),
            ("w:left", borders.left.as_ref()),
            ("w:bottom", borders.bottom.as_ref()),
            ("w:right", borders.right.as_ref()),
            ("w:between", borders.between.as_ref()),
            ("w:bar", borders.bar.as_ref()),
        ] {
            let Some(edge) = edge else { continue };
            children.push(XmlNode::Element(create_border_edge(raw, name, edge)));
        }
        if children.is_empty() {
            return;
        }
        let child = raw.create_element_preserving_child_ids("w:pBdr", Vec::new(), children);
        insert_paragraph_property_child(paragraph_properties, child);
    });
}

/// Writes a paragraph on/off switch (`w:contextualSpacing`,
/// `w:suppressLineNumbers`, …): `Some(true)` the bare element, `Some(false)`
/// `w:val="0"` (which turns off what the style turns on), `None` none.
pub(crate) fn sync_paragraph_flag_xml(
    word_doc: &mut WordDocument,
    paragraph_index: usize,
    tag: &'static str,
    value: Option<bool>,
) {
    sync_paragraph_properties_xml(word_doc, paragraph_index, |raw, paragraph_properties| {
        remove_paragraph_property_child(paragraph_properties, tag);
        let Some(value) = value else {
            return;
        };
        let attributes = if value {
            Vec::new()
        } else {
            vec![XmlAttribute {
                name: "w:val".to_string(),
                value: "0".to_string(),
            }]
        };
        let child = raw.create_element(tag, attributes, Vec::new());
        insert_paragraph_property_child(paragraph_properties, child);
    });
}

/// Writes the paragraph's own `w:tabs`, positions in points, or takes it off
/// when `tabs` is empty.
pub(crate) fn sync_paragraph_tabs_xml(
    word_doc: &mut WordDocument,
    paragraph_index: usize,
    tabs: &[TabStop],
) {
    let tabs = tabs.to_vec();
    sync_paragraph_properties_xml(word_doc, paragraph_index, |raw, paragraph_properties| {
        set_paragraph_tabs_xml(raw, paragraph_properties, &tabs);
    });
}

/// Writes tab stops into either a body or header/footer paragraph's properties.
pub(crate) fn set_paragraph_tabs_xml(
    raw: &mut DocxXmlDocument,
    paragraph_properties: &mut XmlElement,
    tabs: &[TabStop],
) {
    remove_paragraph_property_child(paragraph_properties, "w:tabs");
    let children: Vec<XmlNode> = tabs
        .iter()
        .filter_map(|tab| {
            let position = tab.position?;
            let mut attributes = vec![XmlAttribute {
                name: "w:val".to_string(),
                value: tab.kind.clone().unwrap_or_else(|| "left".to_string()),
            }];
            if let Some(leader) = tab.leader.as_deref().filter(|leader| *leader != "none") {
                attributes.push(XmlAttribute {
                    name: "w:leader".to_string(),
                    value: leader.to_string(),
                });
            }
            attributes.push(XmlAttribute {
                name: "w:pos".to_string(),
                value: ((position * 20.0).round() as i32).to_string(),
            });
            Some(XmlNode::Element(raw.create_element(
                "w:tab",
                attributes,
                Vec::new(),
            )))
        })
        .collect();
    if children.is_empty() {
        return;
    }
    let child = raw.create_element_preserving_child_ids("w:tabs", Vec::new(), children);
    insert_paragraph_property_child(paragraph_properties, child);
}

/// The paragraph's `<w:pPr>`, so an undo can put it back exactly. It is read
/// where the edit writes it (see `sync_paragraph_properties_xml`): a note
/// paragraph's part, or a text box paragraph's `w:p` through its host run.
/// Reading only a body paragraph's own node left a note or text box
/// paragraph's edit in the package after it was undone on screen.
pub(crate) fn snapshot_paragraph_properties_xml(
    word_doc: &WordDocument,
    paragraph_index: usize,
) -> Option<XmlElement> {
    if word_doc.is_note_paragraph_surface(paragraph_index) {
        let (_, raw, paragraph_id) = word_doc.note_paragraph_xml(paragraph_index)?;
        return paragraph_properties_xml_in(&raw, paragraph_id).cloned();
    }
    snapshot_body_or_text_box_properties(word_doc, paragraph_index)
}

pub(crate) fn paragraph_properties_xml_in(
    raw: &DocxXmlDocument,
    paragraph_id: XmlNodeId,
) -> Option<&XmlElement> {
    raw.element(paragraph_id)?
        .children
        .iter()
        .find_map(|child| match child {
            XmlNode::Element(element) if element.name == "w:pPr" => Some(element),
            _ => None,
        })
}

pub(crate) fn snapshot_body_or_text_box_properties(
    word_doc: &WordDocument,
    paragraph_index: usize,
) -> Option<XmlElement> {
    let paragraph_id = match word_doc.paragraph(paragraph_index)?.node_id {
        Some(paragraph_id) => paragraph_id,
        None => *word_doc
            .text_box_paragraph_element_ids(paragraph_index)
            .first()?,
    };
    paragraph_properties_xml_in(word_doc.raw_document.as_ref()?, paragraph_id).cloned()
}

/// Restores a previously captured raw `<w:pPr>` subtree exactly, wherever
/// [`snapshot_paragraph_properties_xml`] read it. `None` restores the absence
/// of paragraph properties.
pub(crate) fn restore_paragraph_properties_xml(
    word_doc: &mut WordDocument,
    paragraph_index: usize,
    snapshot: Option<&XmlElement>,
) {
    if word_doc.is_note_paragraph_surface(paragraph_index) {
        let _ = word_doc.update_note_paragraph_xml(paragraph_index, |raw, id| {
            restore_note_paragraph_properties_in(raw, id, snapshot);
        });
        return;
    }
    let Some(paragraph) = word_doc.paragraph(paragraph_index) else {
        return;
    };
    let targets = match paragraph.node_id {
        Some(paragraph_id) => vec![paragraph_id],
        None => word_doc.text_box_paragraph_element_ids(paragraph_index),
    };
    let Some(raw) = word_doc.raw_document.as_mut() else {
        return;
    };
    for paragraph_id in targets {
        replace_paragraph_properties_in(raw, paragraph_id, snapshot.cloned());
    }
}

pub(crate) fn restore_note_paragraph_properties_in(
    raw: &mut DocxXmlDocument,
    paragraph_id: XmlNodeId,
    snapshot: Option<&XmlElement>,
) {
    // A note snapshot can come from a different parse of the part. Give its
    // nodes new tree IDs so they cannot overlap an unrelated run or revision.
    let replacement = snapshot.map(|properties| {
        raw.create_element(
            properties.name.clone(),
            properties.attributes.clone(),
            properties.children.clone(),
        )
    });
    replace_paragraph_properties_in(raw, paragraph_id, replacement);
}

pub(crate) fn try_restore_note_paragraph_properties_in(
    raw: &mut DocxXmlDocument,
    paragraph_id: XmlNodeId,
    snapshot: Option<&XmlElement>,
) -> bool {
    let Some(paragraph) = raw.element(paragraph_id) else {
        return false;
    };
    if !raw
        .root()
        .attributes
        .iter()
        .any(|attr| attr.name == "xmlns:w")
    {
        return false;
    }
    let safe = |element: &XmlElement| {
        !element.contains_revision_elements() && mark_has_only_word_properties(element)
    };
    if snapshot.is_some_and(|element| !safe(element))
        || paragraph.children.iter().any(|child| {
            matches!(child, XmlNode::Element(element) if element.name == "w:pPr" && !safe(element))
        })
    {
        return false;
    }
    restore_note_paragraph_properties_in(raw, paragraph_id, snapshot);
    true
}

fn replace_paragraph_properties_in(
    raw: &mut DocxXmlDocument,
    paragraph_id: XmlNodeId,
    replacement: Option<XmlElement>,
) {
    let Some(paragraph) = raw.element_mut(paragraph_id) else {
        return;
    };
    paragraph
        .children
        .retain(|child| !matches!(child, XmlNode::Element(element) if element.name == "w:pPr"));
    if let Some(properties) = replacement {
        paragraph.children.insert(0, XmlNode::Element(properties));
    }
    raw.rebuild_index_for_subtree(paragraph_id);
}

fn insert_paragraph_property_child(paragraph_properties: &mut XmlElement, child: XmlElement) {
    let target_rank = paragraph_property_rank(&child.name);
    let index = paragraph_properties
        .children
        .iter()
        .position(|existing| match existing {
            XmlNode::Element(element) => paragraph_property_rank(&element.name) > target_rank,
            _ => false,
        })
        .unwrap_or(paragraph_properties.children.len());
    paragraph_properties
        .children
        .insert(index, XmlNode::Element(child));
}

/// Relative order from the `CT_PPrBase` sequence. Only tags relevant to the
/// insertion boundary need distinct ranks; unknown extension nodes stay in
/// their original relative order.
fn paragraph_property_rank(name: &str) -> u8 {
    match name {
        "w:pStyle" => 0,
        "w:keepNext" | "w:keepLines" | "w:pageBreakBefore" | "w:framePr" | "w:widowControl" => 1,
        "w:numPr" | "w:suppressLineNumbers" => 2,
        "w:pBdr" => 3,
        "w:shd" => 4,
        "w:tabs"
        | "w:suppressAutoHyphens"
        | "w:kinsoku"
        | "w:wordWrap"
        | "w:overflowPunct"
        | "w:topLinePunct"
        | "w:autoSpaceDE"
        | "w:autoSpaceDN"
        | "w:bidi"
        | "w:adjustRightInd"
        | "w:snapToGrid" => 5,
        "w:spacing" => 6,
        "w:ind" => 7,
        "w:contextualSpacing" | "w:mirrorIndents" | "w:suppressOverlap" => 8,
        "w:jc" => 9,
        "w:textDirection" => 10,
        "w:textAlignment" => 11,
        "w:textboxTightWrap" => 12,
        "w:outlineLvl" => 13,
        "w:divId" => 14,
        "w:cnfStyle" => 15,
        // Word 2013's 既定で折りたたみ, after the base properties.
        "w15:collapsed" => 16,
        "w:rPr" => 17,
        "w:sectPr" => 18,
        "w:pPrChange" => 19,
        _ => 20,
    }
}

fn create_border_edge(raw: &mut DocxXmlDocument, name: &str, edge: &BorderEdge) -> XmlElement {
    let mut attributes = Vec::new();
    if let Some(value) = edge.val.as_deref() {
        attributes.push(XmlAttribute {
            name: "w:val".to_string(),
            value: value.to_string(),
        });
    }
    if let Some(value) = edge.size_eighths {
        attributes.push(XmlAttribute {
            name: "w:sz".to_string(),
            value: value.to_string(),
        });
    }
    if let Some(value) = edge.space {
        attributes.push(XmlAttribute {
            name: "w:space".to_string(),
            value: value.to_string(),
        });
    }
    if let Some(value) = edge.color.as_deref() {
        attributes.push(XmlAttribute {
            name: "w:color".to_string(),
            value: value.trim_start_matches('#').to_string(),
        });
    }
    for (name, value) in edge.theme_attributes() {
        attributes.push(XmlAttribute {
            name: name.to_string(),
            value: value.to_string(),
        });
    }
    raw.create_element(name, attributes, Vec::new())
}

fn sync_paragraph_properties_xml<F>(
    word_doc: &mut WordDocument,
    paragraph_index: usize,
    mut update_properties: F,
) where
    F: FnMut(&mut DocxXmlDocument, &mut XmlElement),
{
    if word_doc.is_note_paragraph_surface(paragraph_index) {
        // Note node IDs belong to their own part, not word/document.xml.
        let _ = word_doc.update_note_paragraph_xml(paragraph_index, |raw, paragraph_id| {
            sync_paragraph_properties_element_xml(raw, paragraph_id, &mut update_properties);
        });
        return;
    }
    let Some(paragraph_id) = word_doc
        .paragraph(paragraph_index)
        .map(|paragraph| paragraph.node_id)
    else {
        return;
    };
    // Text box paragraphs are unbound; their `w:p` elements (DrawingML box and
    // VML fallback) are reached through the host run instead.
    let targets = match paragraph_id {
        Some(paragraph_id) => vec![paragraph_id],
        None => {
            word_doc.ensure_text_box_paragraph_xml(paragraph_index);
            word_doc.text_box_paragraph_element_ids(paragraph_index)
        }
    };
    let Some(raw) = word_doc.raw_document.as_mut() else {
        return;
    };

    for paragraph_id in targets {
        sync_paragraph_properties_element_xml(raw, paragraph_id, &mut update_properties);
    }
}

fn sync_paragraph_properties_element_xml<F>(
    raw: &mut DocxXmlDocument,
    paragraph_id: crate::docx_xml::XmlNodeId,
    update_properties: &mut F,
) where
    F: FnMut(&mut DocxXmlDocument, &mut XmlElement),
{
    let old_children = {
        let Some(paragraph_element) = raw.element_mut(paragraph_id) else {
            return;
        };
        std::mem::take(&mut paragraph_element.children)
    };

    let mut existing_props = None;
    let mut body_children = Vec::with_capacity(old_children.len());
    for child in old_children {
        match child {
            XmlNode::Element(element) if element.name == "w:pPr" => {
                if existing_props.is_none() {
                    existing_props = Some(element);
                }
            }
            other => body_children.push(other),
        }
    }

    let mut paragraph_properties =
        existing_props.unwrap_or_else(|| raw.create_element("w:pPr", Vec::new(), Vec::new()));
    update_properties(raw, &mut paragraph_properties);

    if !paragraph_properties.children.is_empty() || !paragraph_properties.attributes.is_empty() {
        body_children.insert(0, XmlNode::Element(paragraph_properties));
    }

    if let Some(paragraph_element) = raw.element_mut(paragraph_id) {
        paragraph_element.children = body_children;
    }

    raw.rebuild_index_for_subtree(paragraph_id);
}

fn normalize_alignment(value: &str) -> Option<String> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return None;
    }

    let lowered = trimmed.to_ascii_lowercase();
    let normalized = match lowered.as_str() {
        "start" => "start",
        "left" => "left",
        "center" => "center",
        "end" => "end",
        "right" => "right",
        // The editor model uses CSS-like `justify`; Word's ST_Jc token is
        // `both` (§17.18.44). Never emit the non-standard `justify` token.
        "both" | "justify" => "both",
        _ => trimmed,
    };

    Some(normalized.to_string())
}

fn upsert_paragraph_property_child_with_value(
    raw: &mut DocxXmlDocument,
    paragraph_properties: &mut XmlElement,
    tag_name: &str,
    value: &str,
) {
    for child in &mut paragraph_properties.children {
        if let XmlNode::Element(child_element) = child {
            if child_element.name == tag_name {
                if let Some(attr) = child_element
                    .attributes
                    .iter_mut()
                    .find(|attr| attr.name == "w:val")
                {
                    attr.value = value.to_string();
                } else {
                    child_element.attributes.push(XmlAttribute {
                        name: "w:val".to_string(),
                        value: value.to_string(),
                    });
                }
                return;
            }
        }
    }

    let child = raw.create_element(
        tag_name,
        vec![XmlAttribute {
            name: "w:val".to_string(),
            value: value.to_string(),
        }],
        Vec::new(),
    );
    paragraph_properties
        .children
        .insert(0, XmlNode::Element(child));
}

fn set_paragraph_indent_xml_inner(
    raw: &mut DocxXmlDocument,
    paragraph_properties: &mut XmlElement,
    indent: Option<&Indent>,
    change: Option<IndentXmlChange>,
) {
    let Some(indent) = indent else {
        remove_paragraph_property_child(paragraph_properties, "w:ind");
        return;
    };

    let mut attrs = Vec::new();
    if let Some(value) = indent.left.filter(|value| value.is_finite()) {
        attrs.push(XmlAttribute {
            name: "w:left".to_string(),
            value: ((value * 20.0).round() as i32).to_string(),
        });
    }
    if let Some(value) = indent.right.filter(|value| value.is_finite()) {
        attrs.push(XmlAttribute {
            name: "w:right".to_string(),
            value: ((value * 20.0).round() as i32).to_string(),
        });
    }
    if let Some(value) = indent.start.filter(|value| value.is_finite()) {
        attrs.push(XmlAttribute {
            name: "w:start".to_string(),
            value: ((value * 20.0).round() as i32).to_string(),
        });
    }
    if let Some(value) = indent.end.filter(|value| value.is_finite()) {
        attrs.push(XmlAttribute {
            name: "w:end".to_string(),
            value: ((value * 20.0).round() as i32).to_string(),
        });
    }
    if let Some(value) = indent.first_line.filter(|value| value.is_finite()) {
        attrs.push(XmlAttribute {
            name: "w:firstLine".to_string(),
            value: ((value * 20.0).round() as i32).to_string(),
        });
    }
    if let Some(value) = indent.hanging.filter(|value| value.is_finite()) {
        attrs.push(XmlAttribute {
            name: "w:hanging".to_string(),
            value: ((value * 20.0).round() as i32).to_string(),
        });
    }
    if let Some(value) = indent.left_chars {
        attrs.push(XmlAttribute {
            name: "w:leftChars".to_string(),
            value: value.to_string(),
        });
    }
    if let Some(value) = indent.right_chars {
        attrs.push(XmlAttribute {
            name: "w:rightChars".to_string(),
            value: value.to_string(),
        });
    }
    if let Some(value) = indent.start_chars {
        attrs.push(XmlAttribute {
            name: "w:startChars".to_string(),
            value: value.to_string(),
        });
    }
    if let Some(value) = indent.end_chars {
        attrs.push(XmlAttribute {
            name: "w:endChars".to_string(),
            value: value.to_string(),
        });
    }
    if let Some(value) = indent.first_line_chars {
        attrs.push(XmlAttribute {
            name: "w:firstLineChars".to_string(),
            value: value.to_string(),
        });
    }
    if let Some(value) = indent.hanging_chars {
        attrs.push(XmlAttribute {
            name: "w:hangingChars".to_string(),
            value: value.to_string(),
        });
    }

    if let Some(change) = change {
        attrs.retain(|attribute| change.includes(&attribute.name));
    }

    if attrs.is_empty() && change.is_none() {
        remove_paragraph_property_child(paragraph_properties, "w:ind");
        return;
    }

    for child in &mut paragraph_properties.children {
        if let XmlNode::Element(child_element) = child {
            if child_element.name == "w:ind" {
                child_element.attributes.retain(|attr| {
                    if let Some(change) = change {
                        return !change.includes(&attr.name);
                    }
                    attr.name != "w:left"
                        && attr.name != "w:right"
                        && attr.name != "w:start"
                        && attr.name != "w:end"
                        && attr.name != "w:firstLine"
                        && attr.name != "w:hanging"
                        && attr.name != "w:leftChars"
                        && attr.name != "w:rightChars"
                        && attr.name != "w:startChars"
                        && attr.name != "w:endChars"
                        && attr.name != "w:firstLineChars"
                        && attr.name != "w:hangingChars"
                });
                child_element.attributes.extend(attrs);
                if child_element.attributes.is_empty() && child_element.children.is_empty() {
                    remove_paragraph_property_child(paragraph_properties, "w:ind");
                }
                return;
            }
        }
    }

    if attrs.is_empty() {
        return;
    }
    let child = raw.create_element("w:ind", attrs, Vec::new());
    paragraph_properties
        .children
        .insert(0, XmlNode::Element(child));
}

/// Sets the parts of `<w:spacing>` this editor manages: the line height and
/// the space above and below the paragraph. Point and line-based before/after
/// values are retained together for faithful Undo roundtrips. Setting a
/// point value also removes Word's competing automatic-spacing attribute.
/// `None` means "remove the attribute I manage" rather than "leave it".
///
/// `before` / `after` are points; `line` is the multiplier under the `auto`
/// rule and points under `exact` / `atLeast`, which is how Word stores it.
pub(crate) fn sync_paragraph_spacing_xml(
    word_doc: &mut WordDocument,
    paragraph_index: usize,
    spacing: Option<&Spacing>,
    update_line: bool,
    update_before: bool,
    update_after: bool,
) {
    sync_paragraph_properties_xml(word_doc, paragraph_index, |raw, paragraph_properties| {
        set_paragraph_spacing_xml(
            raw,
            paragraph_properties,
            spacing,
            update_line,
            update_before,
            update_after,
        );
    });
}

pub(crate) fn set_paragraph_spacing_xml(
    raw: &mut DocxXmlDocument,
    paragraph_properties: &mut XmlElement,
    spacing: Option<&Spacing>,
    update_line: bool,
    update_before: bool,
    update_after: bool,
) {
    let line = spacing.and_then(|value| value.line);
    let line_rule = spacing.and_then(|value| value.line_rule.as_deref());
    let before = spacing.and_then(|s| {
        if s.before_auto {
            s.before_auto_fallback.as_ref().and_then(|v| v.points)
        } else {
            s.before
        }
    });
    let after = spacing.and_then(|s| {
        if s.after_auto {
            s.after_auto_fallback.as_ref().and_then(|v| v.points)
        } else {
            s.after
        }
    });
    let before_lines = spacing.and_then(|s| {
        if s.before_auto {
            s.before_auto_fallback.as_ref().and_then(|v| v.lines)
        } else {
            s.before_lines
        }
    });
    let after_lines = spacing.and_then(|s| {
        if s.after_auto {
            s.after_auto_fallback.as_ref().and_then(|v| v.lines)
        } else {
            s.after_lines
        }
    });
    let mut managed: Vec<XmlAttribute> = Vec::new();
    let points_to_twips = |value: f32| (value * 20.0).round().max(0.0) as i32;
    if let Some(value) = before.filter(|v| update_before && v.is_finite() && *v >= 0.0) {
        managed.push(XmlAttribute {
            name: "w:before".to_string(),
            value: points_to_twips(value).to_string(),
        });
    }
    if let Some(value) = after.filter(|v| update_after && v.is_finite() && *v >= 0.0) {
        managed.push(XmlAttribute {
            name: "w:after".to_string(),
            value: points_to_twips(value).to_string(),
        });
    }
    if update_before {
        if let Some(value) = before_lines.filter(|v| v.is_finite() && *v >= 0.0) {
            managed.push(XmlAttribute {
                name: "w:beforeLines".to_string(),
                value: (value * 100.0).round().to_string(),
            });
        }
    }
    if update_after {
        if let Some(value) = after_lines.filter(|v| v.is_finite() && *v >= 0.0) {
            managed.push(XmlAttribute {
                name: "w:afterLines".to_string(),
                value: (value * 100.0).round().to_string(),
            });
        }
    }
    // A fixed value must explicitly disable auto spacing inherited from a style.
    // Only write sides requested by the caller; untouched attributes retain their
    // original spelling and style inheritance.
    for (update, setting, name) in [
        (
            update_before,
            spacing.and_then(|s| s.before_auto_setting.or(s.before_auto.then_some(true))),
            "w:beforeAutospacing",
        ),
        (
            update_after,
            spacing.and_then(|s| s.after_auto_setting.or(s.after_auto.then_some(true))),
            "w:afterAutospacing",
        ),
    ] {
        if let Some(setting) = setting.filter(|_| update) {
            managed.push(XmlAttribute {
                name: name.to_string(),
                value: if setting { "1" } else { "0" }.to_string(),
            });
        }
    }
    if let Some(value) = line.filter(|v| update_line && v.is_finite() && *v > 0.0) {
        let normalized_rule = match line_rule.unwrap_or("auto") {
            "exactly" => "exact",
            rule => rule,
        };
        let line_twips = if matches!(normalized_rule, "exact" | "atLeast") {
            value * 20.0
        } else {
            value * 240.0
        };
        managed.push(XmlAttribute {
            name: "w:line".to_string(),
            value: (line_twips.round() as i32).to_string(),
        });
        managed.push(XmlAttribute {
            name: "w:lineRule".to_string(),
            value: normalized_rule.to_string(),
        });
    }

    let existing = paragraph_properties
        .children
        .iter()
        .position(|c| matches!(c, XmlNode::Element(e) if e.name == "w:spacing"));
    if let Some(idx) = existing {
        if let XmlNode::Element(el) = &mut paragraph_properties.children[idx] {
            el.attributes.retain(|a| {
                let managed = (update_line && matches!(a.name.as_str(), "w:line" | "w:lineRule"))
                    || (update_before && matches!(a.name.as_str(), "w:before" | "w:beforeLines"))
                    || (update_after && matches!(a.name.as_str(), "w:after" | "w:afterLines"));
                let competing_auto_spacing = (update_before && a.name == "w:beforeAutospacing")
                    || (update_after && a.name == "w:afterAutospacing");
                !managed && !competing_auto_spacing
            });
            el.attributes.extend(managed);
            if el.attributes.is_empty() {
                paragraph_properties.children.remove(idx);
            }
        }
        return;
    }
    if !managed.is_empty() {
        let child = raw.create_element("w:spacing", managed, Vec::new());
        paragraph_properties
            .children
            .insert(0, XmlNode::Element(child));
    }
}

pub(crate) fn sync_paragraph_numbering_xml(
    word_doc: &mut WordDocument,
    paragraph_index: usize,
    num_id: Option<&str>,
    level: Option<u32>,
) {
    let mut direct_indent = None;
    let mut synced = false;
    sync_paragraph_properties_xml(word_doc, paragraph_index, |raw, paragraph_properties| {
        synced = true;
        direct_indent = paragraph_properties
            .children
            .iter()
            .find_map(|child| match child {
                XmlNode::Element(element) if element.name == "w:ind" => {
                    Some(indent_from_xml(element))
                }
                _ => None,
            });
        match num_id {
            Some(id) => {
                upsert_paragraph_numbering_child(raw, paragraph_properties, id, level);
            }
            None => {
                remove_paragraph_property_child(paragraph_properties, "w:numPr");
            }
        }
    });
    if synced {
        // The model carries the style's indent filled in at load; Word lets
        // the numbering level override it unless the paragraph has its own.
        word_doc.apply_numbering_indent_precedence(
            paragraph_index,
            num_id.is_some_and(|id| {
                id != "0"
                    || jade_docx_reader::word_platform::word_layout_platform()
                        == jade_docx_reader::word_platform::WordLayoutPlatform::Mac
            }),
            direct_indent,
        );
    }
}

/// The indent a `w:ind` sets, read as the reader reads it: twips to points,
/// character units as written.
fn indent_from_xml(element: &XmlElement) -> Indent {
    let mut indent = Indent::default();
    for attribute in &element.attributes {
        let points = || {
            attribute
                .value
                .parse::<f32>()
                .ok()
                .map(|twips| twips / 20.0)
        };
        let chars = || attribute.value.parse::<i32>().ok();
        match attribute.name.as_str() {
            "w:left" => indent.left = points(),
            "w:right" => indent.right = points(),
            "w:start" => indent.start = points(),
            "w:end" => indent.end = points(),
            "w:firstLine" => indent.first_line = points(),
            "w:hanging" => indent.hanging = points(),
            "w:leftChars" => indent.left_chars = chars(),
            "w:rightChars" => indent.right_chars = chars(),
            "w:startChars" => indent.start_chars = chars(),
            "w:endChars" => indent.end_chars = chars(),
            "w:firstLineChars" => indent.first_line_chars = chars(),
            "w:hangingChars" => indent.hanging_chars = chars(),
            _ => {}
        }
    }
    indent
}

fn upsert_paragraph_numbering_child(
    raw: &mut DocxXmlDocument,
    paragraph_properties: &mut XmlElement,
    num_id: &str,
    level: Option<u32>,
) {
    // Remove existing w:numPr if present.
    remove_paragraph_property_child(paragraph_properties, "w:numPr");

    // Build children of w:numPr.
    let ilvl_element = raw.create_element(
        "w:ilvl",
        vec![XmlAttribute {
            name: "w:val".to_string(),
            value: level.unwrap_or(0).to_string(),
        }],
        Vec::new(),
    );
    let num_id_element = raw.create_element(
        "w:numId",
        vec![XmlAttribute {
            name: "w:val".to_string(),
            value: num_id.to_string(),
        }],
        Vec::new(),
    );
    let num_pr = raw.create_element(
        "w:numPr",
        Vec::new(),
        vec![
            XmlNode::Element(ilvl_element),
            XmlNode::Element(num_id_element),
        ],
    );
    // CT_PPr is a sequence: w:numPr follows w:pStyle, w:keepNext,
    // w:keepLines, w:pageBreakBefore, w:framePr and w:widowControl.
    let at = paragraph_properties
        .children
        .iter()
        .rposition(|child| {
            matches!(child, XmlNode::Element(element) if matches!(
                element.name.as_str(),
                "w:pStyle" | "w:keepNext" | "w:keepLines" | "w:pageBreakBefore" | "w:framePr" | "w:widowControl"
            ))
        })
        .map_or(0, |index| index + 1);
    paragraph_properties
        .children
        .insert(at, XmlNode::Element(num_pr));
}

fn remove_paragraph_property_child(paragraph_properties: &mut XmlElement, tag_name: &str) {
    if let Some(index) = paragraph_properties.children.iter().position(
        |child| matches!(child, XmlNode::Element(child_element) if child_element.name == tag_name),
    ) {
        paragraph_properties.children.remove(index);
    }
}

/// Rebuild only the paragraph mark's direct character properties. Keep the
/// paragraph's layout properties, section break and revision wrappers intact.
pub(crate) fn sync_paragraph_mark_run_properties_xml(
    word_doc: &mut WordDocument,
    paragraph_index: usize,
) {
    let properties = word_doc
        .paragraph(paragraph_index)
        .and_then(|p| p.properties.as_ref())
        .and_then(|p| p.mark_run_properties.clone());
    sync_paragraph_properties_xml(word_doc, paragraph_index, |raw, paragraph_properties| {
        set_paragraph_mark_properties(raw, paragraph_properties, properties.as_ref());
    });
}

pub(crate) fn sync_paragraph_mark_properties_in(
    raw: &mut DocxXmlDocument,
    paragraph_id: XmlNodeId,
    properties: Option<&RunProperties>,
) {
    sync_paragraph_properties_element_xml(raw, paragraph_id, &mut |raw, paragraph_properties| {
        set_paragraph_mark_properties(raw, paragraph_properties, properties);
    });
}

fn set_paragraph_mark_properties(
    raw: &mut DocxXmlDocument,
    paragraph_properties: &mut XmlElement,
    properties: Option<&RunProperties>,
) {
    let existing = paragraph_mark_revision_properties(paragraph_properties);
    let replacement = WordDocument::sync_run_properties_element(raw, properties, existing);
    replace_paragraph_mark_properties(paragraph_properties, replacement);
}

/// Updates the note mark in the same write as its runs when that leaves the
/// first write's revision-ID and namespace planning unaffected.
pub(crate) fn try_sync_note_paragraph_mark(
    raw: &mut DocxXmlDocument,
    paragraph_id: XmlNodeId,
    properties: Option<&RunProperties>,
) -> bool {
    if !raw
        .root()
        .attributes
        .iter()
        .any(|attr| attr.name == "xmlns:w")
    {
        return false;
    }
    let Some(paragraph) = raw.element(paragraph_id) else {
        return false;
    };
    let mut children = paragraph.children.iter().filter_map(|node| match node {
        XmlNode::Element(element) => Some(element),
        _ => None,
    });
    let previous = children.next().filter(|element| element.name == "w:pPr");
    // The first write can move w:pPr or reorder its children. Let the
    // separate mark edit see that order when the source is out of sequence.
    if children.any(|element| element.name == "w:pPr")
        || previous.is_some_and(|properties| {
            !properties.children_follow_schema_order(Some("w:p"))
                || properties.children.iter().any(|node| {
                    matches!(node, XmlNode::Element(mark)
                        if mark.name == "w:rPr" && !mark_has_only_word_properties(mark))
                })
        })
    {
        return false;
    }
    let existing = previous.and_then(paragraph_mark_revision_properties);
    let mut replacement = WordDocument::sync_run_properties_element(raw, properties, existing);
    if replacement
        .as_ref()
        .is_some_and(|mark| !mark_has_only_word_properties(mark))
    {
        return false;
    }
    sync_paragraph_properties_element_xml(raw, paragraph_id, &mut |_, paragraph_properties| {
        replace_paragraph_mark_properties(paragraph_properties, replacement.take());
    });
    true
}

/// The first note write assigns revision IDs and declares namespaces for the
/// original mark. Keep the two writes when removing or adding mark XML could
/// affect that pass, even if the extra metadata would later be removed.
fn mark_has_only_word_properties(element: &XmlElement) -> bool {
    element.name.starts_with("w:")
        && element.attributes.iter().all(|attribute| {
            attribute.name != "w:id"
                && attribute.name != "xmlns"
                && (attribute.name.starts_with("w:") || !attribute.name.contains(':'))
        })
        && element.children.iter().all(|node| match node {
            XmlNode::Element(child) => mark_has_only_word_properties(child),
            _ => true,
        })
}

fn paragraph_mark_revision_properties(paragraph_properties: &XmlElement) -> Option<XmlElement> {
    // Mark insertions/deletions are separate from RunProperties. Keep them
    // and extension attributes when rebuilding the direct formatting.
    paragraph_properties.children.iter().find_map(|node| match node {
        XmlNode::Element(child) if child.name == "w:rPr" => {
            let mut element = child.clone();
            element.children.retain(|node| {
                matches!(node, XmlNode::Element(child) if matches!(child.name.as_str(), "w:ins" | "w:del" | "w:moveFrom" | "w:moveTo"))
            });
            Some(element)
        }
        _ => None,
    })
}

fn replace_paragraph_mark_properties(
    paragraph_properties: &mut XmlElement,
    replacement: Option<XmlElement>,
) {
    remove_paragraph_property_child(paragraph_properties, "w:rPr");
    if let Some(element) = replacement {
        let index = paragraph_properties.children.iter().position(|node| {
            matches!(node, XmlNode::Element(child) if matches!(child.name.as_str(), "w:sectPr" | "w:pPrChange"))
        }).unwrap_or(paragraph_properties.children.len());
        paragraph_properties
            .children
            .insert(index, XmlNode::Element(element));
    }
}
