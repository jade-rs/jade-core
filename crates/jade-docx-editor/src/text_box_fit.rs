//! Word's "Resize shape to fit text" (`a:spAutoFit`,
//! `mso-fit-shape-to-text:t`): when a box takes its text's height.
//!
//! Word saves the fitted extent and shows it as saved until the box's text
//! changes. The editor's fonts are not Word's, so refitting an untouched box
//! would move it and the text wrapped around it. A box therefore keeps its
//! saved height until its content differs from what it was opened with
//! ([`TextFitBaseline`]), or it is new: [`refits_to_text`].

use std::hash::{Hash, Hasher};

use crate::docx_xml::{XmlElement, XmlNode};
use jade_docx_reader::{BodyElement, Document, RunTextBox, TextFitBaseline};

/// A hash of what the box's text is laid out from: its blocks' text and
/// formatting. XML ids are not serialized; comment anchors are dropped.
pub(crate) fn content_fingerprint(text_box: &RunTextBox) -> u64 {
    fn strip(value: &mut serde_json::Value) {
        match value {
            serde_json::Value::Object(map) => {
                for key in ["comment_ranges", "comment_markers", "comment_reference_ids"] {
                    map.remove(key);
                }
                map.values_mut().for_each(strip);
            }
            serde_json::Value::Array(items) => items.iter_mut().for_each(strip),
            _ => {}
        }
    }
    let mut value = serde_json::to_value(&text_box.blocks).unwrap_or_default();
    strip(&mut value);
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    value.to_string().hash(&mut hasher);
    hasher.finish()
}

/// Whether the box takes its text's height rather than the one it saved: it
/// fits its text, sets it horizontally, has some, and its content changed
/// since it was opened (or it is new).
pub(crate) fn refits_to_text(text_box: &RunTextBox) -> bool {
    let extras = text_box.extras();
    extras.fits_shape_to_text
        && !extras.vertical_text
        && !text_box.blocks.is_empty()
        && match extras.fit_baseline {
            TextFitBaseline::Saved => false,
            TextFitBaseline::Refit => true,
            TextFitBaseline::Content(fingerprint) => fingerprint != content_fingerprint(text_box),
        }
}

/// Records the content every box that fits its text was opened with, so each
/// keeps the extent Word saved until its content changes.
pub(crate) fn record_fit_baselines(document: &mut Document) {
    fn visit(elements: &mut [BodyElement]) {
        for element in elements {
            match element {
                BodyElement::Paragraph(paragraph) => {
                    for text_box in paragraph
                        .runs
                        .iter_mut()
                        .filter_map(|run| run.text_box.as_mut())
                    {
                        if text_box.extras().fits_shape_to_text
                            && text_box.extras().fit_baseline == TextFitBaseline::Saved
                        {
                            let fingerprint = content_fingerprint(text_box);
                            text_box.extras_mut().fit_baseline =
                                TextFitBaseline::Content(fingerprint);
                        }
                        visit(&mut text_box.blocks);
                    }
                }
                BodyElement::Table(table) => {
                    for cell in table.rows.iter_mut().flat_map(|row| row.cells.iter_mut()) {
                        visit(&mut cell.blocks);
                    }
                }
                BodyElement::Math(_) => {}
            }
        }
    }
    if let Some(body) = document.body.as_mut() {
        visit(&mut body.elements);
    }
    for note in document
        .footnotes
        .values_mut()
        .chain(document.endnotes.values_mut())
    {
        visit(&mut note.body);
    }
}

/// A height in EMU, as `wp:extent@cy` and `a:ext@cy` save it.
fn emu(height_px: f64) -> String {
    ((height_px * 9525.0).round() as i64).to_string()
}

/// A height in points, as a VML style saves it.
fn points(height_px: f64) -> String {
    let text = format!("{:.2}", height_px * 0.75);
    let text = text.trim_end_matches('0').trim_end_matches('.');
    format!("{text}pt")
}

/// Visits a text box run's frame: its drawing and VML fallback, not the
/// drawings inside its own text.
fn visit_frame(
    element: &mut XmlElement,
    parent: &str,
    visit: &mut impl FnMut(&mut XmlElement, &str),
) {
    visit(element, parent);
    let name = element.name.clone();
    for child in &mut element.children {
        if let XmlNode::Element(child) = child {
            if child.name != "w:txbxContent" {
                visit_frame(child, &name, visit);
            }
        }
    }
}

/// The VML style with its `height` set to `height`; `None` when it has none.
fn vml_style_with_height(style: &str, height: &str) -> Option<String> {
    let mut found = false;
    let declarations = style
        .split(';')
        .map(|declaration| match declaration.split_once(':') {
            Some((name, _)) if name.trim().eq_ignore_ascii_case("height") => {
                found = true;
                format!("{}:{height}", name)
            }
            _ => declaration.to_string(),
        })
        .collect::<Vec<_>>();
    found.then(|| declarations.join(";"))
}

/// Applies `edit` to every attribute that saves a text box run's height:
/// `wp:extent@cy`, the shape's `a:xfrm/a:ext@cy`, and the VML shape's
/// style `height`.
fn edit_heights(run: &mut XmlElement, height_px: f64, mut edit: impl FnMut(&mut String, String)) {
    let (emu, points) = (emu(height_px), points(height_px));
    visit_frame(run, "", &mut |element, parent| {
        let cy = element.name == "wp:extent" || (element.name == "a:ext" && parent == "a:xfrm");
        for attribute in &mut element.attributes {
            if cy && attribute.name == "cy" {
                edit(&mut attribute.value, emu.clone());
            } else if element.name.starts_with("v:") && attribute.name == "style" {
                if let Some(style) = vml_style_with_height(&attribute.value, &points) {
                    edit(&mut attribute.value, style);
                }
            }
        }
    });
}

/// Whether saving `height_px` changes the run's XML.
pub(crate) fn writes_height(run: &XmlElement, height_px: f64) -> bool {
    let mut run = run.clone();
    let mut changes = false;
    edit_heights(&mut run, height_px, |value, new| changes |= *value != new);
    changes
}

/// Saves a refitted box's height in its run's drawing and VML fallback. The
/// anchor's position is left as it is.
pub(crate) fn write_height(run: &mut XmlElement, height_px: f64) {
    edit_heights(run, height_px, |value, new| *value = new);
}

/// The XML ids of the runs whose box refits its text.
pub(crate) fn refitting_runs(
    document: &Document,
) -> std::collections::HashSet<crate::docx_xml::XmlNodeId> {
    fn visit(
        elements: &[BodyElement],
        out: &mut std::collections::HashSet<crate::docx_xml::XmlNodeId>,
    ) {
        for element in elements {
            match element {
                BodyElement::Paragraph(paragraph) => {
                    for run in &paragraph.runs {
                        let Some(text_box) = run.text_box.as_ref() else {
                            continue;
                        };
                        if let Some(id) = run.node_id.filter(|_| refits_to_text(text_box)) {
                            out.insert(id);
                        }
                        visit(&text_box.blocks, out);
                    }
                }
                BodyElement::Table(table) => {
                    for cell in table.rows.iter().flat_map(|row| &row.cells) {
                        visit(&cell.blocks, out);
                    }
                }
                BodyElement::Math(_) => {}
            }
        }
    }
    let mut out = std::collections::HashSet::new();
    if let Some(body) = document.body.as_ref() {
        visit(&body.elements, &mut out);
    }
    out
}
