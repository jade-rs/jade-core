//! The semantic model assigns one field to a run. WordprocessingML permits
//! field boundaries and inline objects anywhere among a run's children. Split
//! mixed runs before both consumers parse the XML, keeping their IDs aligned.
use std::{borrow::Cow, ops::Range};

use memchr::{memmem, memrchr};
use quick_xml::{events::Event, Reader};

struct Run {
    depth: usize,
    opening: Range<usize>,
    properties: Option<Range<usize>>,
    child: Option<(usize, ChildKind)>,
    children: Vec<(usize, ChildKind)>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ChildKind {
    Properties,
    FieldMarker,
    Text,
    Drawing,
    InlineObject,
    Other,
}

impl ChildKind {
    fn from_name(name: &[u8]) -> Self {
        match name {
            b"w:rPr" => Self::Properties,
            b"w:fldChar" => Self::FieldMarker,
            // A rendered page break is a marker in the text; it goes with it.
            b"w:t"
            | b"w:delText"
            | b"w:tab"
            | b"w:ptab"
            | b"w:br"
            | b"w:cr"
            | b"w:sym"
            | b"w:softHyphen"
            | b"w:noBreakHyphen"
            | b"w:lastRenderedPageBreak" => Self::Text,
            // A drawing with its fallback is one drawing (an inline one when
            // its choice is; see `normalize`).
            b"w:drawing" | b"w:pict" | b"mc:AlternateContent" => Self::Drawing,
            b"w:object" => Self::InlineObject,
            _ => Self::Other,
        }
    }
}

impl Run {
    fn finish_child(&mut self, start: usize, end: usize, kind: ChildKind) {
        if kind == ChildKind::Properties {
            self.properties = Some(start..end);
        } else {
            self.children.push((start, kind));
        }
    }
}

// Most inline drawings are already in their own runs. Recognize that
// lexical shape before the event pass. Comments, nested markup around the
// object and other ambiguous input fall through to the XML reader.
fn is_standalone_object(xml: &[u8], start: usize, open: &[u8], close: &[u8]) -> bool {
    fn is_tag_start(text: &[u8], prefix: &[u8]) -> bool {
        text.strip_prefix(prefix)
            .and_then(|rest| rest.first())
            .is_some_and(|&byte| matches!(byte, b'>' | b' ' | b'\t' | b'\r' | b'\n'))
    }

    let before = xml[..start].trim_ascii_end();
    let before = if before.ends_with(b"</w:rPr>") {
        let Some(properties) = memmem::rfind(before, b"<w:rPr") else {
            return false;
        };
        before[..properties].trim_ascii_end()
    } else {
        before
    };
    let Some(run) = memrchr(b'<', before) else {
        return false;
    };
    let Some(next) = memmem::find(&xml[start..], close) else {
        return false;
    };
    let body = &xml[start + open.len()..start + next];
    is_tag_start(&before[run..], b"<w:r")
        && memmem::find(body, open).is_none()
        && memmem::find(body, b"<!").is_none()
        && is_tag_start(
            xml[start + next + close.len()..].trim_ascii_start(),
            b"</w:r",
        )
}

fn may_have_mixed_objects(xml: &[u8]) -> bool {
    let mixed = |opening: &[u8], closing: &[u8]| {
        memmem::Finder::new(opening)
            .find_iter(xml)
            .any(|start| !is_standalone_object(xml, start, opening, closing))
    };
    let drawing = b"<w:drawing";
    let pict = b"<w:pict";
    let first_drawing = memmem::find(xml, drawing);
    let first_pict = memmem::find(xml, pict);
    first_drawing.is_some_and(|first| {
        let rest = &xml[first + drawing.len()..];
        (first_pict.is_some()
            || memmem::find(rest, drawing).is_some()
            || memmem::find(rest, b"inline").is_some())
            && mixed(drawing, b"</w:drawing>")
    }) || first_pict.is_some_and(|first| {
        let rest = &xml[first + pict.len()..];
        (first_drawing.is_some() || memmem::find(rest, pict).is_some()) && mixed(pict, b"</w:pict>")
    }) || mixed(b"<w:object", b"</w:object>")
}

/// Split runs with mixed field markers, inline objects, or multiple drawings.
/// All existing bytes remain in order; new runs copy the source attributes
/// and run properties. Already separated runs remain borrowed and unchanged.
pub fn normalize(xml: &str) -> quick_xml::Result<Cow<'_, str>> {
    if !xml.contains("w:fldChar") && !may_have_mixed_objects(xml.as_bytes()) {
        return Ok(Cow::Borrowed(xml));
    }
    let mut reader = Reader::from_str(xml);
    let mut depth = 0;
    let mut runs: Vec<Run> = Vec::new();
    let mut insertions = Vec::new();
    loop {
        let start = reader.buffer_position() as usize;
        let event = reader.read_event()?;
        let end = reader.buffer_position() as usize;
        match event {
            Event::Start(element) => {
                if let Some(run) = runs.last_mut() {
                    if depth == run.depth {
                        run.child = Some((start, ChildKind::from_name(element.name().as_ref())));
                    } else if element.local_name().as_ref() == b"inline" {
                        // `wp:inline` directly in the `w:drawing`, or in the
                        // drawing of an `mc:AlternateContent` choice.
                        if let Some((child_start, kind @ ChildKind::Drawing)) = run.child.as_mut() {
                            let alternate = xml[*child_start..].starts_with("<mc:AlternateContent");
                            let at = if alternate { 3 } else { 1 };
                            if depth == run.depth + at {
                                *kind = ChildKind::InlineObject;
                            }
                        }
                    }
                }
                depth += 1;
                if element.name().as_ref() == b"w:r" {
                    runs.push(Run {
                        depth,
                        opening: start..end,
                        properties: None,
                        child: None,
                        children: Vec::new(),
                    });
                }
            }
            Event::Empty(element) => {
                if let Some(run) = runs.last_mut().filter(|run| depth == run.depth) {
                    run.finish_child(start, end, ChildKind::from_name(element.name().as_ref()));
                }
            }
            Event::End(element) => {
                if element.name().as_ref() == b"w:r" {
                    if let Some(run) = runs.pop() {
                        // A floating drawing can share a run with text. If
                        // several drawings share a run, split before the next
                        // drawing so none overwrites the first in the model.
                        let split_inline_objects = run.children.len() > 1
                            && run.children.iter().all(|&(_, kind)| {
                                matches!(
                                    kind,
                                    ChildKind::InlineObject | ChildKind::Text | ChildKind::Drawing
                                )
                            });
                        let mut has_floating_drawing = false;
                        let mut opening = None;
                        for pair in run.children.windows(2) {
                            let previous = pair[0].1;
                            let next = pair[1].1;
                            has_floating_drawing |= previous == ChildKind::Drawing;
                            let split = previous == ChildKind::FieldMarker
                                || next == ChildKind::FieldMarker
                                || (split_inline_objects
                                    && (previous == ChildKind::InlineObject
                                        || next == ChildKind::InlineObject))
                                || (has_floating_drawing && next == ChildKind::Drawing);
                            if !split {
                                continue;
                            }
                            has_floating_drawing = false;
                            let opening = opening.get_or_insert_with(|| {
                                let mut opening = String::from("</w:r>");
                                opening.push_str(&xml[run.opening.clone()]);
                                if let Some(properties) = run.properties.clone() {
                                    opening.push_str(&xml[properties]);
                                }
                                opening
                            });
                            insertions.push((pair[1].0, opening.clone()));
                        }
                    }
                }
                depth -= 1;
                if let Some(run) = runs.last_mut().filter(|run| depth == run.depth) {
                    if let Some((start, kind)) = run.child.take() {
                        run.finish_child(start, end, kind);
                    }
                }
            }
            Event::Eof => break,
            _ => {}
        }
    }
    if insertions.is_empty() {
        return Ok(Cow::Borrowed(xml));
    }
    insertions.sort_by_key(|(offset, _)| *offset);
    let mut result = String::with_capacity(
        xml.len() + insertions.iter().map(|(_, text)| text.len()).sum::<usize>(),
    );
    let mut previous = 0;
    for (offset, text) in insertions {
        result.push_str(&xml[previous..offset]);
        result.push_str(&text);
        previous = offset;
    }
    result.push_str(&xml[previous..]);
    Ok(Cow::Owned(result))
}

