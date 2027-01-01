//! Tracked changes in the stories kept in parts of their own: headers,
//! footers and comments. The editor gives their paragraphs no surface, so
//! these changes are listed from the part's XML and decided in it.

use super::table_property_revisions::{property_change_kind, remove_cells, removes_cell, Nth};
use super::unsurfaced_text_boxes::{
    child_elements, is_change, join_with_next, kind, local, restore_deleted_text, revision_id,
};
use super::*;
use crate::headless_api::{
    numbered_names, revision_name, revision_snapshots, select_revisions, RevisionSelector,
};

/// A tracked change in a header, footer or comment.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StoryRevision {
    /// Names the change among all of the document's: a file can number two
    /// changes of one part alike.
    pub key: String,
    /// Names the change among those of every part: `w:id`s are unique only
    /// within one. `None` for a change without a `w:id`.
    pub id: Option<String>,
    /// `header`, `footer` or `comment`.
    pub story: &'static str,
    /// The kinds of the body's list (`inserted`, `runFormat`, …).
    pub kind: &'static str,
    pub author: Option<String>,
    pub date: Option<String>,
    pub date_utc: Option<String>,
    pub text: String,
    pub paragraph_mark: bool,
}

fn story_revision_id(part: &str, id: &str) -> String {
    format!("{part}#{id}")
}

fn attribute(element: &XmlElement, name: &str) -> Option<String> {
    element
        .attributes
        .iter()
        .find(|attribute| attribute.name.rsplit(':').next() == Some(name))
        .map(|attribute| attribute.value.clone())
}

fn child_named<'a>(element: &'a XmlElement, name: &str) -> Option<&'a XmlElement> {
    child_elements(element).find(|child| local(child) == name)
}

fn is_property_change(element: &XmlElement) -> bool {
    local(element).ends_with("Change")
}

/// Whether `element` holds properties rather than content.
fn is_properties(element: &XmlElement) -> bool {
    matches!(
        local(element),
        "pPr" | "rPr" | "tblPr" | "tblPrEx" | "tblGrid" | "trPr" | "tcPr" | "sectPr"
    )
}

/// What a rejected change of the properties `owner` leaves as it is: they
/// are not among the properties the change records.
fn survives_rejection(owner: &str, child: &XmlElement) -> bool {
    match owner {
        "pPr" => matches!(local(child), "rPr" | "sectPr"),
        "rPr" | "trPr" => is_change(child),
        "tcPr" => matches!(local(child), "cellIns" | "cellDel" | "cellMerge"),
        "sectPr" => matches!(local(child), "headerReference" | "footerReference"),
        _ => false,
    }
}

fn collect_text(element: &XmlElement, text: &mut String) {
    match local(element) {
        "t" | "delText" => {
            for node in &element.children {
                if let XmlNode::Text(value) = node {
                    text.push_str(value);
                }
            }
        }
        "tab" => text.push('\t'),
        "br" | "cr" => text.push('\n'),
        "pPr" | "rPr" | "Fallback" => {}
        _ => child_elements(element).for_each(|child| collect_text(child, text)),
    }
}

/// A tracked change of a part.
struct PartChange {
    /// Its element, and the one in the copy of its text box.
    nodes: Vec<XmlNodeId>,
    id: Option<String>,
    kind: &'static str,
    author: Option<String>,
    date: Option<String>,
    date_utc: Option<String>,
    text: String,
    paragraph_mark: bool,
}

impl PartChange {
    fn is_like(&self, other: &Self) -> bool {
        self.kind == other.kind
            && self.id == other.id
            && self.paragraph_mark == other.paragraph_mark
    }
}

/// The tracked changes under `root`, in document order.
fn part_changes(root: &XmlElement) -> Vec<PartChange> {
    let mut changes = Vec::new();
    list_changes(root, None, &mut changes);
    changes
}

