//! Drawing objects edited as Word stores them.
//!
//! The 図の形式 and 図形の書式 tools change what a picture or shape *is* in
//! DrawingML — its outline, effects, corrections, geometry, name, the anchor's
//! options. Rather than mirroring each of those in the model and writing the
//! model back, an edit changes the object's `w:drawing` itself and the object
//! is read again from it, the way the document was loaded: what is drawn is
//! always what the package says, and what no tool touches stays as Word
//! wrote it.

use super::*;
#[path = "objects/clipboard_numbering.rs"]
mod clipboard_numbering;
#[path = "objects/clipboard_styles.rs"]
mod clipboard_styles;
#[path = "objects/clipboard_theme.rs"]
mod clipboard_theme;

/// A detached drawing and its transitive OPC dependencies. It remains usable
/// after the source object is cut, or when pasted into another document.
#[derive(Clone)]
pub struct ObjectClip {
    drawing: XmlElement,
    floating_layer: Option<bool>,
    styles: Vec<XmlElement>,
    numbering: Vec<XmlElement>,
    numbering_relationships: Vec<Relationship>,
    relationships: Vec<Relationship>,
    parts: BTreeMap<String, ObjectClipPart>,
}

#[derive(Clone)]
struct ObjectClipPart {
    bytes: Vec<u8>,
    content_type: String,
    relationships: Vec<Relationship>,
}

fn clip_relationships(xml: &str) -> Result<Vec<Relationship>, String> {
    let raw = DocxXmlDocument::parse(xml).map_err(|error| error.to_string())?;
    raw.root()
        .children
        .iter()
        .filter_map(|node| {
            let XmlNode::Element(element) = node else {
                return None;
            };
            (element.name == "Relationship").then_some(element)
        })
        .map(|element| {
            let attr = |name: &str| {
                element
                    .attributes
                    .iter()
                    .find(|a| a.name == name)
                    .map(|a| a.value.clone())
            };
            Ok(Relationship {
                id: attr("Id").ok_or("clipboard relationship has no id")?,
                r#type: attr("Type").ok_or("clipboard relationship has no type")?,
                target: attr("Target").ok_or("clipboard relationship has no target")?,
                target_mode: attr("TargetMode"),
            })
        })
        .collect()
}

fn clip_references(element: &XmlElement, ids: &mut HashSet<String>) {
    for attr in &element.attributes {
        if attr.name.starts_with("r:") || attr.name == "o:relid" {
            ids.insert(attr.value.clone());
        }
    }
    for node in &element.children {
        if let XmlNode::Element(child) = node {
            clip_references(child, ids);
        }
    }
}

/// Keeps the fallback at the same height as the selected DrawingML anchor.
fn stack_drawing_fallback(drawing: &mut XmlElement, height: u32, z_index: i64) {
    fn walk(element: &mut XmlElement, height: u32, z_index: i64) {
        for node in &mut element.children {
            let XmlNode::Element(child) = node else {
                continue;
            };
            if element.name == "w:pict" && is_vml_shape(child) {
                set_vml_z_index(child, z_index);
                continue;
            }
            if element.name == "w:drawing" && child.name == "wp:anchor" {
                crate::drawing_xml::set_attr(child, "relativeHeight", Some(height.to_string()));
                continue;
            }
            if child.name != "w:txbxContent" {
                walk(child, height, z_index);
            }
        }
    }
    if let Some(fallback) = crate::drawing_xml::child_mut(drawing, "mc:Fallback") {
        walk(fallback, height, z_index);
    }
}

fn is_vml_shape(element: &XmlElement) -> bool {
    matches!(
        element.name.as_str(),
        "v:shape"
            | "v:group"
            | "v:rect"
            | "v:roundrect"
            | "v:oval"
            | "v:line"
            | "v:polyline"
            | "v:curve"
            | "v:arc"
            | "v:image"
    )
}

/// The shape of a `w:pict` or `w:object` that frames its `v:imagedata`. A
/// picture inside a `v:group` is sized in the group's own units and has none.
pub(super) fn vml_picture_shape(element: &mut XmlElement) -> Option<&mut XmlElement> {
    element.children.iter_mut().find_map(|node| match node {
        XmlNode::Element(child) => (is_vml_shape(child)
            && child.name != "v:group"
            && crate::drawing_xml::child_mut(child, "v:imagedata").is_some())
        .then_some(child),
        _ => None,
    })
}

/// Brings a VML picture's size and offset in line with the model.
pub(super) fn patch_vml_picture_frame(shape: &mut XmlElement, image: &RunImage) {
    let points = |px: f64| format!("{}pt", (px * 0.75 * 100.0).round() / 100.0);
    for (name, size) in [("width", image.width_px), ("height", image.height_px)] {
        if let Some(size) = size {
            set_vml_style(shape, name, &points(size));
        }
    }
    if image.layout.kind != RunImageKind::Floating {
        return;
    }
    for (name, position) in [
        ("margin-left", &image.layout.position_h),
        ("margin-top", &image.layout.position_v),
    ] {
        if let Some(offset) = position.as_ref().and_then(|position| position.offset_px) {
            set_vml_style(shape, name, &points(offset));
        }
    }
}

/// Sets a VML shape's `z-index` in its `style`, adding one if it has none.
fn set_vml_z_index(shape: &mut XmlElement, z_index: i64) {
    set_vml_style(shape, "z-index", &z_index.to_string());
}

fn set_vml_style(shape: &mut XmlElement, name: &str, value: &str) {
    let style = crate::drawing_xml::get_attr(shape, "style").unwrap_or_default();
    let mut found = false;
    let mut parts: Vec<String> = style
        .split(';')
        .filter(|part| !part.trim().is_empty())
        .map(|part| {
            if part
                .trim_start()
                .strip_prefix(name)
                .is_some_and(|rest| rest.starts_with(':'))
            {
                found = true;
                format!("{name}:{value}")
            } else {
                part.to_string()
            }
        })
        .collect();
    if !found {
        parts.push(format!("{name}:{value}"));
    }
    crate::drawing_xml::set_attr(shape, "style", Some(parts.join(";")));
}

fn set_floating_height(
    object: &mut XmlElement,
    behind_text: bool,
    height: u32,
) -> Result<(), String> {
    let z_index = vml_stack_index(height, behind_text);
    let drawing = match object.name.as_str() {
        "w:drawing" => Some(&mut *object),
        "mc:AlternateContent" => {
            let (choice, drawing) = WordDocument::alternate_content_choice_drawing(object)
                .ok_or("drawing is missing")?;
            match object.children.get_mut(choice) {
                Some(XmlNode::Element(choice)) => match choice.children.get_mut(drawing) {
                    Some(XmlNode::Element(drawing)) => Some(drawing),
                    _ => None,
                },
                _ => None,
            }
        }
        _ => None,
    };
    if let Some(drawing) = drawing {
        let frame = crate::drawing_xml::child_mut(drawing, "wp:anchor")
            .ok_or("the drawing has no floating frame")?;
        crate::drawing_xml::set_attr(frame, "relativeHeight", Some(height.to_string()));
        stack_drawing_fallback(object, height, z_index);
    } else {
        let shape = object
            .children
            .iter_mut()
            .find_map(|node| match node {
                XmlNode::Element(element) if is_vml_shape(element) => Some(element),
                _ => None,
            })
            .ok_or("the object has no drawing")?;
        set_vml_z_index(shape, z_index);
    }
    Ok(())
}

#[allow(dead_code, reason = "Only used by the canvas Arrange command")]
fn set_run_floating_height(
    raw: &mut DocxXmlDocument,
    run_id: XmlNodeId,
    behind_text: bool,
    height: u32,
) -> Result<(), String> {
    let run = raw
        .element_mut(run_id)
        .ok_or("the object's run is missing")?;
    let container = match drawing_slot(run) {
        Some(
            DrawingSlot::Direct(index)
            | DrawingSlot::Choice {
                alternate: index, ..
            },
        ) => run.children.get_mut(index),
        None => run
            .children
            .iter_mut()
            .find(|child| matches!(child, XmlNode::Element(element) if element.name == "w:pict")),
    };
    let Some(XmlNode::Element(object)) = container else {
        return Err("the object has no drawing".into());
    };
    set_floating_height(object, behind_text, height)
}

