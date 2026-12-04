//! What a structural table edit must carry over besides the rows and cells
//! the model holds: content controls and custom XML around rows
//! (`w:tbl/w:sdt/w:sdtContent/w:tr`, `w:tbl/w:customXml/w:tr`, ECMA-376
//! Part 1 §17.5.2.30, §17.5.1.5) and around cells (`w:tr/w:sdt/…/w:tc`), and
//! the markers between them (a row bookmark's `w:bookmarkStart`, a comment
//! range, a `w:proofErr`). The model lists rows and cells flat, so the
//! rewrite builds them flat; [`weave_units`] puts each one back in the
//! wrapper it came from and each marker back beside the unit it preceded.
//!
//! A deleted row or cell takes its content with it, but not one end of a
//! bookmark, editing permission or move range whose other end stays: as in
//! Word, the range then starts or ends where the row or cell was, rather than
//! leaving its other end orphaned. A range left with no row or cell between
//! its ends that had one before goes with them.

use std::collections::{HashMap, HashSet};

use super::content_controls::edit::renumber_sdt_ids;
use crate::docx_xml::{DocxXmlDocument, XmlElement, XmlNode, XmlNodeId};

/// A wrapper's element with its content taken out, and where the content
/// goes back: inside its `w:sdtContent` child, or directly inside it.
struct Shell {
    element: XmlElement,
    content_child: Option<usize>,
}

enum Entry<'a> {
    Unit(&'a XmlElement),
    Other(XmlNode),
}

/// What pairs a range's start with its end: the kind of range, whether this
/// is its start, and its `w:id`.
pub(super) type RangeKey = (&'static str, bool, String);

/// The key of a bookmark, editing permission or move range marker. Comment
/// ranges are left to the comment edits.
pub(super) fn range_key(element: &XmlElement) -> Option<RangeKey> {
    let (kind, start) = match element.name.as_str() {
        "w:bookmarkStart" => ("bookmark", true),
        "w:bookmarkEnd" => ("bookmark", false),
        "w:permStart" => ("perm", true),
        "w:permEnd" => ("perm", false),
        "w:moveFromRangeStart" => ("moveFrom", true),
        "w:moveFromRangeEnd" => ("moveFrom", false),
        "w:moveToRangeStart" => ("moveTo", true),
        "w:moveToRangeEnd" => ("moveTo", false),
        _ => return None,
    };
    let id = element
        .attributes
        .iter()
        .find(|attribute| attribute.name == "w:id")?;
    Some((kind, start, id.value.clone()))
}

/// Every range marker under `node`, in document order.
pub(super) fn range_markers<'a>(node: &'a XmlNode, out: &mut Vec<&'a XmlElement>) {
    if let XmlNode::Element(element) = node {
        if range_key(element).is_some() {
            out.push(element);
        }
        for child in &element.children {
            range_markers(child, out);
        }
    }
}

/// The range markers under `node` that sit between rows or cells, outside
/// every cell, and not in a row whose id is not in `surviving_rows`: the
/// ones the rebuilt rows do not hold but the edited table keeps.
pub(super) fn between_unit_markers<'a>(
    node: &'a XmlNode,
    surviving_rows: &HashSet<XmlNodeId>,
    out: &mut Vec<&'a XmlElement>,
) {
    let XmlNode::Element(element) = node else {
        return;
    };
    match element.name.as_str() {
        "w:tc" => {}
        "w:tr" if !surviving_rows.contains(&element.id) => {}
        _ => {
            if range_key(element).is_some() {
                out.push(element);
            }
            for child in &element.children {
                between_unit_markers(child, surviving_rows, out);
            }
        }
    }
}

/// Whether `node` holds a `unit` element, directly or through wrappers.
fn holds_unit(node: &XmlNode, unit: &str) -> bool {
    match node {
        XmlNode::Element(element) if element.name == unit => true,
        XmlNode::Element(element) if is_wrapper(&element.name) => {
            element.children.iter().any(|child| holds_unit(child, unit))
        }
        _ => false,
    }
}

/// The containers the model reads rows and cells through, as the reader's
/// mapping does: content controls, custom XML and tracked revisions.
fn is_wrapper(name: &str) -> bool {
    matches!(
        name,
        "w:sdt" | "w:sdtContent" | "w:customXml" | "w:ins" | "w:del" | "w:moveFrom" | "w:moveTo"
    )
}