/// The keys of `changes`, all those of the part `path`; see
/// [`crate::headless_api::revision_keys`].
fn part_change_keys(path: &str, changes: &[PartChange]) -> Vec<String> {
    let names: Vec<_> = changes
        .iter()
        .map(|change| (change.kind, change.paragraph_mark, change.id.as_deref()))
        .collect();
    numbered_names(&names)
        .into_iter()
        .zip(names)
        .map(|(number, (kind, mark, id))| {
            story_revision_id(path, &revision_name(kind, mark, &number, id))
        })
        .collect()
}

fn list_changes(element: &XmlElement, within: Option<&str>, changes: &mut Vec<PartChange>) {
    let first = changes.len();
    let push = |changes: &mut Vec<PartChange>, change: &XmlElement, kind, text, paragraph_mark| {
        changes.push(PartChange {
            nodes: vec![change.id],
            id: revision_id(change),
            kind,
            author: attribute(change, "author"),
            date: attribute(change, "date"),
            date_utc: attribute(change, "dateUtc"),
            text,
            paragraph_mark,
        });
    };
    let text_of = |element: &XmlElement| {
        let mut text = String::new();
        collect_text(element, &mut text);
        text
    };
    // A paragraph in a content control goes with its text and its
    // mark. Its mark comes last: decided before the text, it would
    // leave the paragraph behind, empty.
    let mark_last = within == Some("sdtContent") && local(element) == "p";
    let mut children: Vec<_> = child_elements(element).collect();
    children.sort_by_key(|child| mark_last && local(child) == "pPr");
    for child in children {
        if let Some(kind) = property_change_kind(local(element), local(child)) {
            push(changes, child, kind, String::new(), false);
            continue;
        }
        match (within, local(element), local(child)) {
            // The DrawingML box was listed; this copy is the same one.
            (_, _, "Fallback") if child_named(element, "Choice").is_some() => {
                let mut copies = Vec::new();
                list_changes(child, Some(local(element)), &mut copies);
                for copy in copies {
                    let original = changes[first..]
                        .iter_mut()
                        .find(|change| change.nodes.len() == 1 && change.is_like(&copy));
                    if let Some(original) = original {
                        original.nodes.extend(copy.nodes);
                    }
                }
                continue;
            }
            (_, "trPr", "ins") => push(changes, child, "insertedRow", String::new(), false),
            (_, "trPr", "del") => push(changes, child, "deletedRow", String::new(), false),
            (Some("pPr"), "rPr", "ins") => push(changes, child, "inserted", "¶".into(), true),
            (Some("pPr"), "rPr", "del") => push(changes, child, "deleted", "¶".into(), true),
            (Some("pPr"), "rPr", "moveFrom") => push(changes, child, "movedFrom", "¶".into(), true),
            (Some("pPr"), "rPr", "moveTo") => push(changes, child, "movedTo", "¶".into(), true),
            (Some("pPr"), "rPr", "rPrChange") => {
                push(changes, child, "runFormat", "¶".into(), true)
            }
            (_, _, "ins") => push(changes, child, "inserted", text_of(child), false),
            (_, _, "del") => push(changes, child, "deleted", text_of(child), false),
            (_, _, "moveFrom") => push(changes, child, "movedFrom", text_of(child), false),
            (_, _, "moveTo") => push(changes, child, "movedTo", text_of(child), false),
            (_, _, "p" | "r") => {
                let (properties, change, kind) = if local(child) == "p" {
                    ("pPr", "pPrChange", "paragraphFormat")
                } else {
                    ("rPr", "rPrChange", "runFormat")
                };
                if let Some(change) = child_named(child, properties)
                    .and_then(|properties| child_named(properties, change))
                {
                    push(changes, change, kind, text_of(child), false);
                }
            }
            _ => {}
        }
        if !is_property_change(child) {
            list_changes(child, Some(local(element)), changes);
        }
    }
}

/// A place in the lines a header's or footer's editor shows: of a line's
/// three segments, and the offset there.
#[derive(Clone, Copy)]
pub(crate) struct StoryLinePosition {
    pub(crate) line: usize,
    pub(crate) segment: usize,
    pub(crate) offset: usize,
}