/// The `relativeHeight` Word gives the first floating object, which the
/// writer also falls back to for one without a height.
pub(crate) const BASE_RELATIVE_HEIGHT: u32 = 251_659_264;
/// How far apart Word spaces the heights of objects stacked one on another.
pub(crate) const RELATIVE_HEIGHT_STEP: u32 = 1_024;
const VML_BEHIND_OFFSET: u32 = 503_316_480;

fn vml_stack_index(height: u32, behind_text: bool) -> i64 {
    i64::from(height)
        - if behind_text {
            i64::from(VML_BEHIND_OFFSET)
        } else {
            0
        }
}

fn has_shared_drawing_source(run: &XmlElement) -> bool {
    use crate::drawing_xml::elements;
    let mut sources = elements(run).filter(|element| {
        matches!(
            element.name.as_str(),
            "w:drawing" | "w:pict" | "mc:AlternateContent"
        )
    });
    let Some(first) = sources.next() else {
        return false;
    };
    if sources.next().is_some() {
        return true;
    }
    match first.name.as_str() {
        "w:pict" => elements(first)
            .filter(|shape| is_vml_shape(shape))
            .nth(1)
            .is_some(),
        "mc:AlternateContent" => WordDocument::alternate_content_choice_drawing(first)
            .and_then(|(choice, _)| match &first.children[choice] {
                XmlNode::Element(choice) => Some(choice),
                _ => None,
            })
            .is_some_and(|choice| {
                elements(choice)
                    .filter(|child| child.name == "w:drawing")
                    .nth(1)
                    .is_some()
            }),
        _ => false,
    }
}

#[derive(Clone, Copy)]
struct XmlFloatingHeight {
    object: XmlNodeId,
    height: u32,
    vml: bool,
}

fn drawingml_anchor_height(
    drawing: &XmlElement,
    object: &XmlElement,
    behind_text: bool,
) -> Option<XmlFloatingHeight> {
    use crate::drawing_xml::{child, get_attr};
    let anchor = child(drawing, "wp:anchor")?;
    let behind = matches!(get_attr(anchor, "behindDoc"), Some("1" | "true" | "on"));
    (behind == behind_text).then(|| XmlFloatingHeight {
        object: object.id,
        height: get_attr(anchor, "relativeHeight")
            .and_then(|value| value.parse().ok())
            .unwrap_or(BASE_RELATIVE_HEIGHT),
        vml: false,
    })
}

fn vml_shape_height(shape: &XmlElement, behind_text: bool) -> Option<XmlFloatingHeight> {
    let style = crate::drawing_xml::get_attr(shape, "style")?;
    let mut floating = false;
    let mut z_index = None;
    for declaration in style
        .split(';')
        .filter_map(|item| item.trim().split_once(':'))
    {
        let (name, value) = declaration;
        match name {
            "position" => floating = value.trim().eq_ignore_ascii_case("absolute"),
            "z-index" => z_index = value.trim().parse::<i64>().ok(),
            _ => {}
        }
    }
    let behind = z_index.is_some_and(|value| value < 0);
    (floating && behind == behind_text).then(|| XmlFloatingHeight {
        object: shape.id,
        height: z_index
            .and_then(|value| {
                let offset = if behind {
                    i64::from(VML_BEHIND_OFFSET)
                } else {
                    0
                };
                u32::try_from(value + offset).ok()
            })
            .unwrap_or(BASE_RELATIVE_HEIGHT),
        vml: true,
    })
}

/// Read the authored stack, including drawings that share a run but have
/// no model slot of their own. A compatibility fallback is the same object
/// as its selected DrawingML copy, so it does not get a separate rank.
fn xml_floating_stack(raw: &DocxXmlDocument, behind_text: bool) -> Vec<XmlFloatingHeight> {
    use crate::drawing_xml::child;

    fn visit(element: &XmlElement, behind_text: bool, stack: &mut Vec<XmlFloatingHeight>) {
        let descend = |element: &XmlElement, stack: &mut Vec<XmlFloatingHeight>| {
            for node in &element.children {
                if let XmlNode::Element(child) = node {
                    visit(child, behind_text, stack);
                }
            }
        };
        match element.name.as_str() {
            "w:drawing" => {
                stack.extend(drawingml_anchor_height(element, element, behind_text));
                descend(element, stack);
            }
            "mc:AlternateContent" => {
                if let Some((choice_index, drawing_index)) =
                    WordDocument::alternate_content_choice_drawing(element)
                {
                    if let XmlNode::Element(choice) = &element.children[choice_index] {
                        for (index, node) in choice.children.iter().enumerate() {
                            let XmlNode::Element(drawing) = node else {
                                continue;
                            };
                            if index == drawing_index {
                                stack.extend(drawingml_anchor_height(
                                    drawing,
                                    element,
                                    behind_text,
                                ));
                                descend(drawing, stack);
                            } else {
                                visit(drawing, behind_text, stack);
                            }
                        }
                    }
                } else if let Some(fallback) = child(element, "mc:Fallback") {
                    descend(fallback, stack);
                }
            }
            "w:pict" => {
                for node in &element.children {
                    if let XmlNode::Element(shape) = node {
                        if is_vml_shape(shape) {
                            stack.extend(vml_shape_height(shape, behind_text));
                        }
                    }
                }
                descend(element, stack);
            }
            "w:object" => {}
            _ => descend(element, stack),
        }
    }

    let mut stack = Vec::new();
    visit(raw.root(), behind_text, &mut stack);
    stack
}

fn compact_xml_floating_stack(
    raw: &mut DocxXmlDocument,
    stack: Vec<XmlFloatingHeight>,
    ranks: &HashMap<u32, u32>,
    behind_text: bool,
) -> Result<(), String> {
    for entry in stack {
        let height = ranks[&entry.height];
        if height == entry.height {
            continue;
        }
        let object = raw
            .element_mut(entry.object)
            .ok_or("the drawing disappeared")?;
        if entry.vml {
            set_vml_z_index(object, vml_stack_index(height, behind_text));
        } else {
            set_floating_height(object, behind_text, height)?;
        }
    }
    Ok(())
}

/// The normal Word spacing, or the largest step that still fits in the
/// range shared by DrawingML and the text-relative VML layers.
pub(crate) fn floating_stack_step(last_index: u32) -> Result<u32, String> {
    let step = RELATIVE_HEIGHT_STEP
        .min((VML_BEHIND_OFFSET - 1 - BASE_RELATIVE_HEIGHT) / last_index.max(1));
    if step == 0 {
        return Err("too many floating objects".into());
    }
    Ok(step)
}

pub(crate) struct FloatingHeights {
    first: u32,
    step: u32,
    count: u32,
}

impl FloatingHeights {
    pub(crate) fn into_iter(self) -> impl Iterator<Item = u32> {
        (0..self.count).map(move |index| self.first + index * self.step)
    }
}

/// What deleting a drawing object with changes tracked comes to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TrackedObjectDeletion {
    /// Its run is to be marked deleted ([`WordDocument::mark_object_deleted`]),
    /// and it stays until that is accepted.
    Mark,
    /// It is already marked deleted; nothing changes.
    AlreadyDeleted,
    /// It is the author's own tracked insertion, which goes outright.
    OwnInsertion,
}

impl WordDocument {
    fn floating_layouts(&self) -> impl Iterator<Item = &RunImageLayout> {
        (0..self.paragraph_count())
            .filter_map(|index| self.paragraph(index))
            .flat_map(|paragraph| &paragraph.runs)
            .flat_map(|run| {
                run.image
                    .iter()
                    .map(|image| &image.layout)
                    .chain(run.text_box.iter().map(|text_box| &text_box.layout))
            })
            .filter(|layout| layout.kind != RunImageKind::Inline)
    }

    fn floating_front(&self, behind_text: bool) -> (Option<u32>, bool) {
        let mut front = None;
        let mut shared_source = false;
        for index in 0..self.paragraph_count() {
            let Some(paragraph) = self.paragraph(index) else {
                continue;
            };
            for run in &paragraph.runs {
                if run.image.is_none() && run.text_box.is_none() {
                    continue;
                }
                let layouts = run
                    .image
                    .iter()
                    .map(|image| &image.layout)
                    .chain(run.text_box.iter().map(|text_box| &text_box.layout));
                for layout in layouts {
                    if layout.kind != RunImageKind::Inline && layout.behind_doc == behind_text {
                        front =
                            front.max(Some(layout.relative_height.unwrap_or(BASE_RELATIVE_HEIGHT)));
                    }
                }
                if !shared_source {
                    // A note may have additional drawings in its own XML part.
                    shared_source = self.is_note_paragraph_surface(index)
                        || run.object_offsets().len() > 1
                        || run
                            .node_id
                            .and_then(|id| self.raw_document.as_ref()?.element(id))
                            .is_some_and(has_shared_drawing_source);
                }
            }
        }
        (front, shared_source)
    }

