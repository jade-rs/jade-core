//! Keeps a paragraph's bookmarks around the same text when its children are
//! written again.
//!
//! `w:bookmarkStart`, `w:bookmarkEnd` and the other range markers stand
//! between runs. An edit that splits a run (an index entry, a note, a link or
//! a format in the middle of a word) writes the pieces after the markers that
//! followed it, so a bookmark around the word ended after its first piece and
//! every reference to it lost the rest.

use super::table_wrappers::{range_key, RangeKey};
use super::WordDocument;
use crate::document::Run;
use crate::docx_xml::{DocxXmlDocument, XmlElement, XmlNode, XmlNodeId};
use std::collections::{HashMap, HashSet};

/// Markers that bound a range, as (start, end). Comments are not here: the
/// model holds their offsets (`WordDocument::reanchor_comment_markers`).
const RANGES: [(&str, &str); 4] = [
    ("w:bookmarkStart", "w:bookmarkEnd"),
    ("w:permStart", "w:permEnd"),
    ("w:moveFromRangeStart", "w:moveFromRangeEnd"),
    ("w:moveToRangeStart", "w:moveToRangeEnd"),
];

/// Whether `node` starts (`true`) or ends a range.
fn starts_range(node: &XmlNode) -> Option<bool> {
    let XmlNode::Element(element) = node else {
        return None;
    };
    RANGES.iter().find_map(|(start, end)| {
        (element.name == *start)
            .then_some(true)
            .or_else(|| (element.name == *end).then_some(false))
    })
}

fn element_id(node: &XmlNode) -> Option<XmlNodeId> {
    match node {
        XmlNode::Element(element) => Some(element.id),
        _ => None,
    }
}

fn push_text(node: &XmlNode, text: &mut String) {
    let XmlNode::Element(element) = node else {
        return;
    };
    match element.name.as_str() {
        "w:t" | "w:delText" => push_characters(element, text),
        "w:tab" | "w:ptab" => text.push('\t'),
        "w:br" | "w:cr" => text.push('\n'),
        "w:sym" | "w:drawing" | "w:pict" | "w:object" | "mc:AlternateContent" | "m:oMath" => {
            text.push('\u{fffc}');
        }
        // A marker on one side of these does not go to the other.
        "w:footnoteReference" | "w:endnoteReference" => text.push('\u{e000}'),
        "w:commentReference" => text.push('\u{e001}'),
        "w:fldChar" => text.push('\u{e002}'),
        // Properties hold tab stops; an instruction is not text.
        "w:pPr" | "w:rPr" | "w:instrText" | "w:delInstrText" | "w:rt" => {}
        _ => {
            for child in &element.children {
                push_text(child, text);
            }
        }
    }
}

fn push_characters(element: &XmlElement, text: &mut String) {
    for child in &element.children {
        if let XmlNode::Text(characters) = child {
            text.push_str(characters);
        }
    }
}

/// Each marker's offset in the text of `children`, and that text.
fn measure(children: &[XmlNode]) -> (Vec<(XmlNodeId, bool, usize)>, String) {
    let mut text = String::new();
    let mut markers = Vec::new();
    for child in children {
        match (starts_range(child), element_id(child)) {
            (Some(start), Some(id)) => markers.push((id, start, text.len())),
            _ => push_text(child, &mut text),
        }
    }
    (markers, text)
}

/// The text of each `w:r` in `node`, with its offset.
fn measure_runs(
    node: &XmlNode,
    text: &mut String,
    found: &mut HashMap<XmlNodeId, (usize, String)>,
) {
    let XmlNode::Element(element) = node else {
        return;
    };
    if element.name == "w:r"
        || !element
            .children
            .iter()
            .any(|child| element_id(child).is_some())
    {
        let at = text.len();
        push_text(node, text);
        found.insert(element.id, (at, text[at..].to_string()));
    } else {
        for child in &element.children {
            measure_runs(child, text, found);
        }
    }
}

fn runs_in(children: &[XmlNode]) -> HashMap<XmlNodeId, (usize, String)> {
    let mut found = HashMap::new();
    let mut text = String::new();
    for child in children {
        measure_runs(child, &mut text, &mut found);
    }
    found
}

/// The markers inside a link or a tracked change, with their offsets.
fn measure_nested(node: &XmlNode, text: &mut String, found: &mut Vec<(XmlElement, usize)>) {
    let XmlNode::Element(element) = node else {
        return;
    };
    if range_marker_key(element).is_some() {
        found.push((element.clone(), text.len()));
    } else if element.name == "w:r" || !holds_marker(element) {
        push_text(node, text);
    } else {
        for child in &element.children {
            measure_nested(child, text, found);
        }
    }
}

