//! The semantic model assigns one field to a run. WordprocessingML permits
//! field boundaries and inline objects anywhere among a run's children. Split
//! mixed runs before both consumers parse the XML, keeping their IDs aligned.
use std::{borrow::Cow, ops::Range};

use memchr::{memmem, memrchr};
use quick_xml::{
    events::{BytesStart, Event},
    Reader, Writer,
};

mod text_alternates;

const DRAWING_AFFINITY_NS: &[u8] = b"urn:jade:drawing-affinity:v1";
const MC_NS: &[u8] = b"http://schemas.openxmlformats.org/markup-compatibility/2006";

struct Run {
    depth: usize,
    opening: Range<usize>,
    properties: Option<Range<usize>>,
    child: Option<Child>,
    children: Vec<Child>,
}

struct Child {
    start: usize,
    kind: ChildKind,
    adds_text: bool,
    text_start: Option<(usize, bool)>,
}

impl Child {
    fn start(element: &BytesStart, start: usize, content: usize) -> Self {
        let name = element.name();
        let name = name.as_ref();
        let kind = ChildKind::from_name(name);
        let text_start = matches!(name, b"w:t" | b"w:delText").then(|| {
            let preserve = element.attributes().flatten().any(|attr| {
                attr.key.as_ref() == b"xml:space" && attr.value.as_ref() == b"preserve"
            });
            (content, preserve)
        });
        Self {
            start,
            kind,
            adds_text: kind == ChildKind::Text
                && name != b"w:lastRenderedPageBreak"
                && text_start.is_none(),
            text_start,
        }
    }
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
    fn finish_child(&mut self, mut child: Child, end: usize, content_end: usize, xml: &str) {
        if child.kind == ChildKind::Properties {
            self.properties = Some(child.start..end);
        } else {
            if let Some((start, preserve)) = child.text_start {
                let content = &xml[start..content_end.max(start)];
                child.adds_text = if preserve {
                    !content.is_empty()
                } else {
                    !content.trim().is_empty()
                };
            }
            self.children.push(child);
        }
    }
}

/// The generated run may start at the same offset as following text even
/// though its drawing was at the end of its original, authored run.
pub(crate) fn keeps_trailing_floating_drawing(element: &BytesStart) -> bool {
    if memmem::find(element.as_ref(), DRAWING_AFFINITY_NS).is_none() {
        return false;
    }
    let Some(namespace) = element.attributes().flatten().find(|attr| {
        attr.key.as_ref().starts_with(b"xmlns:") && attr.value.as_ref() == DRAWING_AFFINITY_NS
    }) else {
        return false;
    };
    let prefix = &namespace.key.as_ref()[b"xmlns:".len()..];
    element.attributes().flatten().any(|attr| {
        attr.key.as_ref().strip_prefix(prefix) == Some(b":trailing") && attr.value.as_ref() == b"1"
    })
}

fn trailing_drawing_opening(opening: &str) -> quick_xml::Result<String> {
    let Event::Start(source) = Reader::from_str(opening).read_event()? else {
        unreachable!("a source run opening is a start tag");
    };
    let attributes = source.attributes().collect::<Result<Vec<_>, _>>()?;
    let prefix = std::iter::once("jdrawing".to_string())
        .chain((1..).map(|index| format!("jdrawing{index}")))
        .find(|prefix| {
            let declaration = format!("xmlns:{prefix}");
            let qualified = format!("{prefix}:");
            !attributes.iter().any(|attr| {
                attr.key.as_ref() == declaration.as_bytes()
                    || attr.key.as_ref().starts_with(qualified.as_bytes())
            })
        })
        .expect("an unused namespace prefix");
    let decl = format!("xmlns:{prefix}");
    let trailing = format!("{prefix}:trailing");
    let mut run = BytesStart::new("w:r");
    let mut ignorable = Vec::new();
    let mut declares_mc = false;
    for attribute in attributes {
        match attribute.key.as_ref() {
            b"mc:Ignorable" => ignorable.extend_from_slice(&attribute.value),
            key => {
                declares_mc |= key == b"xmlns:mc";
                run.push_attribute(attribute);
            }
        }
    }
    if !declares_mc {
        run.push_attribute((b"xmlns:mc".as_slice(), MC_NS));
    }
    if !ignorable.is_empty() {
        ignorable.push(b' ');
    }
    ignorable.extend_from_slice(prefix.as_bytes());
    run.push_attribute((b"mc:Ignorable".as_slice(), ignorable.as_slice()));
    run.push_attribute((decl.as_bytes(), DRAWING_AFFINITY_NS));
    run.push_attribute((trailing.as_bytes(), b"1".as_slice()));
    let mut writer = Writer::new(Vec::new());
    writer.write_event(Event::Start(run))?;
    Ok(String::from_utf8(writer.into_inner()).expect("a UTF-8 run opening"))
}