    /// Reserves the whole batch. At the ceiling, compact only the selected
    /// layer, including unmodeled drawings from runs that hold several.
    /// Equal heights stay equal. The snapshot lets the caller undo compaction
    /// along with its own edit.
    pub(crate) fn reserve_floating_heights(
        &mut self,
        behind_text: bool,
        count: usize,
        undo: &mut Option<WordDocumentSnapshot>,
    ) -> Result<FloatingHeights, String> {
        let count = u32::try_from(count).map_err(|_| "too many floating objects")?;
        let mut heights = FloatingHeights {
            first: BASE_RELATIVE_HEIGHT,
            step: RELATIVE_HEIGHT_STEP,
            count,
        };
        if count == 0 {
            return Ok(heights);
        }
        self.ensure_roundtrip_xml()
            .map_err(|error| error.to_string())?;
        let modeled = || {
            self.floating_layouts()
                .filter(|layout| layout.behind_doc == behind_text)
                .map(|layout| layout.relative_height.unwrap_or(BASE_RELATIVE_HEIGHT))
        };
        let begin = |front: Option<u32>| {
            front.map_or(u64::from(BASE_RELATIVE_HEIGHT), |height| {
                u64::from(height) + u64::from(RELATIVE_HEIGHT_STEP)
            })
        };
        let fits = |first: u64| {
            first + u64::from(count - 1) * u64::from(RELATIVE_HEIGHT_STEP)
                < u64::from(VML_BEHIND_OFFSET)
        };
        let (front, shared_source) = self.floating_front(behind_text);
        let first = begin(front);
        if fits(first) && !shared_source {
            heights.first = first as u32;
            return Ok(heights);
        }

        let body = self
            .raw_document
            .as_ref()
            .map(|raw| xml_floating_stack(raw, behind_text))
            .unwrap_or_default();
        let notes: Vec<_> = [NoteKind::Footnote, NoteKind::Endnote]
            .into_iter()
            .filter_map(|kind| self.parse_notes_part(kind))
            .map(|(part, raw)| {
                let stack = xml_floating_stack(&raw, behind_text);
                (part, raw, stack)
            })
            .filter(|(_, _, stack)| !stack.is_empty())
            .collect();
        let mut stack: Vec<_> = modeled()
            .chain(body.iter().map(|entry| entry.height))
            .chain(
                notes
                    .iter()
                    .flat_map(|(_, _, stack)| stack.iter().map(|entry| entry.height)),
            )
            .collect();
        let first = begin(stack.iter().copied().max());
        if fits(first) {
            heights.first = first as u32;
            return Ok(heights);
        }
        stack.sort_unstable();
        stack.dedup();
        let group_count = u32::try_from(stack.len()).map_err(|_| "too many floating objects")?;
        let last_index = group_count
            .checked_add(count - 1)
            .ok_or("too many floating objects")?;
        heights.step = floating_stack_step(last_index)?;
        let ranks: HashMap<_, _> = stack
            .into_iter()
            .enumerate()
            .map(|(index, old)| (old, BASE_RELATIVE_HEIGHT + index as u32 * heights.step))
            .collect();
        let snapshot = self
            .snapshot_including_package()
            .ok_or("document is missing")?;
        let update_xml = (|| {
            if let Some(raw) = self.raw_document.as_mut() {
                compact_xml_floating_stack(raw, body, &ranks, behind_text)?;
            }
            for (part, mut raw, stack) in notes {
                if !stack
                    .iter()
                    .any(|entry| ranks[&entry.height] != entry.height)
                {
                    continue;
                }
                compact_xml_floating_stack(&mut raw, stack, &ranks, behind_text)?;
                self.upsert_xml_part_content(
                    &part,
                    raw.to_string().map_err(|error| error.to_string())?,
                );
            }
            Ok::<(), String>(())
        })();
        if let Err(error) = update_xml {
            self.restore_snapshot(snapshot);
            return Err(error);
        }
        for index in 0..self.paragraph_count() {
            if let Some(paragraph) = self.paragraph_mut(index) {
                for run in &mut paragraph.runs {
                    let layouts = run
                        .image
                        .iter_mut()
                        .map(|image| &mut image.layout)
                        .chain(run.text_box.iter_mut().map(|text_box| &mut text_box.layout));
                    for layout in layouts.filter(|layout| {
                        layout.kind != RunImageKind::Inline && layout.behind_doc == behind_text
                    }) {
                        let old = layout.relative_height.unwrap_or(BASE_RELATIVE_HEIGHT);
                        let height = ranks[&old];
                        if height != old {
                            layout.relative_height = Some(height);
                        }
                    }
                }
            }
        }
        heights.first += group_count * heights.step;
        *undo = Some(snapshot);
        Ok(heights)
    }

    pub(crate) fn reserve_floating_height_if_inline(
        &mut self,
        target: FloatingObjectTarget,
        behind_text: bool,
        undo: &mut Option<WordDocumentSnapshot>,
    ) -> Result<Option<u32>, String> {
        let layout = self
            .paragraph(target.paragraph_index)
            .and_then(|paragraph| paragraph.runs.get(target.run_index))
            .and_then(|run| match target.kind {
                FloatingObjectKind::Image => run.image.as_ref().map(|image| &image.layout),
                FloatingObjectKind::TextBox => run.text_box.as_ref().map(|shape| &shape.layout),
            });
        if !layout.is_some_and(|layout| layout.kind == RunImageKind::Inline) {
            return Ok(None);
        }
        Ok(self
            .reserve_floating_heights(behind_text, 1, undo)?
            .into_iter()
            .next())
    }

    /// Stacks the floating object at `target` at `relative_height`: its
    /// anchor's `relativeHeight` and its VML copy's `z-index`, or, for a
    /// shape that only VML describes, its `z-index` (less 503316480 for one
    /// behind the text, as Word writes it). Arrange restacks every floating
    /// object, an older document's VML-only shapes too.
    #[allow(dead_code, reason = "Only used by the canvas Arrange command")]
    pub(crate) fn restack_object(
        &mut self,
        target: FloatingObjectTarget,
        relative_height: u32,
    ) -> Result<(), String> {
        self.ensure_roundtrip_xml()
            .map_err(|error| format!("the document cannot be edited: {error}"))?;
        let behind = self
            .paragraph(target.paragraph_index)
            .and_then(|paragraph| paragraph.runs.get(target.run_index))
            .and_then(|run| match target.kind {
                FloatingObjectKind::Image => run.image.as_ref().map(|image| &image.layout),
                FloatingObjectKind::TextBox => {
                    run.text_box.as_ref().map(|text_box| &text_box.layout)
                }
            })
            .ok_or("the object is not in the document")?
            .behind_doc;
        if self.is_note_paragraph_surface(target.paragraph_index) {
            let (part, mut raw, paragraph_id) = self
                .note_paragraph_xml(target.paragraph_index)
                .ok_or("the object's note XML is missing")?;
            let paragraph = self
                .paragraph(target.paragraph_index)
                .ok_or("the note disappeared")?;
            let bound = formatting_revisions::bind_note_paragraph(paragraph, &raw, paragraph_id);
            let run_id = bound
                .runs
                .get(target.run_index)
                .and_then(|run| run.node_id)
                .ok_or("the object's run has no note XML")?;
            set_run_floating_height(&mut raw, run_id, behind, relative_height)?;
            self.upsert_xml_part_content(
                &part,
                raw.to_string().map_err(|error| error.to_string())?,
            );
        } else if self.raw_document.is_some() {
            let run_id = self.object_run_element_id(target)?;
            let raw = self
                .raw_document
                .as_mut()
                .ok_or("document XML disappeared")?;
            set_run_floating_height(raw, run_id, behind, relative_height)?;
        }
        let run = self
            .paragraph_mut(target.paragraph_index)
            .and_then(|paragraph| paragraph.runs.get_mut(target.run_index))
            .ok_or("the object is not in the document")?;
        let layout = match target.kind {
            FloatingObjectKind::Image => run.image.as_mut().map(|image| &mut image.layout),
            FloatingObjectKind::TextBox => {
                run.text_box.as_mut().map(|text_box| &mut text_box.layout)
            }
        }
        .ok_or("the object is not in the document")?;
        layout.relative_height = Some(relative_height);
        Ok(())
    }