/// `element` without what it holds: its properties, and for a content
/// control an empty `w:sdtContent` where the content goes back.
fn open_wrapper(element: &XmlElement) -> Option<(Shell, &[XmlNode])> {
    let named = |child: &XmlNode, name: &str| matches!(child, XmlNode::Element(child) if child.name == name);
    let mut shell = XmlElement {
        id: element.id,
        name: element.name.clone(),
        attributes: element.attributes.clone(),
        children: Vec::new(),
    };
    match element.name.as_str() {
        "w:sdt" => {
            let content_child = element
                .children
                .iter()
                .position(|child| named(child, "w:sdtContent"))?;
            let XmlNode::Element(content) = &element.children[content_child] else {
                return None;
            };
            shell.children = element
                .children
                .iter()
                .enumerate()
                .map(|(index, child)| match child {
                    XmlNode::Element(child) if index == content_child => {
                        XmlNode::Element(XmlElement {
                            id: child.id,
                            name: child.name.clone(),
                            attributes: child.attributes.clone(),
                            children: Vec::new(),
                        })
                    }
                    _ => child.clone(),
                })
                .collect();
            Some((
                Shell {
                    element: shell,
                    content_child: Some(content_child),
                },
                &content.children,
            ))
        }
        // `w:customXmlPr` comes first (ECMA-376 Part 1 §17.5.1.6).
        "w:customXml" => {
            let properties = element
                .children
                .iter()
                .take_while(|child| named(child, "w:customXmlPr"))
                .count();
            shell.children = element.children[..properties].to_vec();
            Some((
                Shell {
                    element: shell,
                    content_child: None,
                },
                &element.children[properties..],
            ))
        }
        // A revision around rows or cells has no properties of its own.
        "w:ins" | "w:del" | "w:moveFrom" | "w:moveTo" => Some((
            Shell {
                element: shell,
                content_child: None,
            },
            &element.children,
        )),
        _ => None,
    }
}

fn flatten<'a>(
    children: &'a [XmlNode],
    skip: &[&str],
    unit: &str,
    chain: &[usize],
    shells: &mut Vec<Shell>,
    entries: &mut Vec<(Vec<usize>, Entry<'a>)>,
) {
    for child in children {
        match child {
            XmlNode::Element(element) if skip.contains(&element.name.as_str()) => {}
            XmlNode::Element(element) if element.name == unit => {
                entries.push((chain.to_vec(), Entry::Unit(element)));
            }
            XmlNode::Element(element) if holds_unit(child, unit) => {
                match open_wrapper(element) {
                    Some((shell, content)) => {
                        shells.push(shell);
                        let mut inner = chain.to_vec();
                        inner.push(shells.len() - 1);
                        flatten(content, &[], unit, &inner, shells, entries);
                    }
                    // A wrapper this rewrite cannot open loses its shell but
                    // keeps what it held.
                    None => flatten(&element.children, &[], unit, chain, shells, entries),
                }
            }
            _ => entries.push((chain.to_vec(), Entry::Other(child.clone()))),
        }
    }
}

fn common_prefix(a: &[usize], b: &[usize]) -> Vec<usize> {
    a.iter()
        .zip(b)
        .take_while(|(a, b)| a == b)
        .map(|(a, _)| *a)
        .collect()
}

fn group(
    entries: &mut std::iter::Peekable<std::vec::IntoIter<(Vec<usize>, XmlNode)>>,
    depth: usize,
    prefix: &[usize],
    shells: &mut [Option<Shell>],
) -> Vec<XmlNode> {
    let mut out = Vec::new();
    while let Some((chain, _)) = entries.peek() {
        if chain.len() < depth || chain[..depth] != *prefix {
            break;
        }
        if chain.len() == depth {
            out.push(entries.next().expect("peeked").1);
            continue;
        }
        let shell_index = chain[depth];
        let mut inner_prefix = prefix.to_vec();
        inner_prefix.push(shell_index);
        let content = group(entries, depth + 1, &inner_prefix, shells);
        // Rows a sort took apart leave the wrapper on the first group only:
        // two copies would give the document one id twice.
        match shells[shell_index].take() {
            Some(Shell {
                mut element,
                content_child,
            }) => {
                match content_child {
                    Some(index) => {
                        if let XmlNode::Element(content_element) = &mut element.children[index] {
                            content_element.children = content;
                        }
                    }
                    None => element.children.extend(content),
                }
                out.push(XmlNode::Element(element));
            }
            None => out.extend(content),
        }
    }
    out
}