fn drawing_cuts(children: &[Child], cuts: &mut Vec<(usize, bool)>) {
    let mut previous: Option<(usize, usize)> = None;
    let mut offset = 0;
    let end = children.iter().filter(|child| child.adds_text).count();
    for (index, child) in children.iter().enumerate() {
        if child.kind == ChildKind::Drawing {
            if let Some((earlier, earlier_offset)) = previous {
                if earlier_offset == offset && offset < end && earlier > 0 {
                    // A group inside the text all follows a split at its
                    // anchor. Keep its first drawing off the preceding run.
                    let start = children[earlier].start;
                    if cuts.last().is_none_or(|&(position, _)| position != start) {
                        cuts.push((start, false));
                    }
                }
                cuts.push((child.start, offset > 0 && offset == end));
            }
            previous = Some((index, offset));
        }
        offset += usize::from(child.adds_text);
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
    match text_alternates::lift(xml)? {
        Cow::Borrowed(xml) => normalize_mixed(xml),
        Cow::Owned(xml) => Ok(match normalize_mixed(&xml)? {
            Cow::Borrowed(_) => Cow::Owned(xml),
            Cow::Owned(mixed) => Cow::Owned(mixed),
        }),
    }
}

fn normalize_mixed(xml: &str) -> quick_xml::Result<Cow<'_, str>> {
    if memmem::find(xml.as_bytes(), b"w:fldChar").is_none()
        && !may_have_mixed_objects(xml.as_bytes())
    {
        return Ok(Cow::Borrowed(xml));
    }
    let mut reader = Reader::from_str(xml);
    let mut depth = 0;
    let mut runs: Vec<Run> = Vec::new();
    // Most runs are siblings. Keep their child buffer for the next run.
    let mut spare_children = Vec::new();
    let mut cuts = Vec::new();
    let mut insertions = Vec::new();
    loop {
        let start = reader.buffer_position() as usize;
        let event = reader.read_event()?;
        let end = reader.buffer_position() as usize;
        match event {
            Event::Start(element) => {
                if let Some(run) = runs.last_mut() {
                    if depth == run.depth {
                        run.child = Some(Child::start(&element, start, end));
                    } else if element.local_name().as_ref() == b"inline" {
                        // `wp:inline` directly in the `w:drawing`, or in the
                        // drawing of an `mc:AlternateContent` choice.
                        if let Some(Child {
                            start,
                            kind: kind @ ChildKind::Drawing,
                            ..
                        }) = run.child.as_mut()
                        {
                            let alternate = xml[*start..].starts_with("<mc:AlternateContent");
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
                        children: std::mem::take(&mut spare_children),
                    });
                }
            }
            Event::Empty(element) => {
                if let Some(run) = runs.last_mut().filter(|run| depth == run.depth) {
                    run.finish_child(Child::start(&element, start, end), end, end, xml);
                }
            }
            Event::End(element) => {
                if element.name().as_ref() == b"w:r" {
                    if let Some(mut run) = runs.pop() {
                        // A floating drawing can share a run with text. If
                        // several drawings share a run, split before the next
                        // drawing so none overwrites the first in the model.
                        let split_inline_objects = run.children.len() > 1
                            && run.children.iter().all(|child| {
                                matches!(
                                    child.kind,
                                    ChildKind::InlineObject | ChildKind::Text | ChildKind::Drawing
                                )
                            });
                        let boundaries =
                            run.children
                                .windows(2)
                                .enumerate()
                                .filter_map(|(index, pair)| {
                                    let previous = pair[0].kind;
                                    let next = pair[1].kind;
                                    (previous == ChildKind::FieldMarker
                                        || next == ChildKind::FieldMarker
                                        || (split_inline_objects
                                            && (previous == ChildKind::InlineObject
                                                || next == ChildKind::InlineObject)))
                                        .then_some(index + 1)
                                });
                        let mut chunk_start = 0;
                        for chunk_end in boundaries.chain([run.children.len()]) {
                            if chunk_start > 0 {
                                cuts.push((run.children[chunk_start].start, false));
                            }
                            drawing_cuts(&run.children[chunk_start..chunk_end], &mut cuts);
                            chunk_start = chunk_end;
                        }
                        let mut opening = None;
                        let mut trailing_opening = None;
                        for (position, trailing) in cuts.drain(..) {
                            let source = &xml[run.opening.clone()];
                            if trailing && trailing_opening.is_none() {
                                let mut tagged = String::from("</w:r>");
                                tagged.push_str(&trailing_drawing_opening(source)?);
                                if let Some(properties) = run.properties.clone() {
                                    tagged.push_str(&xml[properties]);
                                }
                                trailing_opening = Some(tagged);
                            }
                            if let Some(tagged) = trailing_opening.as_ref().filter(|_| trailing) {
                                insertions.push((position, tagged.clone()));
                                continue;
                            }
                            let opening = opening.get_or_insert_with(|| {
                                let mut opening = String::from("</w:r>");
                                opening.push_str(source);
                                if let Some(properties) = run.properties.clone() {
                                    opening.push_str(&xml[properties]);
                                }
                                opening
                            });
                            insertions.push((position, opening.clone()));
                        }
                        run.children.clear();
                        spare_children = run.children;
                    }
                }
                depth -= 1;
                if let Some(run) = runs.last_mut().filter(|run| depth == run.depth) {
                    if let Some(child) = run.child.take() {
                        run.finish_child(child, end, start, xml);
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
                .saved_aside(),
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
