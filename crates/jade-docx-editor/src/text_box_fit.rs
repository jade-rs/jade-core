//! Word's "Resize shape to fit text" (`a:spAutoFit`,
//! `mso-fit-shape-to-text:t`): when a box takes its text's height.
//!
//! The opened content is the edit baseline for saving. On Windows, horizontal
//! text stories in supported shapes are also fitted when the document opens.

use std::hash::{Hash, Hasher};

use crate::docx_xml::{XmlElement, XmlNode};
use jade_docx_reader::word_platform::{word_layout_platform, WordLayoutPlatform};
use jade_docx_reader::{BodyElement, Document, RunTextBox, TextBoxShape, TextFitBaseline};

fn windows_word_text_story(text_box: &RunTextBox) -> bool {
    word_layout_platform() == WordLayoutPlatform::Windows
        && !text_box.extras().vertical_text
        && !text_box.blocks.is_empty()
        && text_box
            .blocks
            .iter()
            .all(|block| block.as_paragraph().is_some())
}

pub(crate) fn windows_word_text_story_admits_partial_line(text_box: &RunTextBox) -> bool {
    matches!(
        text_box.shape.hand_traced(),
        TextBoxShape::Rectangle | TextBoxShape::Ellipse
    ) && windows_word_text_story(text_box)
}

pub(crate) fn fits_when_opened(text_box: &RunTextBox) -> bool {
    text_box.extras().fits_shape_to_text
        && matches!(
            text_box.shape.hand_traced(),
            TextBoxShape::Rectangle
                | TextBoxShape::RoundedRectangle
                | TextBoxShape::Triangle
                | TextBoxShape::Ellipse
        )
        && windows_word_text_story(text_box)
}

pub(crate) fn lays_out_at_fitted_height(text_box: &RunTextBox) -> bool {
    fits_when_opened(text_box) || refits_to_text(text_box)
}

/// A hash of what the box's text is laid out from: its paragraphs' text,
/// and the formatting of each stretch of it. It does not depend on where
/// runs split, so a comment, a bookmark or any other edit that splits runs
/// without changing what they show leaves it as it was; comment anchors and
/// marker-only runs are left out, and XML ids are not serialized.
pub(crate) fn content_fingerprint(text_box: &RunTextBox) -> u64 {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    hash_blocks(&text_box.blocks, &mut hasher);
    hasher.finish()
}

fn hash_json(value: &impl serde::Serialize, hasher: &mut impl Hasher) {
    serde_json::to_string(value)
        .unwrap_or_default()
        .hash(hasher);
}

fn hash_blocks(blocks: &[BodyElement], hasher: &mut impl Hasher) {
    for block in blocks {
        match block {
            BodyElement::Paragraph(paragraph) => {
                0_u8.hash(hasher);
                hash_json(&paragraph.properties, hasher);
                hash_runs(&paragraph.runs, hasher);
            }
            BodyElement::Table(table) => {
                1_u8.hash(hasher);
                // The table's own formatting, then each cell's text.
                let mut frame = (**table).clone();
                for cell in frame.rows.iter_mut().flat_map(|row| row.cells.iter_mut()) {
                    cell.blocks.clear();
                }
                hash_json(&frame, hasher);
                for cell in table.rows.iter().flat_map(|row| &row.cells) {
                    2_u8.hash(hasher);
                    hash_blocks(&cell.blocks, hasher);
                }
            }
            BodyElement::Math(math) => {
                3_u8.hash(hasher);
                hash_json(math, hasher);
            }
        }
    }
}

/// A paragraph's runs as stretches of text that share their formatting:
/// adjacent runs formatted alike hash as one, and a run that shows nothing
/// (a comment reference, an empty split) not at all.
fn hash_runs(runs: &[jade_docx_reader::Run], hasher: &mut impl Hasher) {
    let mut stretch: Option<String> = None;
    for run in runs {
        let shows_something = !run.text.is_empty()
            || run.image.is_some()
            || run.text_box.is_some()
            || run.math.is_some()
            || run.field.is_some()
            || run.note_separator.is_some()
            || !run.footnote_reference_ids.is_empty()
            || !run.endnote_reference_ids.is_empty();
        if !shows_something {
            continue;
        }
        let format = serde_json::to_string(&(
            &run.properties,
            &run.image,
            &run.text_box,
            &run.math,
            &run.field,
            &run.hyperlink,
            &run.revision,
            &run.footnote_reference_ids,
            &run.endnote_reference_ids,
            &run.note_separator,
        ))
        .unwrap_or_default();
        if stretch.as_deref() != Some(format.as_str()) {
            0xff_u8.hash(hasher);
            format.hash(hasher);
            stretch = Some(format);
        }
        // Raw bytes, with no terminator: a split inside a stretch hashes
        // the same as the whole.
        hasher.write(run.text.as_bytes());
    }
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

/// Records the opened content for autofit boxes that track edits.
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
/// `wp:extent@cy`, the shape's `a:xfrm/a:ext@cy`, and the style `height`
/// of the VML shape holding the `v:textbox`.
fn edit_heights(run: &mut XmlElement, height_px: f64, mut edit: impl FnMut(&mut String, String)) {
    let (emu, points) = (emu(height_px), points(height_px));
    visit_frame(run, "", &mut |element, parent| {
        let cy = element.name == "wp:extent" || (element.name == "a:ext" && parent == "a:xfrm");
        // The VML shape that holds the text box, not a group around it.
        let vml_shape = element.name.starts_with("v:")
            && element
                .children
                .iter()
                .any(|child| matches!(child, XmlNode::Element(child) if child.name == "v:textbox"));
        for attribute in &mut element.attributes {
            if cy && attribute.name == "cy" {
                edit(&mut attribute.value, emu.clone());
            } else if vml_shape && attribute.name == "style" {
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::docx_xml::DocxXmlDocument;

    fn style_of<'a>(element: &'a XmlElement, name: &str) -> Vec<&'a str> {
        let mut found = Vec::new();
        if element.name == name {
            found.extend(
                element
                    .attributes
                    .iter()
                    .filter(|attribute| attribute.name == "style")
                    .map(|attribute| attribute.value.as_str()),
            );
        }
        for child in &element.children {
            if let XmlNode::Element(child) = child {
                found.extend(style_of(child, name));
            }
        }
        found
    }

    /// A refitted VML box saves its height on the shape that holds the
    /// `v:textbox`: not on a group around it, nor on a shape inside its text.
    #[test]
    fn a_refitted_vml_box_saves_its_height_on_its_own_shape() {
        let xml = r#"<w:r xmlns:w="w" xmlns:v="v"><w:pict><v:group style="width:200pt;height:50pt"><v:shape style="width:180pt;height:18pt;z-index:1"><v:textbox style="mso-fit-shape-to-text:t"><w:txbxContent><w:p><w:r><w:pict><v:shape style="width:9pt;height:9pt"/></w:pict></w:r></w:p></w:txbxContent></v:textbox></v:shape></v:group></w:pict></w:r>"#;
        let mut run = DocxXmlDocument::parse(xml).unwrap().root().clone();
        assert!(writes_height(&run, 48.0));
        write_height(&mut run, 48.0);
        assert_eq!(style_of(&run, "v:group"), ["width:200pt;height:50pt"]);
        assert_eq!(
            style_of(&run, "v:shape"),
            ["width:180pt;height:36pt;z-index:1", "width:9pt;height:9pt"]
        );
        assert!(!writes_height(&run, 48.0));
    }
}