#[cfg(test)]
mod tests {
    use crate::{docx_xml::attach_document_xml_ids, BodyElement, DocumentParser};

    #[test]
    fn vml_pictures_keep_their_own_slots_in_mixed_runs() {
        let modern = "<w:drawing><wp:anchor/></w:drawing>";
        let legacy = "<w:pict><v:shape/></w:pict>";
        for (first, second) in [(modern, legacy), (legacy, modern), (legacy, legacy)] {
            let input = format!(
                "<w:r><w:rPr><w:b/></w:rPr>{first}<w:t>Between</w:t>{second}<w:t>After</w:t></w:r>"
            );
            let first_run = format!("<w:r><w:rPr><w:b/></w:rPr>{first}<w:t>Between</w:t></w:r>");
            let second_run = format!("<w:r><w:rPr><w:b/></w:rPr>{second}<w:t>After</w:t></w:r>");
            assert_eq!(super::normalize(&input).unwrap(), first_run + &second_run);
        }
    }

    #[test]
    fn alternate_content_keeps_its_vml_fallback_in_the_same_run() {
        let xml = concat!(
            "<w:r><w:t>Before</w:t><mc:AlternateContent>",
            r#"<mc:Choice Requires="wp14"><w:drawing><wp:anchor/></w:drawing></mc:Choice>"#,
            "<mc:Fallback><w:pict><v:shape/></w:pict></mc:Fallback>",
            "</mc:AlternateContent><w:t>After</w:t></w:r>",
        );
        assert_eq!(super::normalize(xml).unwrap(), xml);
    }