fn holds_marker(element: &XmlElement) -> bool {
    element.children.iter().any(|child| {
        matches!(child, XmlNode::Element(child)
            if child.name != "w:r" && (range_marker_key(child).is_some() || holds_marker(child)))
    })
}

/// Where a paragraph's markers stood before an edit.
pub(super) struct RangeMarkers {
    markers: Vec<(XmlNodeId, bool, usize)>,
    nested: Vec<(XmlElement, usize)>,
    text: String,
    /// Where the element of each run of the edited model stood, and its text.
    runs: Vec<Option<(usize, String)>>,
}

impl RangeMarkers {
    /// `None` for a paragraph without any.
    pub(super) fn before(children: &[XmlNode], runs: &[Run]) -> Option<Self> {
        let mut nested = Vec::new();
        let mut before = String::new();
        for child in children {
            if starts_range(child).is_none() {
                measure_nested(child, &mut before, &mut nested);
            }
        }
        if nested.is_empty() && !children.iter().any(|child| starts_range(child).is_some()) {
            return None;
        }
        let (markers, text) = measure(children);
        let mut elements = runs_in(children);
        Some(Self {
            markers,
            nested,
            text,
            runs: (runs.iter())
                .map(|run| elements.remove(&run.node_id?))
                .collect(),
        })
    }

    /// How much of the text before the edit and of the text after it `now`
    /// has, which has `prefix` and `suffix` in common with what it was. Of
    /// text that repeats these overlap, and only the runs left in it say
    /// which piece went.
    fn around_the_cut(
        &self,
        children: &[XmlNode],
        runs: &[Run],
        now: &str,
        (prefix, suffix): (usize, usize),
    ) -> (usize, usize) {
        if now.len() >= self.text.len() || prefix + suffix <= now.len() {
            return (prefix, suffix);
        }
        let elements = runs_in(children);
        let (mut first, mut last) = (now.len() - suffix, prefix);
        for (old, run) in self.runs.iter().zip(runs) {
            let (Some((from, old)), Some((to, new))) =
                (old, run.node_id.and_then(|id| elements.get(&id)))
            else {
                continue;
            };
            let is_before = from == to && old.starts_with(new.as_str());
            let is_after = from + old.len() + now.len() == to + new.len() + self.text.len()
                && old.ends_with(new.as_str());
            match (is_before, is_after) {
                (true, false) => first = first.max(to + new.len()),
                (false, true) => last = last.min(*to),
                _ => {}
            }
        }
        match first <= last {
            true => (last, now.len() - first),
            false => (prefix, suffix),
        }
    }

    /// Puts the markers that went with the link or the tracked change they
    /// were in at the end of `children`, unless their whole range went.
    fn restore_nested(&self, children: &mut Vec<XmlNode>) -> Vec<(XmlNodeId, bool, usize)> {
        if self.nested.is_empty() {
            return Vec::new();
        }
        let mut left = Vec::new();
        for child in children.iter() {
            range_markers(child, &mut left);
        }
        let left: HashSet<XmlNodeId> = left.into_iter().map(|marker| marker.id).collect();
        let lost: Vec<_> = (self.nested.iter())
            .filter(|(marker, _)| !left.contains(&marker.id))
            .filter_map(|(marker, at)| Some((marker, *at, range_marker_key(marker)?)))
            .collect();
        let mut restored = Vec::new();
        for (marker, at, (kind, start, id)) in &lost {
            let partner = (*kind, !start, id.clone());
            if lost.iter().all(|(_, _, key)| *key != partner) {
                restored.push((marker.id, *start, *at));
                children.push(XmlNode::Element((*marker).clone()));
            }
        }
        restored
    }