/// Text of a paragraph, from `start` of what the editor shows of it, that is
/// at `at` in a segment.
struct LinePiece {
    node: XmlNodeId,
    start: usize,
    len: usize,
    at: usize,
}

type LineSegments = [Vec<LinePiece>; 3];

/// Which text is where in the lines `extract_text_lines_from_body` makes of
/// `blocks`, the empty paragraphs included.
fn story_lines(blocks: &[BodyElement]) -> Vec<LineSegments> {
    let mut lines = Vec::new();
    for block in blocks {
        match block {
            BodyElement::Paragraph(paragraph) => lines.push(paragraph_segments(paragraph)),
            BodyElement::Table(table) => lines.extend(table.rows.iter().filter_map(|row| {
                let mut line = LineSegments::default();
                let cells = row.cells.len();
                for (index, cell) in row.cells.iter().enumerate() {
                    let segment = match index {
                        0 => 0,
                        1 if cells > 2 => 1,
                        _ => 2,
                    };
                    append_block_texts(&cell.blocks, &mut line[segment]);
                }
                line.iter()
                    .any(|segment| !segment.is_empty())
                    .then_some(line)
            })),
            BodyElement::Math(_) => {}
        }
    }
    lines
}

fn paragraph_segments(paragraph: &Paragraph) -> LineSegments {
    let (Some(node), Some(text)) = (
        paragraph.node_id,
        WordDocument::hf_shown_paragraph_text(paragraph),
    ) else {
        return LineSegments::default();
    };
    let mut start = 0;
    let mut parts = text.splitn(3, '\t').map(|part| {
        let piece = LinePiece {
            node,
            start,
            len: part.len(),
            at: 0,
        };
        start += part.len() + 1;
        vec![piece]
    });
    if !text.contains('\t') {
        // The alignment says which of the segments has the text.
        return std::array::from_fn(|_| {
            vec![LinePiece {
                node,
                start: 0,
                len: text.len(),
                at: 0,
            }]
        });
    }
    std::array::from_fn(|_| parts.next().unwrap_or_default())
}

/// Adds the texts of a cell to `segment`, with a space between two.
fn append_block_texts(blocks: &[BodyElement], segment: &mut Vec<LinePiece>) {
    for block in blocks {
        match block {
            BodyElement::Paragraph(paragraph) => {
                let mut parts = paragraph_segments(paragraph);
                let one = WordDocument::hf_shown_paragraph_text(paragraph)
                    .is_some_and(|text| !text.contains('\t'));
                let parts = if one { &mut parts[..1] } else { &mut parts[..] };
                for mut piece in parts.iter_mut().flat_map(std::mem::take) {
                    if piece.len > 0 {
                        piece.at = segment.last().map_or(0, |last| last.at + last.len + 1);
                        segment.push(piece);
                    }
                }
            }
            BodyElement::Table(table) => {
                for cell in table.rows.iter().flat_map(|row| &row.cells) {
                    append_block_texts(&cell.blocks, segment);
                }
            }
            BodyElement::Math(_) => {}
        }
    }
}

/// A decision on the changes of one part.
struct PartDecision<'a> {
    part: &'a str,
    decision: RevisionDecision,
    kind_filter: Option<&'a RevisionKind>,
    id_filter: Option<RevisionIdFilter<'a>>,
    /// The elements of the changes `id_filter` names by their keys.
    keyed: HashSet<XmlNodeId>,
    decided: usize,
    /// The paragraphs whose mark the decision deletes, in document order.
    joins: Vec<XmlNodeId>,
}