    /// What deleting `target` comes to while change tracking records, as
    /// Word deletes a picture, shape or text box; `None` when nothing
    /// records. Changes nothing.
    pub(crate) fn tracked_object_deletion(
        &self,
        target: FloatingObjectTarget,
    ) -> Result<Option<TrackedObjectDeletion>, String> {
        let Some(session) = self.recording_revision_session() else {
            return Ok(None);
        };
        let run = self
            .paragraph(target.paragraph_index)
            .and_then(|paragraph| paragraph.runs.get(target.run_index))
            .ok_or("the object's run is missing")?;
        if run.revision.as_ref().is_some_and(RevisionMark::is_deletion) {
            return Ok(Some(TrackedObjectDeletion::AlreadyDeleted));
        }
        if run.revision.as_ref().is_some_and(|mark| {
            mark.kind == RevisionKind::Inserted && mark.author == session.author
        }) {
            return Ok(Some(TrackedObjectDeletion::OwnInsertion));
        }
        // Marking the run would mark its text deleted too.
        if !run.text.is_empty() {
            return Err("the object shares its run with text".into());
        }
        Ok(Some(TrackedObjectDeletion::Mark))
    }

    /// Marks the run holding `target`'s drawing deleted, for a
    /// [`TrackedObjectDeletion::Mark`]: the run, with its drawing and any
    /// VML copy, goes into a `w:del` with an id, author and date of its own,
    /// and the object and the parts it refers to stay until the deletion is
    /// accepted. It joins a deletion of this session right beside it.
    pub(crate) fn mark_object_deleted(
        &mut self,
        target: FloatingObjectTarget,
    ) -> Result<(), String> {
        let session = self
            .recording_revision_session()
            .ok_or("changes are not tracked")?;
        self.begin_run_edit(target.paragraph_index);
        let runs = &self
            .paragraph(target.paragraph_index)
            .ok_or("the object's paragraph is missing")?
            .runs;
        let matches_session = |mark: &RevisionMark| {
            mark.kind == RevisionKind::Deleted
                && mark.id.is_some()
                && mark.author == session.author
                && mark.date == session.date
                && mark.date_utc == session.date_utc
        };
        let neighbor = target
            .run_index
            .checked_sub(1)
            .and_then(|before| runs.get(before))
            .into_iter()
            .chain(runs.get(target.run_index + 1))
            .filter_map(|run| run.revision.as_ref())
            .find(|mark| matches_session(mark))
            .cloned();
        let mut mark = match neighbor {
            Some(mark) => mark,
            None => RevisionMark {
                kind: RevisionKind::Deleted,
                id: Some(self.allocate_revision_id().to_string()),
                author: session.author.clone(),
                date: session.date.clone(),
                date_utc: session.date_utc.clone(),
                insertion: None,
            },
        };
        mark.insertion = None;
        if let Some(run) = self
            .paragraph_mut(target.paragraph_index)
            .and_then(|paragraph| paragraph.runs.get_mut(target.run_index))
        {
            run.revision = Some(deleted_over(run.revision.take(), &mark));
            run.revision_node_id = None;
        }
        self.sync_paragraph_text_preserving_drawings(target.paragraph_index);
        Ok(())
    }

    /// Copies only the selected drawing, including legacy VML and alternate
    /// fallbacks, rather than the ordinary text sharing its anchor run.
    pub fn copy_object(&self, target: FloatingObjectTarget) -> Result<ObjectClip, String> {
        if !self.is_body_paragraph_surface(target.paragraph_index) {
            return Err("drawings can only be copied from body paragraphs".into());
        }
        let floating_layer = self
            .paragraph(target.paragraph_index)
            .and_then(|paragraph| paragraph.runs.get(target.run_index))
            .and_then(|run| match target.kind {
                FloatingObjectKind::Image => run.image.as_ref().map(|image| &image.layout),
                FloatingObjectKind::TextBox => run.text_box.as_ref().map(|shape| &shape.layout),
            })
            .filter(|layout| layout.kind != RunImageKind::Inline)
            .map(|layout| layout.behind_doc);
        let mut source = self.clone();
        source
            .ensure_roundtrip_xml()
            .map_err(|error| error.to_string())?;
        let id = source.object_run_element_id(target)?;
        let raw = source
            .raw_document
            .as_ref()
            .ok_or("document XML is missing")?;
        let run = raw.element(id).ok_or("object run is missing")?;
        let containers: Vec<_> = run
            .children
            .iter()
            .filter_map(|node| {
                let XmlNode::Element(element) = node else {
                    return None;
                };
                matches!(
                    element.name.as_str(),
                    "w:drawing" | "w:pict" | "w:object" | "mc:AlternateContent"
                )
                .then_some(element)
            })
            .collect();
        if containers.len() != 1 {
            return Err("copy requires a single drawing in the selected run".into());
        }
        let mut drawing = containers[0].clone();
        super::old_places::drop_places(&mut drawing, &|_, _| true);
        for attr in &raw.root().attributes {
            if attr.name.starts_with("xmlns")
                && !drawing.attributes.iter().any(|a| a.name == attr.name)
            {
                drawing.attributes.push(attr.clone());
            }
        }
        source.prepare_object_default_styles(&mut drawing)?;
        let (mut styles, mut numbering, numbering_relationships) =
            source.copy_object_formatting(&drawing)?;
        let theme = source
            .loaded_theme_part()
            .unwrap_or_else(ThemePart::office_default);
        let settings = source.loaded_document_settings();
        clipboard_theme::freeze_theme(&mut drawing, &theme, &settings.color_scheme_mapping);
        for definition in styles.iter_mut().chain(numbering.iter_mut()) {
            clipboard_theme::freeze_theme(definition, &theme, &settings.color_scheme_mapping);
        }
        let mut ids = HashSet::new();
        clip_references(&drawing, &mut ids);
        let document_part = source
            .document_part
            .as_ref()
            .ok_or("document part is missing")?;
        let relationships: Vec<_> = document_part
            .relationships
            .iter()
            .filter(|r| ids.contains(&r.id))
            .cloned()
            .map(|mut relationship| {
                if relationship.target_mode.as_deref() != Some("External") {
                    relationship.target = format!(
                        "/{}",
                        Self::resolve_target_path(&document_part.path, &relationship.target)
                    );
                }
                relationship
            })
            .collect();
        if ids.len() != relationships.len() {
            return Err("drawing references a missing relationship".into());
        }
        let content_types = source
            .read_xml_part_content("[Content_Types].xml")
            .ok_or("content types are missing")?;
        let content_types =
            DocxXmlDocument::parse(&content_types).map_err(|error| error.to_string())?;
        let mut parts = BTreeMap::new();
        let mut pending: Vec<_> = relationships
            .iter()
            .chain(numbering_relationships.iter())
            .filter(|r| r.target_mode.as_deref() != Some("External"))
            .map(|r| Self::resolve_target_path(&document_part.path, &r.target))
            .collect();
        while let Some(path) = pending.pop() {
            if parts.contains_key(&path) {
                continue;
            }
            let bytes = source
                .binary_parts
                .get(&path)
                .cloned()
                .or_else(|| {
                    source
                        .parts
                        .get(&path)
                        .map(|p| p.content.as_bytes().to_vec())
                })
                .or_else(|| source.package.as_ref()?.get(&path).cloned())
                .ok_or_else(|| format!("clipboard part is missing: {path}"))?;
            let extension = path.rsplit('.').next().unwrap_or("");
            let find_type = |override_type: bool| {
                content_types.root().children.iter().find_map(|node| {
                    let XmlNode::Element(element) = node else {
                        return None;
                    };
                    let attr = |name: &str| {
                        element
                            .attributes
                            .iter()
                            .find(|a| a.name == name)
                            .map(|a| a.value.as_str())
                    };
                    let matches = if override_type {
                        element.name == "Override"
                            && attr("PartName") == Some(format!("/{path}").as_str())
                    } else {
                        element.name == "Default" && attr("Extension") == Some(extension)
                    };
                    matches
                        .then(|| attr("ContentType").map(str::to_owned))
                        .flatten()
                })
            };
            let content_type = find_type(true)
                .or_else(|| find_type(false))
                .ok_or_else(|| format!("clipboard part has no content type: {path}"))?;
            let rels = source
                .read_xml_part_content(&source.get_relationships_path(&path))
                .map(|xml| clip_relationships(&xml))
                .transpose()?
                .unwrap_or_default();
            for rel in &rels {
                if rel.target_mode.as_deref() != Some("External") {
                    pending.push(Self::resolve_target_path(&path, &rel.target));
                }
            }
            parts.insert(
                path,
                ObjectClipPart {
                    bytes,
                    content_type,
                    relationships: rels,
                },
            );
        }
        Ok(ObjectClip {
            drawing,
            floating_layer,
            styles,
            numbering,
            numbering_relationships,
            relationships,
            parts,
        })
    }

