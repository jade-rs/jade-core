//! Word's "Resize shape to fit text" (`a:spAutoFit`,
//! `mso-fit-shape-to-text:t`): when a box takes its text's height.
//!
//! Word saves the fitted extent and shows it as saved until the box's text
//! changes. The editor's fonts are not Word's, so refitting an untouched box
//! would move it and the text wrapped around it. A box therefore keeps its
//! saved height until its content differs from what it was opened with
//! ([`TextFitBaseline`]), or it is new: `canvas_renderer::refits_to_text`.

use std::hash::{Hash, Hasher};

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
