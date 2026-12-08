//! Select the same paragraph run alternative for the semantic reader and XML
//! bindings. Run-level DrawingML/VML alternates still use the drawing reader,
//! which can combine a supported object with its preview.

use super::{is_transparent_run_container, DocxXmlDocument, XmlElement, XmlNode, XmlNodeId};
use std::collections::HashMap;

pub(crate) fn choice_is_supported(
    requires: &str,
    namespace_is_supported: impl Fn(&str) -> bool,
) -> bool {
    let mut prefixes = requires.split_ascii_whitespace();
    prefixes.next().is_some_and(&namespace_is_supported) && prefixes.all(namespace_is_supported)
}

pub(crate) fn supported_namespace(uri: &[u8]) -> bool {
    matches!(
        uri,
        b"http://schemas.openxmlformats.org/wordprocessingml/2006/main"
            | b"http://schemas.microsoft.com/office/word/2010/wordml"
            | b"http://schemas.openxmlformats.org/drawingml/2006/main"
            | b"http://schemas.openxmlformats.org/drawingml/2006/picture"
            | b"http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing"
            | b"http://schemas.microsoft.com/office/word/2010/wordprocessingDrawing"
            | b"http://schemas.microsoft.com/office/word/2010/wordprocessingShape"
            | b"http://schemas.microsoft.com/office/word/2010/wordprocessingGroup"
            | b"http://schemas.microsoft.com/office/drawing/2010/main"
            | b"http://schemas.openxmlformats.org/officeDocument/2006/math"
    )
}

fn choose<'a>(
    element: &'a XmlElement,
    ancestors: impl Iterator<Item = &'a XmlElement> + Clone,
) -> Option<usize> {
    let mut fallback = None;
    for (index, node) in element.children.iter().enumerate() {
        let XmlNode::Element(branch) = node else {
            continue;
        };
        match branch.name.as_str() {
            "mc:Choice" => {
                let requires = branch
                    .attributes
                    .iter()
                    .find(|attr| attr.name == "Requires");
                if requires.is_some_and(|attr| {
                    choice_is_supported(&attr.value, |prefix| {
                        let declaration = format!("xmlns:{prefix}");
                        std::iter::once(branch)
                            .chain(std::iter::once(element))
                            .chain(ancestors.clone())
                            .find_map(|parent| {
                                parent
                                    .attributes
                                    .iter()
                                    .find(|attr| attr.name == declaration)
                            })
                            .is_some_and(|attr| supported_namespace(attr.value.as_bytes()))
                    })
                }) {
                    return Some(index);
                }
            }
            "mc:Fallback" => fallback = Some(index),
            _ => {}
        }
    }
    fallback
}

fn parent(doc: &DocxXmlDocument, id: XmlNodeId) -> Option<XmlNodeId> {
    doc.index.get(&id)?.parent
}

fn indexed_ancestors(
    doc: &DocxXmlDocument,
    id: XmlNodeId,
) -> impl Iterator<Item = &XmlElement> + Clone {
    std::iter::successors(parent(doc, id), |&id| parent(doc, id)).filter_map(|id| doc.element(id))
}

/// The child holding the paragraph runs the reader models. Resolve Requires
/// at the Choice, where names can shadow declarations on the part root.
pub fn selected_run_alternate(doc: &DocxXmlDocument, element: &XmlElement) -> Option<usize> {
    choose(element, indexed_ancestors(doc, element.id))
}

/// Select the editable branches before writing detached paragraph children.
///
/// The raw index still names the paragraph, but cannot resolve detached
/// intermediate elements. Walk those containers as well so a declaration
/// on a hyperlink or a nested choice remains in scope.
pub fn paragraph_run_alternates(
    doc: &DocxXmlDocument,
    children: &[XmlNode],
) -> HashMap<XmlNodeId, XmlNodeId> {
    fn visit<'a>(
        doc: &'a DocxXmlDocument,
        element: &'a XmlElement,
        root: XmlNodeId,
        detached: &mut Vec<&'a XmlElement>,
        branches: &mut HashMap<XmlNodeId, XmlNodeId>,
    ) {
        if element.name == "mc:AlternateContent" {
            let index = choose(
                element,
                detached
                    .iter()
                    .rev()
                    .copied()
                    .chain(indexed_ancestors(doc, root)),
            );
            if let Some(XmlNode::Element(branch)) = index.map(|index| &element.children[index]) {
                branches.insert(element.id, branch.id);
                detached.push(element);
                detached.push(branch);
                for child in &branch.children {
                    if let XmlNode::Element(child) = child {
                        visit(doc, child, root, detached, branches);
                    }
                }
                detached.pop();
                detached.pop();
            }
        } else if is_transparent_run_container(&element.name)
            || matches!(
                element.name.as_str(),
                "w:ins" | "w:del" | "w:moveFrom" | "w:moveTo"
            )
        {
            detached.push(element);
            for child in &element.children {
                if let XmlNode::Element(child) = child {
                    visit(doc, child, root, detached, branches);
                }
            }
            detached.pop();
        }
    }

    let mut branches = HashMap::new();
    let mut detached = Vec::new();
    for child in children {
        if let XmlNode::Element(element) = child {
            visit(doc, element, element.id, &mut detached, &mut branches);
        }
    }
    branches
}