    /// Moves a marker the rebuild carried past text back beside the text it
    /// stood beside. One at the edited text itself stays where the rebuild
    /// put it: which side typing goes to is the edit's to say.
    pub(super) fn put_back(&self, children: &mut Vec<XmlNode>, runs: &[Run]) {
        let restored = self.restore_nested(children);
        let (now, text) = measure(children);
        let prefix: usize = self
            .text
            .chars()
            .zip(text.chars())
            .take_while(|(old, new)| old == new)
            .map(|(character, _)| character.len_utf8())
            .sum();
        let suffix: usize = self
            .text
            .chars()
            .rev()
            .zip(text.chars().rev())
            .take_while(|(old, new)| old == new)
            .map(|(character, _)| character.len_utf8())
            .sum();
        let (prefix, suffix) = self.around_the_cut(children, runs, &text, (prefix, suffix));
        let wanted = |old: usize, new: usize| -> Option<usize> {
            let before_edit = (old <= prefix).then_some(old);
            let after_edit = (old + suffix >= self.text.len())
                .then(|| (old + text.len()).checked_sub(self.text.len()))
                .flatten();
            let places = [before_edit, after_edit];
            // Where more than one cut leaves this text, the marker is right
            // at any of them.
            let went = self.text.len().saturating_sub(text.len());
            let is_at_a_cut =
                text.len() <= new + suffix && new <= prefix && (new..=new + went).contains(&old);
            if places.contains(&Some(new)) || is_at_a_cut {
                return None;
            }
            // One in text that went stays at the edit: carried past the text
            // that follows it, it would leave that text out of its range.
            before_edit.or(after_edit).or_else(|| {
                let behind = text.len().saturating_sub(suffix);
                let edit = prefix.min(behind)..=prefix.max(behind);
                (!edit.contains(&new)).then(|| new.clamp(*edit.start(), *edit.end()))
            })
        };
        let moves: Vec<(XmlNodeId, bool, usize)> = now
            .iter()
            .filter_map(|&(id, start, new)| {
                let &(_, _, old) =
                    (self.markers.iter().chain(&restored)).find(|(marker, ..)| *marker == id)?;
                Some((id, start, wanted(old, new)?))
            })
            .collect();
        if moves.is_empty() {
            keep_points(children);
            return;
        }
        let rebuilt = children.clone();
        for (id, start, offset) in moves {
            let Some(from) = children
                .iter()
                .position(|child| element_id(child) == Some(id))
            else {
                continue;
            };
            let marker = children.remove(from);
            let at = place(children, start, offset).unwrap_or(from);
            children.insert(at.min(children.len()), marker);
        }
        keep_points(children);
        // A marker with no place between the children (its text is inside a
        // link) stayed: its range must not end up closed before it opens.
        if !in_order(children) && in_order(&rebuilt) {
            *children = rebuilt;
        }
    }
}

/// The starts of ranges, comments among them, each with what it stood right in
/// front of.
pub(super) struct RangeStarts {
    /// The start, and the element it was in front of with its text.
    starts: Vec<(XmlNodeId, XmlNodeId, String)>,
    /// Every element that was there.
    was: HashSet<XmlNodeId>,
}

impl RangeStarts {
    /// `None` for a paragraph without any that text can go in front of.
    pub(super) fn before(children: &[XmlNode]) -> Option<Self> {
        let is_marker = |node: &XmlNode| matches!(node, XmlNode::Element(element) if range_marker_key(element).is_some());
        let is_start = |node: &XmlNode| {
            matches!(node, XmlNode::Element(element)
                if range_marker_key(element).is_some_and(|(_, start, _)| start))
        };
        let mut starts = Vec::new();
        for (at, child) in children.iter().enumerate().filter(|(_, it)| is_start(it)) {
            let holds_text = |node: &XmlNode| !is_marker(node) && !text_of(node).is_empty();
            let is_comment = matches!(child, XmlNode::Element(element)
                if element.name == "w:commentRangeStart");
            // What is typed at the start of a paragraph is in the bookmark
            // that begins there.
            if !is_comment && !children[..at].iter().any(holds_text) {
                continue;
            }
            // One with nothing in it ends in front of what follows.
            let key = |node: &XmlNode| match node {
                XmlNode::Element(element) => range_marker_key(element),
                _ => None,
            };
            let own = key(child).map(|(kind, _, id)| (kind, false, id));
            let mut markers = children[at + 1..].iter().take_while(|node| is_marker(node));
            if markers.any(|node| key(node) == own) {
                continue;
            }
            let next = children[at + 1..].iter().find(|node| !is_marker(node));
            if let Some((marker, next)) = element_id(child).zip(next) {
                starts.extend(element_id(next).map(|id| (marker, id, text_of(next))));
            }
        }
        if starts.is_empty() {
            return None;
        }
        let mut was = HashSet::new();
        children.iter().for_each(|child| all_ids(child, &mut was));
        Some(Self { starts, was })
    }

