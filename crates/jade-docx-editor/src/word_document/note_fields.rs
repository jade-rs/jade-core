//! Ties a note paragraph's fields to the XML they were read from.
//!
//! A notes part is parsed again for each edit, so its model runs name none of
//! its elements. Written from the model alone, a field in a note became its
//! result as plain text whenever anything in the note was edited.

use std::ops::Range;

use super::{blank_run, WordDocument};
use crate::document::{Run, RunFieldKind};
use crate::docx_xml::{XmlElement, XmlNode, XmlNodeId};
use crate::parser::DocumentParser;

/// A field whose result is runs of text and pictures.
struct SourceField {
    kind: RunFieldKind,
    /// Each run of the result, with its text.
    result: Vec<(XmlNodeId, String)>,
    /// Its `w:fldSimple`.
    container: Option<XmlNodeId>,
    /// The runs of a complex field before its result, and after.
    code: Vec<XmlNodeId>,
    end: Vec<XmlNodeId>,
}

fn elements(element: &XmlElement) -> impl Iterator<Item = &XmlElement> {
    element.children.iter().filter_map(|child| match child {
        XmlNode::Element(child) => Some(child),
        _ => None,
    })
}

fn attribute<'a>(element: &'a XmlElement, name: &str) -> Option<&'a str> {
    element
        .attributes
        .iter()
        .find(|attribute| attribute.name == name)
        .map(|attribute| attribute.value.as_str())
}

fn characters(element: &XmlElement) -> String {
    element
        .children
        .iter()
        .filter_map(|child| match child {
            XmlNode::Text(text) | XmlNode::CData(text) => Some(text.as_str()),
            _ => None,
        })
        .collect()
}

/// The text of a run.
fn run_text(run: &XmlElement) -> String {
    let mut text = String::new();
    for child in elements(run) {
        match child.name.as_str() {
            "w:t" => text.push_str(&characters(child)),
            "w:tab" => text.push('\t'),
            "w:br" => text.push('\n'),
            "w:sym" => text.extend(WordDocument::symbol_char_from_element(child)),
            _ => {}
        }
    }
    text
}

fn simple_field(field: &XmlElement) -> Option<SourceField> {
    let result: Vec<_> = (elements(field).filter(|child| child.name == "w:r"))
        .map(|run| (run.id, run_text(run)))
        .collect();
    Some(SourceField {
        kind: DocumentParser::parse_field_instruction(attribute(field, "w:instr")?)?,
        result,
        container: Some(field.id),
        code: Vec::new(),
        end: Vec::new(),
    })
}

/// The complex field that opens in the first of `runs`, and how many of them
/// it takes. One with a field inside it is left out.
fn complex_field(runs: &[&XmlElement]) -> Option<(SourceField, usize)> {
    let mark = |run: &XmlElement| {
        elements(run)
            .find(|child| child.name == "w:fldChar")
            .and_then(|child| attribute(child, "w:fldCharType"))
            .map(str::to_string)
    };
    if mark(runs.first()?)? != "begin" {
        return None;
    }
    let mut instruction = String::new();
    let mut code = vec![runs[0].id];
    let mut result: Option<Vec<_>> = None;
    for (index, run) in runs.iter().enumerate().skip(1) {
        match (mark(run).as_deref(), &mut result) {
            (Some("separate"), None) => {
                code.push(run.id);
                result = Some(Vec::new());
            }
            (Some("end"), result) => {
                let field = SourceField {
                    kind: DocumentParser::parse_field_instruction(&instruction)?,
                    result: result.take().unwrap_or_default(),
                    container: None,
                    code,
                    end: vec![run.id],
                };
                return Some((field, index + 1));
            }
            (Some(_), _) => return None,
            (None, None) => {
                for child in elements(run).filter(|child| child.name == "w:instrText") {
                    instruction.push_str(&characters(child));
                }
                code.push(run.id);
            }
            (None, Some(result)) => result.push((run.id, run_text(run))),
        }
    }
    None
}