impl PartDecision<'_> {
    fn takes(&self, change: &XmlElement) -> bool {
        let kind = match local(change) {
            "cellIns" => Some(RevisionKind::Inserted),
            "cellDel" => Some(RevisionKind::Deleted),
            change => kind(change),
        };
        self.kind_filter
            .is_none_or(|wanted| kind.as_ref() == Some(wanted))
            && self.id_filter.is_none_or(|filter| {
                self.keyed.contains(&change.id)
                    || revision_id(change)
                        .is_some_and(|id| filter.matches(Some(&story_revision_id(self.part, &id))))
            })
    }

    fn removes(&self, change: &XmlElement) -> bool {
        kind(local(change)).is_some_and(|kind| self.decision.removes(&kind))
    }

    /// `nodes` of a story, block or run content, with the changes decided.
    fn content(&mut self, nodes: Vec<XmlNode>) -> Vec<XmlNode> {
        let mut out = Vec::with_capacity(nodes.len());
        for node in nodes {
            let XmlNode::Element(mut element) = node else {
                out.push(node);
                continue;
            };
            if is_properties(&element) {
                out.push(XmlNode::Element(self.properties(element)));
                continue;
            }
            if is_change(&element) {
                let taken = self.takes(&element);
                self.decided += usize::from(taken);
                if taken && self.removes(&element) {
                    continue;
                }
                element.children = self.content(std::mem::take(&mut element.children));
                if !taken {
                    out.push(XmlNode::Element(element));
                    continue;
                }
                if matches!(local(&element), "del" | "moveFrom") {
                    restore_deleted_text(&mut element.children);
                }
                out.extend(element.children);
                continue;
            }
            match local(&element) {
                "p" => {
                    let deletes_mark = child_named(&element, "pPr")
                        .and_then(|properties| child_named(properties, "rPr"))
                        .is_some_and(|mark| {
                            child_elements(mark).any(|change| {
                                is_change(change) && self.takes(change) && self.removes(change)
                            })
                        });
                    if deletes_mark {
                        self.joins.push(element.id);
                    }
                }
                "tr" => {
                    let removed = child_named(&element, "trPr").and_then(|properties| {
                        child_elements(properties).find(|change| {
                            is_change(change) && self.takes(change) && self.removes(change)
                        })
                    });
                    if removed.is_some() {
                        self.decided += 1;
                        continue;
                    }
                }
                _ => {}
            }
            if local(&element) == "tbl" {
                let removed: HashSet<XmlNodeId> = child_elements(&element)
                    .filter(|row| local(row) == "tr")
                    .flat_map(child_elements)
                    .filter(|cell| {
                        child_named(cell, "tcPr").is_some_and(|properties| {
                            child_elements(properties).any(|change| {
                                removes_cell(self.decision, local(change)) && self.takes(change)
                            })
                        })
                    })
                    .map(|cell| cell.id)
                    .collect();
                self.decided += removed.len();
                if !removed.is_empty() && !remove_cells(&mut element, &removed) {
                    continue;
                }
            }
            let had_content = child_elements(&element).next().is_some();
            element.children = self.content(std::mem::take(&mut element.children));
            // A table goes with its last row and a hyperlink with its last run.
            let emptied = match local(&element) {
                "tbl" => child_named(&element, "tr").is_none(),
                "hyperlink" => had_content && child_elements(&element).next().is_none(),
                _ => false,
            };
            if !emptied {
                out.push(XmlNode::Element(element));
            }
        }
        out
    }

    fn properties(&mut self, mut element: XmlElement) -> XmlElement {
        let change = child_elements(&element)
            .find(|child| is_property_change(child) && self.takes(child))
            .cloned();
        if let Some(change) = change {
            self.decided += 1;
            if self.decision == RevisionDecision::Reject {
                let owner = local(&element).to_owned();
                let previous = child_named(&change, &owner)
                    .map(|previous| previous.children.clone())
                    .unwrap_or_default();
                let kept = std::mem::take(&mut element.children)
                    .into_iter()
                    .filter(|node| {
                        matches!(node, XmlNode::Element(child) if survives_rejection(&owner, child))
                    });
                // The changes of a mark and a section's references come first
                // in their properties; what other properties keep comes last.
                element.children = if matches!(owner.as_str(), "rPr" | "sectPr") {
                    kept.chain(previous).collect()
                } else {
                    previous.into_iter().chain(kept).collect()
                };
            }
            element
                .children
                .retain(|node| !matches!(node, XmlNode::Element(child) if child.id == change.id));
        }
        for node in std::mem::take(&mut element.children) {
            match node {
                XmlNode::Element(change)
                    if (is_change(&change)
                        || matches!(local(&change), "cellIns" | "cellDel" | "cellMerge"))
                        && self.takes(&change) =>
                {
                    self.decided += 1;
                }
                XmlNode::Element(mut numbering) if local(&numbering) == "numPr" => {
                    let change = child_elements(&numbering)
                        .find(|child| is_change(child) && self.takes(child))
                        .map(|change| change.id);
                    self.decided += usize::from(change.is_some());
                    // Rejected, the paragraph has no numbering of its own.
                    if change.is_none() || self.decision == RevisionDecision::Accept {
                        numbering.children.retain(|node| {
                            !matches!(node, XmlNode::Element(child) if Some(child.id) == change)
                        });
                        element.children.push(XmlNode::Element(numbering));
                    }
                }
                XmlNode::Element(mark) if local(&mark) == "rPr" => element
                    .children
                    .push(XmlNode::Element(self.properties(mark))),
                node => element.children.push(node),
            }
        }
        element
    }
}