    /// Moves each start behind what is new right in front of what it was in
    /// front of. Text written into the run before it stays in front of a
    /// range, and so does text that is a run of its own, as recorded text is.
    pub(super) fn put_back(&self, children: &mut [XmlNode]) {
        for (marker, next, text) in self.starts.iter().rev() {
            let is_marker = |node: &XmlNode| element_id(node) == Some(*marker);
            let Some(from) = children.iter().position(is_marker) else {
                continue;
            };
            let mut last_new = None;
            for (at, child) in children.iter().enumerate().skip(from + 1) {
                let XmlNode::Element(element) = child else {
                    continue;
                };
                if range_marker_key(element).is_some() {
                    continue;
                }
                if let Some(old) = element_in(element, *next) {
                    let now = text_of(&XmlNode::Element(old.clone()));
                    // Less of it is left: what is new here was a part of it.
                    if let Some(to) = last_new.filter(|_| now == *text) {
                        children[from..=to].rotate_left(1);
                    }
                    break;
                }
                let mut ids = HashSet::new();
                all_ids(child, &mut ids);
                if !ids.is_disjoint(&self.was) {
                    break;
                }
                last_new = Some(at);
            }
        }
    }
}

fn text_of(node: &XmlNode) -> String {
    let mut text = String::new();
    push_text(node, &mut text);
    text
}

fn all_ids(node: &XmlNode, ids: &mut HashSet<XmlNodeId>) {
    if let XmlNode::Element(element) = node {
        ids.insert(element.id);
        element
            .children
            .iter()
            .for_each(|child| all_ids(child, ids));
    }
}

fn element_in(element: &XmlElement, id: XmlNodeId) -> Option<&XmlElement> {
    if element.id == id {
        return Some(element);
    }
    element.children.iter().find_map(|child| match child {
        XmlNode::Element(child) => element_in(child, id),
        _ => None,
    })
}

/// A range left around nothing keeps its start before its end.
fn keep_points(children: &mut [XmlNode]) {
    for start in 0..children.len() {
        if starts_range(&children[start]) == Some(true) {
            let end = children[..start].iter().position(|end| {
                starts_range(end) == Some(false) && same_range(&children[start], end)
            });
            if let Some(end) = end {
                children[end..=start].rotate_right(1);
            }
        }
    }
}

/// Whether every range among `children` opens before it closes.
fn in_order(children: &[XmlNode]) -> bool {
    children.iter().enumerate().all(|(index, node)| {
        starts_range(node) != Some(true)
            || !children[..index]
                .iter()
                .any(|end| starts_range(end) == Some(false) && same_range(node, end))
    })
}

fn same_range(start: &XmlNode, end: &XmlNode) -> bool {
    let key = |node: &XmlNode| match node {
        XmlNode::Element(element) => range_key(element).map(|(kind, _, id)| (kind, id)),
        _ => None,
    };
    key(start).is_some() && key(start) == key(end)
}

/// The child index for a marker at text `offset`; `None` inside a child.
fn place(children: &[XmlNode], start: bool, offset: usize) -> Option<usize> {
    // At the paragraph's edge there is no text on that side.
    if offset == 0 && !start {
        let properties =
            |child: &XmlNode| matches!(child, XmlNode::Element(e) if e.name == "w:pPr");
        return Some(children.iter().position(properties).map_or(0, |at| at + 1));
    }
    let mut before = 0usize;
    for (index, child) in children.iter().enumerate() {
        let length = if starts_range(child).is_some() {
            0
        } else {
            let mut text = String::new();
            push_text(child, &mut text);
            text.len()
        };
        if length > 0 {
            if start && before == offset {
                return Some(index);
            }
            before += length;
            if !start && before == offset {
                return Some(index + 1);
            }
        }
        if before > offset {
            return None;
        }
    }
    (start && before == offset).then_some(children.len())
}

pub(crate) const COMMENT: &str = "comment";

/// [`range_key`], for a comment's markers too.
pub(crate) fn range_marker_key(element: &XmlElement) -> Option<RangeKey> {
    let start = match element.name.as_str() {
        "w:commentRangeStart" => true,
        "w:commentRangeEnd" => false,
        _ => return range_key(element),
    };
    let id = (element.attributes.iter()).find(|attribute| attribute.name == "w:id")?;
    Some((COMMENT, start, id.value.clone()))
}

fn range_markers<'a>(node: &'a XmlNode, found: &mut Vec<&'a XmlElement>) {
    if let XmlNode::Element(element) = node {
        if range_marker_key(element).is_some() {
            found.push(element);
        }
        for child in &element.children {
            range_markers(child, found);
        }
    }
}