    pub(crate) fn insert_object_clip_at(
        &mut self,
        paragraph: usize,
        offset: usize,
        clip: &ObjectClip,
    ) -> Result<usize, String> {
        if !self.is_body_paragraph_surface(paragraph) {
            return Err("drawings can only be pasted in body paragraphs".into());
        }
        let text: String = self
            .paragraph(paragraph)
            .ok_or("target paragraph is missing")?
            .runs
            .iter()
            .map(|r| r.text.as_str())
            .collect();
        if !text.is_char_boundary(offset) {
            return Err(
                "drawing paste position is outside the paragraph or inside a character".into(),
            );
        }
        self.ensure_roundtrip_xml()
            .map_err(|error| error.to_string())?;
        let mut drawing = clip.drawing.clone();
        if let Some(behind_text) = clip.floating_layer {
            let height = self
                .reserve_floating_heights(behind_text, 1, &mut None)?
                .into_iter()
                .next()
                .expect("one height was reserved");
            set_floating_height(&mut drawing, behind_text, height)?;
        }
        let mut paths = HashMap::new();
        let mut next = 1u32;
        for old in clip.parts.keys() {
            let extension = old.rsplit('.').next().unwrap_or("bin");
            let path = loop {
                let path = format!("word/jade-paste-{next}.{extension}");
                next += 1;
                if !self.parts.contains_key(&path)
                    && !self.binary_parts.contains_key(&path)
                    && self.package.as_ref().is_none_or(|p| p.get(&path).is_none())
                {
                    break path;
                }
            };
            paths.insert(old.clone(), path);
        }
        for (old, part) in &clip.parts {
            let path = &paths[old];
            self.binary_parts.insert(path.clone(), part.bytes.clone());
            self.ensure_content_types_has_override(path, &part.content_type)?;
            if !part.relationships.is_empty() {
                let mut raw = DocxXmlDocument::parse(r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"/>"#).map_err(|e| e.to_string())?;
                for rel in &part.relationships {
                    let target = if rel.target_mode.as_deref() == Some("External") {
                        rel.target.clone()
                    } else {
                        format!("/{}", paths[&Self::resolve_target_path(old, &rel.target)])
                    };
                    let mut attrs = vec![
                        XmlAttribute {
                            name: "Id".into(),
                            value: rel.id.clone(),
                        },
                        XmlAttribute {
                            name: "Type".into(),
                            value: rel.r#type.clone(),
                        },
                        XmlAttribute {
                            name: "Target".into(),
                            value: target,
                        },
                    ];
                    if let Some(mode) = &rel.target_mode {
                        attrs.push(XmlAttribute {
                            name: "TargetMode".into(),
                            value: mode.clone(),
                        });
                    }
                    let node = raw.create_element("Relationship", attrs, vec![]);
                    raw.insert_node(
                        raw.root().id,
                        raw.root().children.len(),
                        XmlNode::Element(node),
                    )
                    .map_err(|e| e.to_string())?;
                }
                let rel_path = self.get_relationships_path(path);
                self.upsert_xml_part_content(
                    &rel_path,
                    raw.to_string().map_err(|e| e.to_string())?,
                );
            }
        }
        self.import_object_formatting(clip, &mut drawing, &paths)?;
        let mut ids = HashMap::new();
        for rel in &clip.relationships {
            let part = self
                .document_part
                .as_mut()
                .ok_or("document part is missing")?;
            let new = Relationship {
                id: Self::next_relationship_id(&part.relationships),
                r#type: rel.r#type.clone(),
                target: if rel.target_mode.as_deref() == Some("External") {
                    rel.target.clone()
                } else {
                    format!(
                        "/{}",
                        paths[&Self::resolve_target_path("word/document.xml", &rel.target)]
                    )
                },
                target_mode: rel.target_mode.clone(),
            };
            part.relationships.push(new.clone());
            ids.insert(rel.id.clone(), new.id.clone());
            self.ensure_document_relationships_part_has_relationship(&new)?;
        }
        if let Some(part) = self.document_part.as_ref() {
            if let Some(stored) = self.parts.get_mut(&part.path) {
                stored.relationships = part.relationships.clone();
            }
        }
        fn detach(
            element: &mut XmlElement,
            raw: &mut DocxXmlDocument,
            ids: &HashMap<String, String>,
        ) {
            element.id = XmlNodeId::new(UNASSIGNED);
            element.attributes.retain(|a| {
                !matches!(
                    a.name.as_str(),
                    "w14:paraId" | "w14:textId" | "wp14:anchorId" | "wp14:editId"
                )
            });
            for attr in &mut element.attributes {
                if attr.name.starts_with("r:") || attr.name == "o:relid" {
                    if let Some(id) = ids.get(&attr.value) {
                        attr.value = id.clone();
                    }
                }
                if (element.name == "wp:docPr" || element.name == "pic:cNvPr") && attr.name == "id"
                {
                    attr.value = raw.allocate_drawing_object_id().to_string();
                }
                if element.name == "v:shape" && attr.name == "id" {
                    fn has_id(element: &XmlElement, id: &str) -> bool {
                        element
                            .attributes
                            .iter()
                            .any(|a| a.name == "id" && a.value == id)
                            || element.children.iter().any(
                                |node| matches!(node, XmlNode::Element(child) if has_id(child, id)),
                            )
                    }
                    attr.value = loop {
                        let id = format!("_jade_copy_{}", raw.allocate_drawing_object_id());
                        if !has_id(raw.root(), &id) {
                            break id;
                        }
                    };
                }
            }
            for node in &mut element.children {
                if let XmlNode::Element(child) = node {
                    detach(child, raw, ids);
                }
            }
        }
        self.prime_drawing_object_ids();
        detach(
            &mut drawing,
            self.raw_document
                .as_mut()
                .ok_or("document XML is missing")?,
            &ids,
        );
        let mut run = self.read_drawing(&drawing)?;
        run.node_id = None;
        run.text_node_id = None;
        run.revision_node_id = None;
        let zero_width = self.zero_width_runs(paragraph);
        let p = self
            .paragraph_mut(paragraph)
            .ok_or("target paragraph is missing")?;
        let tail = split_runs_at_preserving_source(&mut p.runs, offset, &zero_width);
        let index = p.runs.len();
        p.runs.push(run);
        p.runs.extend(tail);
        self.sync_paragraph_text_preserving_drawings(paragraph);
        let run_id = self
            .paragraph(paragraph)
            .and_then(|p| p.runs.get(index))
            .and_then(|r| r.node_id)
            .ok_or("pasted run has no XML")?;
        let raw = self
            .raw_document
            .as_mut()
            .ok_or("document XML is missing")?;
        Self::assign_unassigned_ids(raw, &mut drawing);
        let run = raw.element_mut(run_id).ok_or("pasted run XML is missing")?;
        run.children.retain(|n| !matches!(n, XmlNode::Element(e) if matches!(e.name.as_str(),"w:drawing"|"w:pict"|"w:object"|"mc:AlternateContent")));
        run.children.push(XmlNode::Element(drawing));
        raw.rebuild_index_for_subtree(run_id);
        if let Some(document) = self.document.as_mut() {
            attach_text_box_xml_ids(Rc::make_mut(document), raw);
        }
        self.rebuild_paragraph_surfaces();
        Ok(index)
    }
}

/// Ids of elements built outside a document, for [`WordDocument::replace_object_drawing`]
/// to replace with ids of its own.
pub const UNASSIGNED: u32 = u32::MAX;

/// An element to put into a drawing; it gets an id when it is put in.
pub fn new_element(
    name: &str,
    attributes: Vec<XmlAttribute>,
    children: Vec<XmlNode>,
) -> XmlElement {
    XmlElement {
        id: XmlNodeId::new(UNASSIGNED),
        name: name.to_string(),
        attributes,
        children,
    }
}

/// [`new_element`] with element children only.
pub fn new_element_with(
    name: &str,
    attributes: Vec<XmlAttribute>,
    children: Vec<XmlElement>,
) -> XmlElement {
    new_element(
        name,
        attributes,
        children.into_iter().map(XmlNode::Element).collect(),
    )
}

/// Writes `element` and its subtree as XML text.
pub fn element_xml(element: &XmlElement) -> String {
    fn escape(text: &str, attribute: bool, out: &mut String) {
        for ch in text.chars() {
            match ch {
                '&' => out.push_str("&amp;"),
                '<' => out.push_str("&lt;"),
                '>' => out.push_str("&gt;"),
                '"' if attribute => out.push_str("&quot;"),
                _ => out.push(ch),
            }
        }
    }
    fn write(element: &XmlElement, out: &mut String) {
        out.push('<');
        out.push_str(&element.name);
        for attribute in &element.attributes {
            out.push(' ');
            out.push_str(&attribute.name);
            out.push_str("=\"");
            escape(&attribute.value, true, out);
            out.push('"');
        }
        if element.children.is_empty() {
            out.push_str("/>");
            return;
        }
        out.push('>');
        for child in &element.children {
            match child {
                XmlNode::Element(child) => write(child, out),
                XmlNode::Text(text) => escape(text, false, out),
                XmlNode::CData(data) => {
                    out.push_str("<![CDATA[");
                    out.push_str(data);
                    out.push_str("]]>");
                }
                XmlNode::Comment(_) => {}
            }
        }
        out.push_str("</");
        out.push_str(&element.name);
        out.push('>');
    }
    let mut out = String::new();
    write(element, &mut out);
    out
}

/// Parses an XML fragment — one element with its namespaces declared by the
/// caller — into a detached element whose ids are [`UNASSIGNED`].
pub fn parse_element(xml: &str) -> Result<XmlElement, String> {
    let document = DocxXmlDocument::parse(xml).map_err(|error| error.to_string())?;
    let mut element = document.root().clone();
    fn clear(element: &mut XmlElement) {
        element.id = XmlNodeId::new(UNASSIGNED);
        for child in &mut element.children {
            if let XmlNode::Element(child) = child {
                clear(child);
            }
        }
    }
    clear(&mut element);
    Ok(element)
}

/// Where a run's drawing sits inside the run: a child of it, or inside an
/// `mc:AlternateContent`'s choice.
enum DrawingSlot {
    Direct(usize),
    Choice {
        alternate: usize,
        choice: usize,
        drawing: usize,
    },
}

fn drawing_slot(run: &XmlElement) -> Option<DrawingSlot> {
    for (index, node) in run.children.iter().enumerate() {
        let XmlNode::Element(element) = node else {
            continue;
        };
        if element.name == "w:drawing" {
            return Some(DrawingSlot::Direct(index));
        }
        if element.name == "mc:AlternateContent" {
            if let Some((choice, drawing)) = WordDocument::alternate_content_choice_drawing(element)
            {
                return Some(DrawingSlot::Choice {
                    alternate: index,
                    choice,
                    drawing,
                });
            }
        }
    }
    None
}

impl WordDocument {
    /// Removes the selected run's drawing containers before synchronizing the
    /// model after deletion. Otherwise the unknown-child preservation bridge
    /// can keep a deleted drawing when the run also contains ordinary text.
    pub(crate) fn clear_object_run_drawing(&mut self, target: FloatingObjectTarget) {
        let id = self
            .paragraph(target.paragraph_index)
            .and_then(|paragraph| paragraph.runs.get(target.run_index))
            .and_then(|run| run.node_id);
        if let Some(run) = id.and_then(|id| {
            self.paragraph_tree_mut(target.paragraph_index)?
                .element_mut(id)
        }) {
            run.children.retain(|child| {
                !matches!(child,
                    XmlNode::Element(element) if matches!(element.name.as_str(),
                        "w:drawing" | "w:pict" | "w:object" | "mc:AlternateContent")
                        && (crate::drawing_xml::descendant(element, "w:txbxContent").is_some()
                            == (target.kind == FloatingObjectKind::TextBox))
                )
            });
        }
    }