/// Takes out a paragraph that a decision left without content or mark in a
/// content control, and the control with its last one.
fn remove_emptied_from_control(xml: &mut DocxXmlDocument, paragraph: XmlNodeId) {
    if !xml.element(paragraph).is_some_and(is_emptied_paragraph) {
        return;
    }
    if let Some(place) = control_paragraph(xml, paragraph) {
        let path = xml.path(place.emptied_control.unwrap_or(paragraph));
        if let Some(path) = path {
            let _ = xml.remove_node(&path);
        }
    }
}

pub(super) fn holds_move(element: &XmlElement) -> bool {
    matches!(local(element), "moveFrom" | "moveTo") || child_elements(element).any(holds_move)
}

fn remove_move_ranges(element: &mut XmlElement) {
    element.children.retain_mut(|node| {
        let XmlNode::Element(child) = node else {
            return true;
        };
        remove_move_ranges(child);
        !matches!(
            local(child),
            "moveFromRangeStart" | "moveFromRangeEnd" | "moveToRangeStart" | "moveToRangeEnd"
        )
    });
}

/// Takes out the main story's move range markers whose other half has another
/// id. A whole range that holds no move was so in the file, and stays.
pub(super) fn remove_unpaired_move_ranges(raw: &mut DocxXmlDocument) {
    type Marker = (XmlNodeId, &'static str, Option<String>);
    fn collect(element: &XmlElement, markers: &mut Vec<Marker>) {
        for child in child_elements(element) {
            let side = match local(child) {
                "moveFromRangeStart" => "from start",
                "moveFromRangeEnd" => "from end",
                "moveToRangeStart" => "to start",
                "moveToRangeEnd" => "to end",
                _ => {
                    collect(child, markers);
                    continue;
                }
            };
            markers.push((child.id, side, revision_id(child)));
        }
    }
    let mut markers = Vec::new();
    collect(raw.root(), &mut markers);
    let paired = |(marker, side, id): &Marker| {
        let whole = |(_, other, other_id): &Marker| {
            other != side && other[..3] == side[..3] && other_id == id
        };
        markers
            .iter()
            .any(|other| other.0 != *marker && whole(other))
    };
    let unpaired = markers.iter().filter(|marker| !paired(marker));
    for (marker, ..) in unpaired {
        if let Some(path) = raw.path(*marker) {
            let _ = raw.remove_node(&path);
        }
    }
}

/// The `w14:paraId` of the last paragraph of each comment, by the comment's
/// id: `commentsExtended.xml` names a thread by it.
fn thread_paragraphs(root: &XmlElement) -> Vec<(XmlNodeId, XmlAttribute)> {
    child_elements(root)
        .filter_map(|comment| {
            let last = child_elements(comment)
                .filter(|child| local(child) == "p")
                .last()?;
            let id = last
                .attributes
                .iter()
                .find(|attribute| attribute.name.rsplit(':').next() == Some("paraId"))?;
            Some((comment.id, id.clone()))
        })
        .collect()
}

impl WordDocument {
    /// The header, footer and comment parts, each with its story's name.
    fn unsurfaced_story_parts(&self) -> Vec<(&'static str, String)> {
        let Some(part) = self.document_part.as_ref() else {
            return Vec::new();
        };
        let mut stories: Vec<(&'static str, String)> = Vec::new();
        for relationship in &part.relationships {
            let story = match relationship.r#type.rsplit('/').next() {
                Some("header") => "header",
                Some("footer") => "footer",
                Some("comments") => "comment",
                _ => continue,
            };
            if relationship.target_mode.as_deref() == Some("External") {
                continue;
            }
            let path = Self::resolve_target_path(&part.path, &relationship.target);
            if !self.removed_parts.contains(&path) && !stories.iter().any(|(_, seen)| seen == &path)
            {
                stories.push((story, path));
            }
        }
        stories
    }

    /// The XML of a story part that may hold a tracked change.
    fn changed_story_xml(&self, path: &str) -> Option<DocxXmlDocument> {
        let content = self.read_xml_part_content(path)?;
        [
            "ins ",
            "del ",
            "moveFrom",
            "moveTo",
            "Change ",
            "cellIns",
            "cellDel",
            "cellMerge",
        ]
        .iter()
        .any(|mark| content.contains(mark))
        .then(|| DocxXmlDocument::parse(&content).ok())?
    }

    /// The tracked changes of the headers, footers and comments, part by
    /// part in document order. The body, note and text box ones are listed
    /// with the paragraphs they are in.
    pub fn story_revisions(&self) -> Vec<StoryRevision> {
        let mut revisions = Vec::new();
        for (story, path) in self.unsurfaced_story_parts() {
            let Some(xml) = self.changed_story_xml(&path) else {
                continue;
            };
            let changes = part_changes(xml.root());
            let keys = part_change_keys(&path, &changes);
            revisions.extend(
                changes
                    .into_iter()
                    .zip(keys)
                    .map(|(change, key)| StoryRevision {
                        key,
                        id: change.id.map(|id| story_revision_id(&path, &id)),
                        story,
                        kind: change.kind,
                        author: change.author,
                        date: change.date,
                        date_utc: change.date_utc,
                        text: change.text,
                        paragraph_mark: change.paragraph_mark,
                    }),
            );
        }
        revisions
    }

    /// The changes of a header or footer that `range` overlaps, or for a
    /// caret the one it is in or behind, by the keys [`Self::story_revisions`]
    /// gives them. The range is in what the story's editor shows; `selector`
    /// can narrow it by kind and author.
    // Only the view asks, which the crate without one leaves out.
    #[allow(dead_code)]
    pub(crate) fn hf_revision_keys_in(
        &self,
        role: HeaderFooterRole,
        variant: HeaderFooterVariant,
        range: [StoryLinePosition; 2],
        selector: &RevisionSelector,
    ) -> Vec<String> {
        let keys = || {
            let reference = self.active_hf_reference(role, variant)?;
            let path = self.hf_part_path_for_reference(&reference)?;
            let story = self.open_hf_story(&path).ok()?;
            let positions = range.map(|position| story.position_in_lines(position));
            let (start, end) = SelectionRange::new(positions[0]?, positions[1]?).normalized();
            let selector = RevisionSelector {
                range: Some((start, end)),
                ..selector.clone()
            };
            let listed = revision_snapshots(&story);
            let taken: HashSet<*const _> = select_revisions(&listed, &selector)
                .into_iter()
                .map(std::ptr::from_ref)
                .collect();
            let changes = part_changes(story.raw_document.as_ref()?.root());
            let keys = part_change_keys(&path, &changes);
            let mut nth = Nth::default();
            let mut named = Vec::new();
            for revision in &listed {
                let nth = nth.of((&revision.kind, revision.paragraph_mark, &revision.id));
                if !taken.contains(&std::ptr::from_ref(revision)) {
                    continue;
                }
                // Text with one change can be in several elements.
                let elements = story.change_elements(revision);
                if elements.is_empty() {
                    let alike = |change: &&PartChange| {
                        change.kind == revision.kind
                            && change.paragraph_mark == revision.paragraph_mark
                            && change.id == revision.id
                    };
                    named.extend(changes.iter().filter(alike).nth(nth).and_then(|found| {
                        changes
                            .iter()
                            .position(|change| std::ptr::eq(change, found))
                    }));
                } else {
                    named.extend(changes.iter().enumerate().filter_map(|(at, change)| {
                        (change.nodes.iter().any(|node| elements.contains(node))).then_some(at)
                    }));
                }
            }
            named.sort_unstable();
            named.dedup();
            Some(named.into_iter().map(|at| keys[at].clone()).collect())
        };
        keys().unwrap_or_default()
    }

    /// The elements of the inserted, deleted or moved text `revision` lists.
    fn change_elements(&self, revision: &HeadlessRevisionSnapshot) -> Vec<XmlNodeId> {
        let Some(paragraph) = self.paragraph(revision.paragraph) else {
            return Vec::new();
        };
        if revision.paragraph_mark {
            return Vec::new();
        }
        let mut end = 0;
        let mut elements = Vec::new();
        for run in &paragraph.runs {
            let start = end;
            end += run.text.len();
            let changed = run.revision.as_ref().is_some_and(|mark| {
                revision_kind_name(&mark.kind) == revision.kind
                    && mark.author == revision.author
                    && mark.date == revision.date
            });
            if changed && revision.start_offset <= start && end <= revision.end_offset {
                elements.extend(run.node_id.and_then(|id| self.change_around(id, revision)));
            }
        }
        elements
    }

    fn change_around(
        &self,
        run: XmlNodeId,
        revision: &HeadlessRevisionSnapshot,
    ) -> Option<XmlNodeId> {
        let raw = self.raw_document.as_ref()?;
        std::iter::successors(raw.parent_id(run), |&id| raw.parent_id(id))
            .filter_map(|id| raw.element(id))
            .take_while(|element| local(element) != "p")
            .find(|element| {
                kind(local(element)).is_some_and(|kind| revision_kind_name(&kind) == revision.kind)
            })
            .map(|element| element.id)
    }

    /// Where in this story, opened as a document, a place in its editor's
    /// lines is.
    fn position_in_lines(&self, position: StoryLinePosition) -> Option<TextPosition> {
        let body = self.document.as_deref()?.body.as_ref()?;
        let segment = story_lines(&body.elements)
            .into_iter()
            .nth(position.line)?
            .into_iter()
            .nth(position.segment)?;
        let piece = segment
            .iter()
            .find(|piece| position.offset <= piece.at + piece.len)?;
        let offset = piece.start + position.offset.checked_sub(piece.at)?;
        let paragraph = (0..self.paragraph_count())
            .find(|&index| self.paragraph(index).and_then(|it| it.node_id) == Some(piece.node))?;
        let (mut shown, mut model) = (0, 0);
        for run in &self.paragraph(paragraph)?.runs {
            let text = match run.field {
                Some(_) => Self::hf_field_edit_run_text(run)?.len(),
                None => run.text.len(),
            };
            if offset <= shown + text {
                // A field is one unit, in front of it or behind it.
                model += match run.field {
                    Some(_) if offset == shown + text => run.text.len(),
                    Some(_) => 0,
                    None => offset - shown,
                };
                break;
            }
            shown += text;
            model += run.text.len();
        }
        Some(TextPosition::new(paragraph, model))
    }

    /// Decides the changes of the headers, footers and comments: all of
    /// them, those of a kind, or those [`Self::story_revisions`] lists under
    /// the ids or keys given. Returns how many changes it took.
    pub(super) fn decide_story_part_changes(
        &mut self,
        decision: RevisionDecision,
        kind_filter: Option<&RevisionKind>,
        id_filter: Option<RevisionIdFilter<'_>>,
    ) -> Result<usize, String> {
        let mut total = 0;
        for (story, path) in self.unsurfaced_story_parts() {
            let names_part = |id: &str| {
                id.strip_prefix(path.as_str())
                    .is_some_and(|rest| rest.starts_with('#'))
            };
            let named = match id_filter {
                None => true,
                Some(RevisionIdFilter::One(id)) => names_part(id),
                Some(RevisionIdFilter::Set(ids)) => ids.iter().any(|id| names_part(id)),
            };
            if !named {
                continue;
            }
            let Some(mut xml) = self.changed_story_xml(&path) else {
                continue;
            };
            let keyed = id_filter.map_or_else(HashSet::new, |filter| {
                let changes = part_changes(xml.root());
                let keys = part_change_keys(&path, &changes);
                (changes.into_iter().zip(keys))
                    .filter(|(_, key)| filter.matches(Some(key)))
                    .flat_map(|(change, _)| change.nodes)
                    .collect()
            });
            let mut decided = PartDecision {
                part: &path,
                decision,
                kind_filter,
                id_filter,
                keyed,
                decided: 0,
                joins: Vec::new(),
            };
            let threads = thread_paragraphs(xml.root());
            let root_id = xml.root().id;
            let root = xml.element_mut(root_id).ok_or("the story has no root")?;
            root.children = decided.content(std::mem::take(&mut root.children));
            if decided.decided == 0 {
                continue;
            }
            if !holds_move(root) {
                remove_move_ranges(root);
            }
            xml.rebuild_index();
            for paragraph in decided.joins.iter().rev() {
                join_with_next(&mut xml, *paragraph)?;
                remove_emptied_from_control(&mut xml, *paragraph);
            }
            if story == "comment" {
                for (comment, para_id) in threads {
                    if let Some(XmlNode::Element(last)) =
                        xml.element_mut(comment).and_then(|comment| {
                            comment
                                .children
                                .iter_mut()
                                .rev()
                                .find(|node| matches!(node, XmlNode::Element(p) if local(p) == "p"))
                        })
                    {
                        last.attributes
                            .retain(|attribute| attribute.name != para_id.name);
                        last.attributes.insert(0, para_id);
                    }
                }
            }
            let content = xml.to_string().map_err(|error| error.to_string())?;
            let loaded = self.parts.contains_key(&path);
            self.upsert_xml_part_content(&path, content);
            match story {
                "comment" => self.refresh_comment_texts(&path)?,
                "header" if loaded => self.refresh_story(
                    HeaderFooterRole::Header,
                    HeaderFooterVariant::Default,
                    &path,
                )?,
                "footer" if loaded => self.refresh_story(
                    HeaderFooterRole::Footer,
                    HeaderFooterVariant::Default,
                    &path,
                )?,
                _ => {}
            }
            total += decided.decided;
        }
        Ok(total)
    }

    /// Reads the comments' texts again after their part changed.
    fn refresh_comment_texts(&mut self, path: &str) -> Result<(), String> {
        let Some(content) = self.read_xml_part_content(path) else {
            return Ok(());
        };
        let parser = Self::story_parser(&self.loaded_document_settings());
        let read = CommentsPart::from_xml(&parser, &content).map_err(|error| error.to_string())?;
        for (id, comment) in read.comments {
            if let Some(kept) = self.comments.get_mut(&id) {
                kept.text = comment.text;
            }
        }
        Ok(())
    }
}