    #[test]
    fn floating_drawings_keep_their_order_across_a_break() {
        let xml = concat!(
            "<w:p><w:r><w:rPr><w:b/></w:rPr>",
            "<w:drawing><wp:anchor/></w:drawing><w:br/>",
            "<w:drawing><wp:anchor/></w:drawing><w:t>After</w:t></w:r></w:p>",
        );
        let expected = concat!(
            "<w:p><w:r><w:rPr><w:b/></w:rPr>",
            "<w:drawing><wp:anchor/></w:drawing><w:br/></w:r>",
            "<w:r><w:rPr><w:b/></w:rPr>",
            "<w:drawing><wp:anchor/></w:drawing><w:t>After</w:t></w:r></w:p>",
        );
        assert_eq!(super::normalize(xml).unwrap(), expected);
    }

    #[test]
    fn mixed_field_runs_keep_text_properties_and_raw_bindings() {
        // Exercise expanded and empty markers with surrounding text.
        let xml = concat!(
            "<w:document xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\"><w:body><w:p>",
            "<w:r w:rsidR=\"00112233\"><w:rPr><w:b/></w:rPr><w:t>A</w:t>",
            "<w:fldChar w:fldCharType=\"begin\"></w:fldChar><w:instrText> NUMPAGES </w:instrText>",
            "<w:fldChar w:fldCharType=\"separate\"/><w:t>old</w:t><w:fldChar w:fldCharType=\"end\"/><w:t>Z</w:t></w:r>",
            "</w:p></w:body></w:document>"
        );
        let parser = DocumentParser::new();
        let (mut document, raw) = parser.parse_document_xml_with_raw_tree(xml).unwrap();
        let raw = raw.unwrap();
        attach_document_xml_ids(&mut document, &raw).unwrap();
        let BodyElement::Paragraph(paragraph) = &document.body.unwrap().elements[0] else {
            panic!("paragraph");
        };
        assert_eq!(
            paragraph
                .runs
                .iter()
                .map(|run| run.text.as_str())
                .collect::<String>(),
            "AZ"
        );
        assert_eq!(
            paragraph
                .runs
                .iter()
                .filter_map(|run| run.field.as_ref())
                .count(),
            1
        );
        assert_eq!(
            paragraph
                .runs
                .iter()
                .find_map(|run| run.field.as_ref())
                .unwrap()
                .cached_text
                .as_deref(),
            Some("old")
        );
        for run in &paragraph.runs {
            let element = raw.element(run.node_id.expect("mapped run")).unwrap();
            assert!(element
                .attributes
                .iter()
                .any(|a| a.name == "w:rsidR" && a.value == "00112233"));
            assert!(run
                .properties
                .as_ref()
                .is_some_and(|properties| properties.bold == Some(true)));
        }
        let saved = raw.to_string().unwrap();
        assert!(matches!(
            super::normalize(&saved).unwrap(),
            std::borrow::Cow::Borrowed(_)
        ));
        let ordinary = xml
            .replace("<w:fldChar", "<w:other")
            .replace("</w:fldChar", "</w:other");
        assert!(matches!(
            super::normalize(&ordinary).unwrap(),
            std::borrow::Cow::Borrowed(_)
        ));
    }
}