    /// Takes the `w:r` with `id` out of paragraph `index` when all it has left
    /// is its formatting.
    pub(crate) fn remove_emptied_run(&mut self, index: usize, id: XmlNodeId) {
        let Some(raw) = self.paragraph_tree_mut(index) else {
            return;
        };
        let emptied = raw.element(id).is_some_and(|run| {
            (run.children.iter())
                .all(|child| matches!(child, XmlNode::Element(child) if child.name == "w:rPr"))
        });
        if let Some(path) = raw.path(id).filter(|_| emptied) {
            let _ = raw.remove_node(&path);
        }
    }

    /// The `w:drawing` of the picture or shape at `target`, as the package
    /// has it after every edit so far.
    pub fn object_drawing(&mut self, target: FloatingObjectTarget) -> Result<XmlElement, String> {
        self.ensure_roundtrip_xml()
            .map_err(|error| format!("the document cannot be edited: {error}"))?;
        let run_id = self.object_run_element_id(target)?;
        let raw = self
            .raw_document
            .as_ref()
            .ok_or("the document has no editable XML")?;
        let run = raw.element(run_id).ok_or("the object's run is missing")?;
        match drawing_slot(run).ok_or("the object has no drawing")? {
            DrawingSlot::Direct(index) => match &run.children[index] {
                XmlNode::Element(drawing) => Ok(drawing.clone()),
                _ => unreachable!(),
            },
            DrawingSlot::Choice {
                alternate,
                choice,
                drawing,
            } => {
                let XmlNode::Element(alternate) = &run.children[alternate] else {
                    unreachable!()
                };
                let XmlNode::Element(choice) = &alternate.children[choice] else {
                    unreachable!()
                };
                match &choice.children[drawing] {
                    XmlNode::Element(drawing) => Ok(drawing.clone()),
                    _ => unreachable!(),
                }
            }
        }
    }

    /// The id of the `w:r` holding the object at `target`, writing the
    /// paragraph's XML first when the run has none yet.
    fn object_run_element_id(&mut self, target: FloatingObjectTarget) -> Result<XmlNodeId, String> {
        let has_object = |run: &Run| match target.kind {
            FloatingObjectKind::Image => run.image.is_some(),
            FloatingObjectKind::TextBox => run.text_box.is_some(),
        };
        let run = self
            .paragraph(target.paragraph_index)
            .and_then(|paragraph| paragraph.runs.get(target.run_index))
            .filter(|run| has_object(run))
            .ok_or("the object is not in the document")?;
        if let Some(id) = run.node_id {
            return Ok(id);
        }
        self.sync_paragraph_text(target.paragraph_index);
        self.paragraph(target.paragraph_index)
            .and_then(|paragraph| paragraph.runs.get(target.run_index))
            .and_then(|run| run.node_id)
            .ok_or_else(|| "the object's run has no XML".to_string())
    }