/// The markers in `deleted` whose other end is not: what is left of their
/// range starts or ends where they were.
pub(crate) fn lone_markers(deleted: &XmlNode) -> Vec<XmlNode> {
    let mut found = Vec::new();
    range_markers(deleted, &mut found);
    let keys: HashSet<RangeKey> = found
        .iter()
        .filter_map(|marker| range_marker_key(marker))
        .collect();
    (found.into_iter())
        .filter(|marker| {
            range_marker_key(marker)
                .is_some_and(|(kind, start, id)| !keys.contains(&(kind, !start, id)))
        })
        .map(|marker| XmlNode::Element(marker.clone()))
        .collect()
}

impl WordDocument {
    /// Moves the markers that stand between paragraphs from `first` to `last`
    /// to the start of the one after them, which is the place they mark. Joining the two
    /// then takes them along; left between the blocks, a range that opened
    /// there would lose the text that joins the paragraph before it.
    pub(crate) fn gather_markers_between(&mut self, first: usize, last: usize) {
        if self.is_note_paragraph_surface(last) {
            let Some((part, mut raw, end)) = self.note_paragraph_xml(last) else {
                return;
            };
            let start = self.note_paragraph_xml_id(first, &raw);
            if start.is_some_and(|start| gather_between(&mut raw, start, end)) {
                if let Ok(xml) = raw.to_string() {
                    self.upsert_xml_part_content(&part, xml);
                }
            }
            return;
        }
        let elements = |index| {
            if self.is_text_box_paragraph_surface(index) {
                self.text_box_paragraph_element_slots(index)
            } else {
                vec![self.paragraph(index).and_then(|it| it.node_id)]
            }
        };
        let copies: Vec<_> = elements(first).into_iter().zip(elements(last)).collect();
        if let Some(raw) = self.raw_document.as_mut() {
            for (start, end) in copies {
                if let (Some(start), Some(end)) = (start, end) {
                    gather_between(raw, start, end);
                }
            }
        }
    }
}

/// Whether there were any to move.
fn gather_between(raw: &mut DocxXmlDocument, first: XmlNodeId, last: XmlNodeId) -> bool {
    let (Some(from), Some(to)) = (raw.path(first), raw.path(last)) else {
        return false;
    };
    let (from, to) = (from.as_slice(), to.as_slice());
    let shared = (from.iter().zip(to)).take_while(|(a, b)| a == b).count();
    let mut parent = raw.root();
    for &position in &from[..shared] {
        let Some(XmlNode::Element(child)) = parent.children.get(position) else {
            return false;
        };
        parent = child;
    }
    let mut found = Vec::new();
    markers_between(
        parent,
        Some(&from[shared..]),
        Some(&to[shared..]),
        &mut found,
    );
    let mut moved = false;
    // From the last, each to the start of its paragraph: they keep their order.
    for (marker, paragraph) in found.into_iter().rev() {
        let Some(paragraph) = paragraph else {
            continue;
        };
        let Some(Ok(marker)) = raw.path(marker).map(|path| raw.remove_node(&path)) else {
            continue;
        };
        if let Some(paragraph) = raw.element_mut(paragraph) {
            let has_properties = matches!(paragraph.children.first(),
                Some(XmlNode::Element(child)) if child.name == "w:pPr");
            paragraph
                .children
                .insert(usize::from(has_properties), marker);
            moved = true;
        }
    }
    moved
}

/// The markers under `element` past the path `from` and before `to` that are
/// in no paragraph or table, each with the paragraph after it.
fn markers_between(
    element: &XmlElement,
    from: Option<&[usize]>,
    to: Option<&[usize]>,
    found: &mut Vec<(XmlNodeId, Option<XmlNodeId>)>,
) {
    let edge = |path: Option<&[usize]>| path.and_then(|path| path.first().copied());
    let start = edge(from).unwrap_or(0);
    let end = edge(to).map_or(element.children.len(), |end| end + 1);
    for (index, child) in element.children[..end.min(element.children.len())]
        .iter()
        .enumerate()
        .skip(start)
    {
        let XmlNode::Element(child) = child else {
            continue;
        };
        match child.name.as_str() {
            "w:p" => {
                for (_, paragraph) in found.iter_mut().filter(|(_, after)| after.is_none()) {
                    *paragraph = Some(child.id);
                }
            }
            "w:tbl" => {}
            _ if range_marker_key(child).is_some() => found.push((child.id, None)),
            _ => {
                let inner = |path: Option<&[usize]>| {
                    path.filter(|path| path.first() == Some(&index))
                        .map(|path| path[1..].to_vec())
                };
                let (from, to) = (inner(from), inner(to));
                markers_between(child, from.as_deref(), to.as_deref(), found);
            }
        }
    }
}