/// Split the wrappers shared by the rows on both sides of a table split.
/// The copied shells get new XML ids. Every moved row and its contents keep
/// their original ids, including a wholly moved nested wrapper.
pub(super) fn split_row_wrapper(
    raw: &mut DocxXmlDocument,
    left: &mut XmlElement,
    right_branch: &[usize],
    shared_children: usize,
    next_sdt_id: &mut i64,
) -> Result<XmlElement, String> {
    let at = *right_branch
        .first()
        .ok_or("split row path ended in a wrapper")?;
    if at >= left.children.len() {
        return Err("split row path is outside its wrapper".into());
    }
    let mut tail = left.children.split_off(at);
    if shared_children > 0 {
        let XmlNode::Element(child) = &mut tail[0] else {
            return Err("split row wrapper is unavailable".into());
        };
        let right = split_row_wrapper(
            raw,
            child,
            &right_branch[1..],
            shared_children - 1,
            next_sdt_id,
        )?;
        left.children
            .push(std::mem::replace(&mut tail[0], XmlNode::Element(right)));
    }

    let mut copied_properties = Vec::new();
    for node in &left.children {
        let XmlNode::Element(properties) = node else {
            continue;
        };
        if !matches!(
            (left.name.as_str(), properties.name.as_str()),
            ("w:sdt", "w:sdtPr" | "w:sdtEndPr") | ("w:customXml", "w:customXmlPr")
        ) {
            continue;
        }
        let mut copy = raw.create_element(
            properties.name.clone(),
            properties.attributes.clone(),
            properties.children.clone(),
        );
        if copy.name == "w:sdtPr" {
            renumber_sdt_ids(&mut copy, next_sdt_id);
        }
        copied_properties.push(XmlNode::Element(copy));
    }
    copied_properties.extend(tail);
    Ok(raw.create_element_preserving_child_ids(
        left.name.clone(),
        left.attributes.clone(),
        copied_properties,
    ))
}