    /// Puts `drawing` in place of the object's `w:drawing` and reads the
    /// object again from it. Elements built with [`new_element`] get ids
    /// here. A text box keeps its text — the paragraphs the caret edits — as
    /// the model has it.
    pub fn replace_object_drawing(
        &mut self,
        target: FloatingObjectTarget,
        mut drawing: XmlElement,
    ) -> Result<(), String> {
        let run_id = self.object_run_element_id(target)?;
        let reread = self.read_drawing(&drawing)?;
        // Whether the text inside changed (WordArt's text, a text colour):
        // then the model's text box paragraphs are read again too.
        let text_of = |drawing: &XmlElement| {
            crate::drawing_xml::descendant(drawing, "w:txbxContent").map(element_xml)
        };
        let content_changed =
            text_of(&drawing) != self.object_drawing(target).ok().as_ref().and_then(text_of);
        {
            let raw = self
                .raw_document
                .as_mut()
                .ok_or("the document has no editable XML")?;
            Self::assign_unassigned_ids(raw, &mut drawing);
            let run = raw
                .element_mut(run_id)
                .ok_or("the object's run is missing")?;
            match drawing_slot(run).ok_or("the object has no drawing")? {
                DrawingSlot::Direct(index)
                    if crate::drawing_xml::descendant(&drawing, "w14:contentPart").is_some() =>
                {
                    // Ink is a Word 2010 element: Word writes it as the
                    // choice of an `mc:AlternateContent` requiring `wpi`.
                    let attribute = |name: &str, value: &str| XmlAttribute {
                        name: name.to_string(),
                        value: value.to_string(),
                    };
                    let choice = new_element_with(
                        "mc:Choice",
                        vec![attribute("Requires", "wpi")],
                        vec![drawing],
                    );
                    let mut alternate = new_element_with(
                        "mc:AlternateContent",
                        vec![
                            attribute(
                                "xmlns:mc",
                                "http://schemas.openxmlformats.org/markup-compatibility/2006",
                            ),
                            attribute(
                                "xmlns:wpi",
                                "http://schemas.microsoft.com/office/word/2010/wordprocessingInk",
                            ),
                        ],
                        vec![choice],
                    );
                    Self::assign_unassigned_ids(raw, &mut alternate);
                    let run = raw
                        .element_mut(run_id)
                        .ok_or("the object's run is missing")?;
                    run.children[index] = XmlNode::Element(alternate);
                }
                DrawingSlot::Direct(index) => run.children[index] = XmlNode::Element(drawing),
                DrawingSlot::Choice {
                    alternate,
                    choice,
                    drawing: index,
                } => {
                    let XmlNode::Element(alternate) = &mut run.children[alternate] else {
                        unreachable!()
                    };
                    if let XmlNode::Element(choice) = &mut alternate.children[choice] {
                        choice.children[index] = XmlNode::Element(drawing);
                    }
                    // The fallback shows the object as it was before.
                    alternate.children.retain(|child| {
                        !matches!(child, XmlNode::Element(element) if element.name == "mc:Fallback")
                    });
                }
            }
            raw.rebuild_index_for_subtree(run_id);
        }
        let run = self
            .paragraph_mut(target.paragraph_index)
            .and_then(|paragraph| paragraph.runs.get_mut(target.run_index))
            .ok_or("the object is not in the document")?;
        match (reread.image, reread.text_box) {
            (Some(image), _) => {
                run.image = Some(image);
                run.text_box = None;
            }
            (None, Some(mut text_box)) => {
                let previous = run.text_box.take();
                let keep_text = previous.is_some() && !content_changed;
                // A fitted box's text keeps what it was fitted to; new text
                // (or a new box, or fitting just turned on) is fitted again.
                let mut baseline = jade_docx_reader::TextFitBaseline::Refit;
                if let Some(previous) = previous.filter(|_| keep_text) {
                    if previous.extras().fits_shape_to_text {
                        baseline = previous.extras().fit_baseline;
                    }
                    text_box.blocks = previous.blocks;
                    text_box.text = previous.text;
                }
                if text_box.extras().fits_shape_to_text {
                    text_box.extras_mut().fit_baseline = baseline;
                }
                run.text_box = Some(text_box);
                run.image = None;
                if !keep_text {
                    // Its paragraphs are new: bind them to the XML they
                    // came from, as loading does.
                    if let (Some(document), Some(raw)) =
                        (self.document.as_mut(), self.raw_document.as_ref())
                    {
                        attach_text_box_xml_ids(Rc::make_mut(document), raw);
                    }
                }
            }
            (None, None) => return Err("the drawing holds no object jade can show".into()),
        }
        self.sync_paragraph_text_preserving_drawings(target.paragraph_index);
        self.rebuild_paragraph_surfaces();
        Ok(())
    }

    /// Reads a `w:drawing` the way loading reads the document's: its
    /// pictures, charts and SmartArt resolved against the package, its theme
    /// colours resolved against the theme.
    pub(crate) fn read_drawing(&self, drawing: &XmlElement) -> Result<Run, String> {
        let mut declarations = String::new();
        if let Some(raw) = self.raw_document.as_ref() {
            for attribute in &raw.root().attributes {
                if attribute.name.starts_with("xmlns") || attribute.name == "mc:Ignorable" {
                    declarations.push(' ');
                    declarations.push_str(&attribute.name);
                    declarations.push_str("=\"");
                    declarations.push_str(&attribute.value.replace('"', "&quot;"));
                    declarations.push('"');
                }
            }
        }
        for (prefix, uri) in DRAWING_NAMESPACES {
            let name = format!("xmlns:{prefix}");
            if !declarations.contains(&format!(" {name}=")) {
                declarations.push_str(&format!(" {name}=\"{uri}\""));
            }
        }
        let xml = format!(
            "<w:document{declarations}><w:body><w:p><w:r>{}</w:r></w:p></w:body></w:document>",
            element_xml(drawing)
        );
        let theme = self
            .loaded_theme_part()
            .unwrap_or_else(ThemePart::office_default);
        let settings = self.loaded_document_settings();
        let _theme_colors = crate::theme::ThemeColorScope::enter_with_mapping(
            Some(&theme),
            &settings.color_scheme_mapping,
        );
        let mut parsed = DocumentParser::new()
            .parse_document_xml(&xml)
            .map_err(|error| format!("the drawing cannot be read: {error}"))?;
        if let Some(doc_part) = self.document_part.as_ref() {
            // Only the parts this drawing can reach: its own media, and the
            // chart and diagram parts (small XML) a chart or SmartArt reads.
            let mut referenced = HashSet::new();
            fn collect(element: &XmlElement, out: &mut HashSet<String>) {
                for attribute in &element.attributes {
                    if attribute.name.starts_with("r:") {
                        out.insert(attribute.value.clone());
                    }
                }
                for child in &element.children {
                    if let XmlNode::Element(child) = child {
                        collect(child, out);
                    }
                }
            }
            collect(drawing, &mut referenced);
            let mut package = OpenXmlPackage {
                files: Default::default(),
                relationships: Vec::new(),
                original_size_bytes: None,
            };
            for relationship in &doc_part.relationships {
                let path = Self::resolve_target_path(&doc_part.path, &relationship.target);
                let wanted = referenced.contains(&relationship.id)
                    || path.starts_with("word/diagrams/")
                    || path.starts_with("word/charts/");
                if !wanted || relationship.target_mode.as_deref() == Some("External") {
                    continue;
                }
                let bytes = self
                    .binary_parts
                    .get(&path)
                    .cloned()
                    .or_else(|| {
                        self.parts
                            .get(&path)
                            .map(|part| part.content.as_bytes().to_vec())
                    })
                    .or_else(|| {
                        self.package
                            .as_ref()
                            .and_then(|package| package.get(&path))
                            .cloned()
                    });
                if let Some(bytes) = bytes {
                    std::sync::Arc::make_mut(&mut package.files).insert(path, bytes);
                }
            }
            Self::resolve_images(&mut parsed, doc_part, &package);
            Self::resolve_charts(&mut parsed, doc_part, &package);
            Self::resolve_diagrams(&mut parsed, doc_part, &package);
        }
        if let Some(doc_part) = self.document_part.as_ref() {
            Self::resolve_hyperlinks(&mut parsed, doc_part);
        }
        // What loading does to the body, for the paragraphs of a text box.
        if let Some(body) = parsed.body.as_mut() {
            Self::capture_direct_run_fonts(&mut body.elements);
        }
        if let Some(styles_part) = self.styles_part.as_ref() {
            Self::apply_style_paragraph_defaults_to_document(
                &mut parsed,
                styles_part,
                self.loaded_document_settings()
                    .compat
                    .setting_on("overrideTableStyleFontSizeAndJustification"),
            );
            Self::apply_table_style_cell_margins_to_document(&mut parsed, styles_part);
            Self::apply_table_styles_to_document(&mut parsed, styles_part);
            Self::apply_style_numbering_to_document(&mut parsed, styles_part);
            Self::apply_run_font_defaults_to_document(&mut parsed, styles_part);
        }
        Self::apply_theme_to_document(&mut parsed, &theme, &settings.color_scheme_mapping);
        Self::force_apply_theme_to_document(&mut parsed, &theme, &settings.color_scheme_mapping);
        let run = parsed
            .body
            .and_then(|body| {
                body.elements.into_iter().find_map(|element| match element {
                    BodyElement::Paragraph(paragraph) => paragraph
                        .runs
                        .into_iter()
                        .find(|run| run.image.is_some() || run.text_box.is_some()),
                    _ => None,
                })
            })
            .ok_or("the drawing holds no object jade can show")?;
        Ok(run)
    }