fn source_fields(children: &[XmlNode]) -> Vec<SourceField> {
    let children: Vec<_> = children
        .iter()
        .filter_map(|child| match child {
            XmlNode::Element(child) => Some(child),
            _ => None,
        })
        .collect();
    let mut fields = Vec::new();
    let mut index = 0;
    while let Some(child) = children.get(index) {
        let mut taken = 1;
        if child.name == "w:fldSimple" {
            fields.extend(simple_field(child));
        } else if let Some((field, length)) = complex_field(&children[index..]) {
            fields.push(field);
            taken = length;
        }
        index += taken;
    }
    fields
}

/// The runs of each field in `runs`. One whose first run an edit took begins
/// with a run that continues it.
fn field_groups(runs: &[Run]) -> Vec<Range<usize>> {
    let mut groups: Vec<Range<usize>> = Vec::new();
    for (index, run) in runs.iter().enumerate() {
        let Some(field) = run.field.as_ref().filter(|_| run.node_id.is_none()) else {
            continue;
        };
        match groups.last_mut() {
            Some(group)
                if group.end == index
                    && field.continues
                    && runs[group.start]
                        .field
                        .as_ref()
                        .is_some_and(|first| first.kind == field.kind) =>
            {
                group.end += 1;
            }
            _ => groups.push(index..index + 1),
        }
    }
    groups
}

/// Whether deleting characters makes `text` of `source`.
fn is_left_of(text: impl Iterator<Item = char>, source: &SourceField) -> bool {
    let mut source = source.result.iter().flat_map(|(_, text)| text.chars());
    text.into_iter()
        .all(|character| source.any(|other| other == character))
}

/// Gives each field of `runs` the elements it was read from in `children`,
/// its code's runs included. Without them, its switches are lost and a result
/// in several runs becomes several fields.
pub(super) fn bind_fields(children: &[XmlNode], runs: &mut Vec<Run>) {
    let bound = |id| {
        let mut run = blank_run("");
        run.node_id = Some(id);
        run
    };
    let sources = source_fields(children);
    let groups = field_groups(runs);
    let is_kind = |group: &Range<usize>, kind: &RunFieldKind| {
        runs[group.start]
            .field
            .as_ref()
            .is_some_and(|field| field.kind.base_kind() == kind)
    };
    let mut from = 0;
    let mut pairs = Vec::new();
    for (index, source) in sources.iter().enumerate() {
        // As many fields of the kind as before are the same ones, whatever
        // was typed in them. Otherwise some were deleted, and the text tells.
        let are_all_left = (sources.iter())
            .filter(|other| other.kind == source.kind)
            .count()
            == (groups.iter())
                .filter(|group| is_kind(group, &source.kind))
                .count();
        let found = (from..groups.len()).find(|&index| {
            let group = &groups[index];
            let text = runs[group.clone()]
                .iter()
                .flat_map(|run| run.saved_result().chars());
            is_kind(group, &source.kind) && (are_all_left || is_left_of(text, source))
        });
        if let Some(found) = found {
            from = found + 1;
            pairs.push((index, groups[found].clone()));
        }
    }
    let mut sources: Vec<_> = sources.into_iter().map(Some).collect();
    for (index, group) in pairs.into_iter().rev() {
        let source = sources[index].take().expect("each source is paired once");
        let mut results = source.result.iter();
        for run in &mut runs[group.clone()] {
            let text = run.saved_result();
            let own = (results.clone())
                .position(|(_, result)| result == text)
                .or_else(|| {
                    (results.clone()).position(|(_, result)| {
                        !text.is_empty() && (result.contains(text) || text.contains(&**result))
                    })
                });
            run.node_id = own.and_then(|own| results.nth(own)).map(|(id, _)| *id);
            if let Some(field) = run.field.as_mut() {
                field.source_field_id = source.container;
            }
        }
        // A complex field without a result is its code alone.
        let shown: Vec<_> = (runs[group.clone()].iter())
            .filter(|run| {
                run.node_id.is_some()
                    || source.container.is_some()
                    || !run.text.is_empty()
                    || run.image.is_some()
            })
            .cloned()
            .collect();
        let field = (source.code.into_iter().map(bound))
            .chain(shown)
            .chain(source.end.into_iter().map(bound));
        runs.splice(group, field);
    }
}