/// The children that replace `old_children`' units (`w:tr` or `w:tc`),
/// leaving out the container's own `skip` properties: each
/// of `units` (the old unit's id, if it had one, and its rebuilt element) in
/// order, inside the wrappers its old unit sat in, with the old markers in
/// place. A new unit goes into a wrapper only when the units on both sides
/// of it are in that wrapper. A wrapper whose units are all gone goes too, as
/// Word removes a repeating section with its last row; the markers it held
/// stay. `rescue` gives the markers a deleted unit leaves behind.
pub(super) fn weave_units(
    old_children: &[XmlNode],
    skip: &[&str],
    unit: &str,
    units: Vec<(Option<XmlNodeId>, XmlNode)>,
    rescue: &mut dyn FnMut(&XmlElement) -> Vec<XmlNode>,
) -> Vec<XmlNode> {
    let mut shells = Vec::new();
    let mut entries = Vec::new();
    flatten(old_children, skip, unit, &[], &mut shells, &mut entries);

    let mut seen = HashSet::new();
    let units: Vec<(Option<XmlNodeId>, XmlNode)> = units
        .into_iter()
        .map(|(id, node)| (id.filter(|id| seen.insert(*id)), node))
        .collect();
    let surviving: HashSet<XmlNodeId> = units.iter().filter_map(|(id, _)| *id).collect();

    // Markers travel with the next unit that is still there, each with its
    // place among the old entries: a rescued marker's is its deleted unit's.
    let mut old_units = Vec::new();
    let mut chains: HashMap<XmlNodeId, Vec<usize>> = HashMap::new();
    let mut before: HashMap<XmlNodeId, Vec<Placed>> = HashMap::new();
    let mut pending = Vec::new();
    for (index, (chain, entry)) in entries.into_iter().enumerate() {
        match entry {
            Entry::Other(node) => pending.push((chain, node, Some(index))),
            Entry::Unit(element) if surviving.contains(&element.id) => {
                old_units.push(index);
                chains.insert(element.id, chain);
                before.insert(element.id, std::mem::take(&mut pending));
            }
            Entry::Unit(element) => {
                old_units.push(index);
                pending.extend(
                    rescue(element)
                        .into_iter()
                        .map(|marker| (chain.clone(), marker, Some(index))),
                );
            }
        }
    }

    let anchored: Vec<Option<Vec<usize>>> = units
        .iter()
        .map(|(id, _)| id.and_then(|id| chains.get(&id).cloned()))
        .collect();
    let mut sequence = Vec::new();
    for (index, (id, node)) in units.into_iter().enumerate() {
        let chain = match &anchored[index] {
            Some(chain) => chain.clone(),
            None => {
                let previous = anchored[..index].iter().rev().flatten().next();
                let next = anchored[index + 1..].iter().flatten().next();
                match (previous, next) {
                    (Some(previous), Some(next)) => common_prefix(previous, next),
                    _ => Vec::new(),
                }
            }
        };
        if let Some(markers) = id.and_then(|id| before.remove(&id)) {
            sequence.extend(markers);
        }
        sequence.push((chain, node, None));
    }
    sequence.extend(pending);
    drop_emptied_ranges(&mut sequence, &old_units);

    // A wrapper none of whose units remain is dropped from every chain.
    let alive: HashSet<usize> = sequence
        .iter()
        .filter(|(_, node, _)| matches!(node, XmlNode::Element(element) if element.name == unit))
        .flat_map(|(chain, _, _)| chain.iter().copied())
        .collect();
    let sequence: Vec<(Vec<usize>, XmlNode)> = sequence
        .into_iter()
        .map(|(mut chain, node, _)| {
            chain.retain(|shell| alive.contains(shell));
            (chain, node)
        })
        .collect();
    let mut shells: Vec<Option<Shell>> = shells.into_iter().map(Some).collect();
    group(&mut sequence.into_iter().peekable(), 0, &[], &mut shells)
}

/// A node of the woven sequence: its wrapper chain, the node, and for a
/// marker its place among the old entries.
type Placed = (Vec<usize>, XmlNode, Option<usize>);

/// Drops each range whose start and end now meet with no unit between them
/// although one was between them before: the rows or cells it covered are
/// all deleted, and Word deletes the bookmark with them. A range that was
/// empty to begin with stays.
fn drop_emptied_ranges(sequence: &mut Vec<Placed>, old_units: &[usize]) {
    let mut open: HashMap<(&'static str, String), (usize, usize, usize)> = HashMap::new();
    let mut dropped = HashSet::new();
    let mut units_seen = 0;
    for (position, (_, node, origin)) in sequence.iter().enumerate() {
        let XmlNode::Element(element) = node else {
            continue;
        };
        let Some(origin) = origin else {
            units_seen += 1;
            continue;
        };
        let Some((kind, start, id)) = range_key(element) else {
            continue;
        };
        if start {
            open.insert((kind, id), (position, units_seen, *origin));
            continue;
        }
        let Some((start_position, start_units, start_origin)) = open.remove(&(kind, id)) else {
            continue;
        };
        let (low, high) = (start_origin.min(*origin), start_origin.max(*origin));
        let covered = old_units
            .get(old_units.partition_point(|unit| *unit < low))
            .is_some_and(|unit| *unit <= high);
        if start_units == units_seen && covered {
            dropped.insert(start_position);
            dropped.insert(position);
        }
    }
    if !dropped.is_empty() {
        let mut position = 0;
        sequence.retain(|_| {
            position += 1;
            !dropped.contains(&(position - 1))
        });
    }
}

/// The element with `id` among `children`, looking through wrappers.
pub(super) fn find_unit<'a>(
    children: &'a [XmlNode],
    unit: &str,
    id: XmlNodeId,
) -> Option<&'a XmlElement> {
    children.iter().find_map(|child| match child {
        XmlNode::Element(element) if element.name == unit && element.id == id => Some(element),
        XmlNode::Element(element) if is_wrapper(&element.name) => {
            find_unit(&element.children, unit, id)
        }
        _ => None,
    })
}