    fn assign_unassigned_ids(raw: &mut DocxXmlDocument, element: &mut XmlElement) {
        if element.id.raw() == UNASSIGNED {
            element.id = raw.allocate_node_id();
        }
        for child in &mut element.children {
            if let XmlNode::Element(child) = child {
                Self::assign_unassigned_ids(raw, child);
            }
        }
    }

    /// Adds `bytes` as a new media part (`word/media/…`) related to the
    /// document, and returns the relationship's id.
    pub fn add_object_media(
        &mut self,
        bytes: &[u8],
        extension: &str,
        content_type: &str,
    ) -> Result<String, String> {
        let media_path = self.next_image_part_path("jade-image", extension);
        let relationship = {
            let document_part = self
                .document_part
                .as_mut()
                .ok_or_else(|| "main document part is unavailable".to_string())?;
            let relationship = Relationship {
                id: Self::next_relationship_id(&document_part.relationships),
                r#type: RelationshipTypes::Image.as_str().to_string(),
                target: media_path
                    .strip_prefix("word/")
                    .unwrap_or(media_path.as_str())
                    .to_string(),
                target_mode: None,
            };
            document_part.relationships.push(relationship.clone());
            relationship
        };
        if let Some(document_part) = self.document_part.as_ref() {
            if let Some(part) = self.parts.get_mut(&document_part.path) {
                part.relationships = document_part.relationships.clone();
            }
        }
        self.ensure_document_relationships_part_has_relationship(&relationship)?;
        self.ensure_content_types_has_image(&media_path, extension, content_type)?;
        self.removed_parts.remove(&media_path);
        self.binary_parts.insert(media_path, bytes.to_vec());
        Ok(relationship.id)
    }

    /// The bytes of the part relationship `relationship_id` points at: a
    /// picture's media, a chart's or a diagram's XML.
    pub fn object_media(&self, relationship_id: &str) -> Option<Vec<u8>> {
        let path = self.object_part_path(relationship_id)?;
        self.binary_parts
            .get(&path)
            .cloned()
            .or_else(|| {
                self.parts
                    .get(&path)
                    .map(|part| part.content.as_bytes().to_vec())
            })
            .or_else(|| {
                self.package
                    .as_ref()
                    .and_then(|package| package.get(&path))
                    .cloned()
            })
    }

    fn object_part_path(&self, relationship_id: &str) -> Option<String> {
        let document_part = self.document_part.as_ref()?;
        let relationship = document_part
            .relationships
            .iter()
            .find(|relationship| relationship.id == relationship_id)?;
        Some(Self::resolve_target_path(
            &document_part.path,
            &relationship.target,
        ))
    }

    /// Adds a part at `{stem}{n}.{extension}` (the first free `n`), related
    /// to the document with `relationship_type` and declared with
    /// `content_type`; returns the relationship's id. For a SmartArt
    /// graphic's data, layout, style, colours and drawing.
    pub fn add_object_part(
        &mut self,
        stem: &str,
        extension: &str,
        bytes: &[u8],
        content_type: &str,
        relationship_type: &str,
    ) -> Result<String, String> {
        let path = (1..)
            .map(|index| format!("{stem}{index}.{extension}"))
            .find(|candidate| {
                !self.parts.contains_key(candidate)
                    && !self.binary_parts.contains_key(candidate)
                    && !self
                        .package
                        .as_ref()
                        .is_some_and(|package| package.files.contains_key(candidate))
            })
            .expect("an unbounded search finds a free name");
        let relationship = {
            let document_part = self
                .document_part
                .as_mut()
                .ok_or_else(|| "main document part is unavailable".to_string())?;
            let relationship = Relationship {
                id: Self::next_relationship_id(&document_part.relationships),
                r#type: relationship_type.to_string(),
                target: path
                    .strip_prefix("word/")
                    .unwrap_or(path.as_str())
                    .to_string(),
                target_mode: None,
            };
            document_part.relationships.push(relationship.clone());
            relationship
        };
        if let Some(document_part) = self.document_part.as_ref() {
            if let Some(part) = self.parts.get_mut(&document_part.path) {
                part.relationships = document_part.relationships.clone();
            }
        }
        self.ensure_document_relationships_part_has_relationship(&relationship)?;
        self.ensure_content_types_has_override(&path, content_type)?;
        self.removed_parts.remove(&path);
        self.write_object_part(&path, bytes)?;
        Ok(relationship.id)
    }

    /// Writes new contents for the part `relationship_id` points at.
    pub fn replace_object_part(
        &mut self,
        relationship_id: &str,
        bytes: &[u8],
    ) -> Result<(), String> {
        let path = self
            .object_part_path(relationship_id)
            .ok_or("the part is not related to the document")?;
        self.write_object_part(&path, bytes)
    }

    fn write_object_part(&mut self, path: &str, bytes: &[u8]) -> Result<(), String> {
        if path.ends_with(".xml") {
            let text = String::from_utf8(bytes.to_vec()).map_err(|error| error.to_string())?;
            self.binary_parts.remove(path);
            self.upsert_xml_part_content(path, text);
        } else {
            self.binary_parts.insert(path.to_string(), bytes.to_vec());
        }
        Ok(())
    }

    /// A SmartArt graphic's drawing part relationship, which its data part
    /// names (`dsp:dataModelExt@relId`); `kind` is `diagramDrawing`.
    pub fn related_part_relationship(&self, data_relationship: &str, kind: &str) -> Option<String> {
        if kind != "diagramDrawing" {
            return None;
        }
        let data = self.object_media(data_relationship)?;
        super::diagram_drawing_relationship_id(std::str::from_utf8(&data).ok()?)
            .filter(|id| self.object_part_path(id).is_some())
    }

    /// A fresh `wp:docPr` / `cNvPr` id, unique in the document.
    pub fn new_drawing_object_id(&mut self) -> u32 {
        let _ = self.ensure_roundtrip_xml();
        self.prime_drawing_object_ids();
        self.raw_document
            .as_mut()
            .map(DocxXmlDocument::allocate_drawing_object_id)
            .unwrap_or(1)
    }
}

/// Namespaces a drawing may use that a document does not always declare.
pub const DRAWING_NAMESPACES: &[(&str, &str)] = &[
    (
        "w",
        "http://schemas.openxmlformats.org/wordprocessingml/2006/main",
    ),
    (
        "r",
        "http://schemas.openxmlformats.org/officeDocument/2006/relationships",
    ),
    (
        "wp",
        "http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing",
    ),
    ("a", "http://schemas.openxmlformats.org/drawingml/2006/main"),
    (
        "pic",
        "http://schemas.openxmlformats.org/drawingml/2006/picture",
    ),
    (
        "wps",
        "http://schemas.microsoft.com/office/word/2010/wordprocessingShape",
    ),
    (
        "wpg",
        "http://schemas.microsoft.com/office/word/2010/wordprocessingGroup",
    ),
    (
        "mc",
        "http://schemas.openxmlformats.org/markup-compatibility/2006",
    ),
    (
        "a14",
        "http://schemas.microsoft.com/office/drawing/2010/main",
    ),
    (
        "w14",
        "http://schemas.microsoft.com/office/word/2010/wordml",
    ),
    (
        "wp14",
        "http://schemas.microsoft.com/office/word/2010/wordprocessingDrawing",
    ),
    (
        "c",
        "http://schemas.openxmlformats.org/drawingml/2006/chart",
    ),
    (
        "dgm",
        "http://schemas.openxmlformats.org/drawingml/2006/diagram",
    ),
    (
        "asvg",
        "http://schemas.microsoft.com/office/drawing/2016/SVG/main",
    ),
];
