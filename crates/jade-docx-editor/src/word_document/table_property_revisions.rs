//! Table cells inserted, deleted or merged with changes tracked
//! (`w:cellIns`, `w:cellDel`, `w:cellMerge`, ECMA-376 Part 1 §17.13.5), the
//! earlier properties of a table, row or cell (`w:tblPrChange` and its
//! kind), inserted numbering (`w:numPr/w:ins`) and display equations put in
//! or taken out: listed with the other changes and decided in the XML, which
//! the document is then read from.

use super::unsurfaced_text_boxes::{
    child_elements, is_change, kind, local, restore_deleted_text, revision_id,
};
use super::*;
use crate::headless_api::paragraph_mark_revision_snapshots;
use jade_docx_headless_api::HeadlessRevisionSnapshot;
use std::borrow::Cow;

/// The revision kinds decided here that the editor lists as their own.
pub(crate) const INSERTED_CELL: &str = "insertedCell";
pub(crate) const DELETED_CELL: &str = "deletedCell";
pub(crate) const TABLE_FORMAT: &str = "tableFormat";

/// The kind of the change `change`, in the element `owner`, if it is one
/// decided here.
pub(super) fn property_change_kind(owner: &str, change: &str) -> Option<&'static str> {
    match (owner, change) {
        ("tcPr", "cellIns") => Some(INSERTED_CELL),
        ("tcPr", "cellDel") => Some(DELETED_CELL),
        ("tcPr", "cellMerge") => Some(TABLE_FORMAT),
        ("tblPr" | "tblPrEx" | "tblGrid" | "trPr" | "tcPr", change)
            if change.ends_with("Change") =>
        {
            Some(TABLE_FORMAT)
        }
        ("numPr", "ins" | "numberingChange") => Some("paragraphFormat"),
        _ => None,
    }
}

/// Whether the listed change is one of a display equation or its mark, which
/// are listed in front of the paragraph beside it.
pub(crate) fn is_equation_change(listed: &HeadlessRevisionSnapshot) -> bool {
    listed.start_offset == 0
        && listed.end_offset == 0
        && !listed.text.is_empty()
        && matches!(
            listed.kind.as_str(),
            "inserted" | "deleted" | "movedFrom" | "movedTo"
        )
}

/// What the changes of tables and equations that only their order tells
/// apart have in common.
pub(crate) fn property_change_place(
    listed: &HeadlessRevisionSnapshot,
) -> (usize, String, Option<String>, bool) {
    (
        listed.paragraph,
        listed.kind.clone(),
        listed.id.clone(),
        listed.paragraph_mark,
    )
}

/// Counts what has the same key.
pub(crate) struct Nth<K>(HashMap<K, usize>);

impl<K> Default for Nth<K> {
    fn default() -> Self {
        Self(HashMap::new())
    }
}

impl<K: Eq + std::hash::Hash> Nth<K> {
    /// How many of `key` came before this one.
    pub(crate) fn of(&mut self, key: K) -> usize {
        let count = self.0.entry(key).or_default();
        *count += 1;
        *count - 1
    }
}

/// Whether deciding the cell change `change` takes the cell out.
pub(super) fn removes_cell(decision: RevisionDecision, change: &str) -> bool {
    matches!(
        (decision, change),
        (RevisionDecision::Accept, "cellDel") | (RevisionDecision::Reject, "cellIns")
    )
}

/// Takes the property change `id` out of its `owner`. Rejected, the owner
/// gets the properties the change holds, but for what a change does not
/// state: the changes of a row or cell itself.
fn decide_properties(owner: &mut XmlElement, id: XmlNodeId, decision: RevisionDecision) {
    let Some(at) = owner
        .children
        .iter()
        .position(|node| matches!(node, XmlNode::Element(change) if change.id == id))
    else {
        return;
    };
    let XmlNode::Element(change) = owner.children.remove(at) else {
        return;
    };
    let holds_properties =
        local(&change).ends_with("Change") && local(&change) != "numberingChange";
    if decision == RevisionDecision::Accept || !holds_properties {
        return;
    }
    let previous = child_elements(&change)
        .next()
        .map(|previous| previous.children.clone())
        .unwrap_or_default();
    let kept: Vec<XmlNode> = std::mem::take(&mut owner.children)
        .into_iter()
        .filter(|node| {
            matches!(node, XmlNode::Element(child) if matches!(
                local(child),
                "ins" | "del" | "cellIns" | "cellDel" | "cellMerge"
            ))
        })
        .collect();
    owner.children = previous.into_iter().chain(kept).collect();
}

/// How many grid columns `cell` spans.
pub(super) fn cell_span(cell: &XmlElement) -> usize {
    child_elements(cell)
        .find(|child| local(child) == "tcPr")
        .and_then(|properties| child_elements(properties).find(|child| local(child) == "gridSpan"))
        .and_then(|span| {
            span.attributes
                .iter()
                .find(|attribute| attribute.name.ends_with("val"))?
                .value
                .parse()
                .ok()
        })
        .unwrap_or(1)
}

/// The markers in `cell` of ranges that go on outside it. A comment goes with
/// the cell that has its mark.
fn markers_that_stay(cell: &XmlNode) -> Vec<XmlNode> {
    fn has_mark(node: &XmlNode, id: &str) -> bool {
        matches!(node, XmlNode::Element(element)
            if (element.name == "w:commentReference"
                && content_revisions::attribute(element, "w:id") == Some(id))
                || element.children.iter().any(|child| has_mark(child, id)))
    }
    let mut markers = range_markers::lone_markers(cell);
    markers.retain(|marker| {
        let XmlNode::Element(marker) = marker else {
            return false;
        };
        !marker.name.starts_with("w:comment")
            || content_revisions::attribute(marker, "w:id").is_some_and(|id| !has_mark(cell, id))
    });
    markers
}

/// Takes out of `element` the ranges among `markers` that have both ends there
/// and no text between them any more.
fn drop_emptied_ranges(element: &mut XmlElement, markers: &[XmlNodeId]) {
    fn walk(
        element: &XmlElement,
        markers: &[XmlNodeId],
        open: &mut Vec<((&'static str, String), XmlNodeId)>,
        emptied: &mut Vec<XmlNodeId>,
    ) {
        for child in child_elements(element) {
            if local(child) == "r" {
                open.clear();
            }
            let key = range_markers::range_marker_key(child);
            if let Some((kind, starts, id)) = key.filter(|_| markers.contains(&child.id)) {
                if starts {
                    open.push(((kind, id), child.id));
                } else if let Some((_, start)) =
                    open.iter().find(|(key, _)| *key == (kind, id.clone()))
                {
                    emptied.extend([*start, child.id]);
                }
            }
            walk(child, markers, open, emptied);
        }
    }
    fn drop(element: &mut XmlElement, emptied: &[XmlNodeId]) {
        element.children.retain_mut(|node| match node {
            XmlNode::Element(child) if emptied.contains(&child.id) => false,
            XmlNode::Element(child) => {
                drop(child, emptied);
                true
            }
            _ => true,
        });
    }
    let mut emptied = Vec::new();
    walk(element, markers, &mut Vec::new(), &mut emptied);
    if !emptied.is_empty() {
        drop(element, &emptied);
    }
}

/// Takes `removed` cells out of `table`, with the rows they empty and the
/// grid columns they leave no row in. Whether the table still has a row. A
/// range that is on more than a cell stays on the rest.
pub(super) fn remove_cells(table: &mut XmlElement, removed: &HashSet<XmlNodeId>) -> bool {
    let mut emptied_columns: Option<HashSet<usize>> = None;
    let mut rescued = Vec::new();
    let mut children = Vec::with_capacity(table.children.len());
    for node in std::mem::take(&mut table.children) {
        let mut row = match node {
            XmlNode::Element(row) if local(&row) == "tr" => row,
            node => {
                children.push(node);
                continue;
            }
        };
        let mut column = 0;
        let mut columns = HashSet::new();
        for cell in child_elements(&row).filter(|cell| local(cell) == "tc") {
            let span = cell_span(cell);
            if removed.contains(&cell.id) {
                columns.extend(column..column + span);
            }
            column += span;
        }
        let had_cells = column > 0;
        row.children = std::mem::take(&mut row.children)
            .into_iter()
            .flat_map(|node| match &node {
                XmlNode::Element(cell) if removed.contains(&cell.id) => markers_that_stay(&node),
                _ => vec![node],
            })
            .collect();
        rescued.extend(
            child_elements(&row)
                .filter(|child| range_markers::range_marker_key(child).is_some())
                .map(|marker| marker.id),
        );
        if had_cells && !child_elements(&row).any(|cell| local(cell) == "tc") {
            children.extend(row.children.into_iter().filter(
                |node| matches!(node, XmlNode::Element(marker) if rescued.contains(&marker.id)),
            ));
            continue;
        }
        emptied_columns = Some(match emptied_columns.take() {
            Some(before) => before.intersection(&columns).copied().collect(),
            None => columns,
        });
        children.push(XmlNode::Element(row));
    }
    table.children = children;
    if !rescued.is_empty() {
        drop_emptied_ranges(table, &rescued);
    }
    let emptied_columns = emptied_columns.unwrap_or_default();
    if !emptied_columns.is_empty() {
        for node in &mut table.children {
            if let XmlNode::Element(grid) = node {
                if local(grid) == "tblGrid" {
                    let mut column = 0;
                    grid.children.retain(|node| {
                        let is_column =
                            matches!(node, XmlNode::Element(child) if local(child) == "gridCol");
                        column += usize::from(is_column);
                        !is_column || !emptied_columns.contains(&(column - 1))
                    });
                }
            }
        }
    }
    child_elements(table).any(|row| local(row) == "tr")
}

fn holds_equation(element: &XmlElement) -> bool {
    local(element) == "oMathPara" || child_elements(element).any(holds_equation)
}

/// Whether `paragraph` holds a display equation and nothing the editor
/// makes a paragraph for.
pub(super) fn is_equation_paragraph(paragraph: &XmlElement) -> bool {
    fn holds_run(element: &XmlElement) -> bool {
        child_elements(element).any(|child| match local(child) {
            "r" => true,
            "pPr" | "oMathPara" => false,
            _ => holds_run(child),
        })
    }
    local(paragraph) == "p" && holds_equation(paragraph) && !holds_run(paragraph)
}

/// The changes of the display equations in `paragraph`, then those of its
/// mark when the editor has no paragraph for it.
fn equation_changes(paragraph: &XmlElement) -> Vec<(&XmlElement, &XmlElement, bool)> {
    fn visit<'a>(element: &'a XmlElement, out: &mut Vec<(&'a XmlElement, &'a XmlElement, bool)>) {
        for child in child_elements(element) {
            match local(child) {
                "pPr" | "r" | "oMathPara" => {}
                _ => {
                    if is_change(child) && holds_equation(child) {
                        out.push((element, child, false));
                    }
                    visit(child, out);
                }
            }
        }
    }
    let mut changes = Vec::new();
    visit(paragraph, &mut changes);
    if is_equation_paragraph(paragraph) {
        let mark = child_elements(paragraph)
            .find(|child| local(child) == "pPr")
            .and_then(|properties| child_elements(properties).find(|child| local(child) == "rPr"));
        if let Some(mark) = mark {
            changes.extend(
                child_elements(mark)
                    .filter(|change| is_change(change))
                    .map(|change| (mark, change, true)),
            );
        }
    }
    changes
}

fn equation_change_kind(change: &XmlElement) -> &'static str {
    match local(change) {
        "del" => "deleted",
        "moveFrom" => "movedFrom",
        "moveTo" => "movedTo",
        _ => "inserted",
    }
}

fn equation_text(element: &XmlElement, text: &mut String) {
    for node in &element.children {
        match node {
            XmlNode::Element(child) => equation_text(child, text),
            XmlNode::Text(value) if element.name == "m:t" => text.push_str(value),
            _ => {}
        }
    }
}

/// A change decided here, with the elements it is in.
#[derive(Clone)]
pub(super) struct PropertyChange {
    change: XmlNodeId,
    name: String,
    /// The paragraph, for the change of a display equation or its mark.
    equation: Option<XmlNodeId>,
    text: String,
    paragraph_mark: bool,
    /// The properties it is in, and for a cell's own change the cell and
    /// its table.
    owner: XmlNodeId,
    cell: Option<(XmlNodeId, XmlNodeId)>,
    /// The first paragraph the change is about.
    paragraph: Option<XmlNodeId>,
    kind: &'static str,
    id: Option<String>,
    attributes: Vec<XmlAttribute>,
}

fn first_paragraph(element: &XmlElement) -> Option<XmlNodeId> {
    if local(element) == "p" {
        return Some(element.id);
    }
    child_elements(element).find_map(first_paragraph)
}

fn collect<'a>(
    element: &'a XmlElement,
    above: &mut Vec<&'a XmlElement>,
    out: &mut Vec<PropertyChange>,
) {
    for (index, child) in child_elements(element).enumerate() {
        if local(child) == "p" && holds_equation(child) {
            // Listed at a paragraph beside it when it has none of its own.
            let listed_at = if is_equation_paragraph(child) {
                let beside = |block: &&XmlElement| !is_equation_paragraph(block);
                child_elements(element)
                    .skip(index + 1)
                    .filter(beside)
                    .find_map(first_paragraph)
                    .or_else(|| {
                        child_elements(element)
                            .take(index)
                            .filter(beside)
                            .filter_map(first_paragraph)
                            .last()
                    })
            } else {
                Some(child.id)
            };
            for (owner, change, paragraph_mark) in equation_changes(child) {
                let mut text = String::new();
                if paragraph_mark {
                    text.push('\u{b6}');
                } else {
                    equation_text(change, &mut text);
                }
                out.push(PropertyChange {
                    change: change.id,
                    name: local(change).to_string(),
                    equation: Some(child.id),
                    text,
                    paragraph_mark,
                    owner: owner.id,
                    cell: None,
                    paragraph: listed_at,
                    kind: equation_change_kind(change),
                    id: revision_id(change),
                    attributes: change.attributes.clone(),
                });
            }
        }
        if let Some(kind) = property_change_kind(local(element), local(child)) {
            // `above` ends with the element holding the properties.
            let holder = above.last().copied().unwrap_or(element);
            let is_cell_change = matches!(local(child), "cellIns" | "cellDel");
            let table = above
                .iter()
                .rev()
                .find(|element| local(element) == "tbl")
                .map(|table| table.id);
            let about = above
                .iter()
                .rev()
                .find(|element| matches!(local(element), "tbl" | "tr" | "tc" | "p"))
                .copied()
                .unwrap_or(element);
            out.push(PropertyChange {
                change: child.id,
                name: local(child).to_string(),
                equation: None,
                text: String::new(),
                paragraph_mark: false,
                owner: element.id,
                cell: is_cell_change.then(|| Some((holder.id, table?))).flatten(),
                paragraph: first_paragraph(about),
                kind,
                id: revision_id(child),
                attributes: child.attributes.clone(),
            });
            continue;
        }
        if local(child).ends_with("Change") {
            continue;
        }
        above.push(element);
        collect(child, above, out);
        above.pop();
    }
}

fn property_changes(root: &XmlElement) -> Vec<PropertyChange> {
    let mut changes = Vec::new();
    collect(root, &mut Vec::new(), &mut changes);
    changes
}

/// Decides `change` of the display equation in `paragraph`. The paragraph
/// goes when neither its mark nor anything in it is left.
fn decide_equation(
    xml: &mut DocxXmlDocument,
    paragraph: XmlNodeId,
    change: &PropertyChange,
    decision: RevisionDecision,
) {
    let removes = kind(&change.name).is_some_and(|kind| decision.removes(&kind));
    let Some(owner) = xml.element_mut(change.owner) else {
        return;
    };
    let Some(at) = owner
        .children
        .iter()
        .position(|node| matches!(node, XmlNode::Element(child) if child.id == change.change))
    else {
        return;
    };
    let XmlNode::Element(mut change_element) = owner.children.remove(at) else {
        return;
    };
    if !removes {
        if matches!(change.name.as_str(), "del" | "moveFrom") {
            restore_deleted_text(&mut change_element.children);
        }
        owner.children.splice(at..at, change_element.children);
    }
    xml.rebuild_index();
    let is_emptied = xml.element(paragraph).is_some_and(is_emptied_paragraph);
    if removes && change.paragraph_mark && is_emptied {
        if let Some(path) = xml.path(paragraph) {
            let _ = xml.remove_node(&path);
        }
    }
}

/// `changes` as they are in `xml` now. A decided row has its table written
/// anew, with its cells' changes in new elements.
fn found_again<'a>(
    xml: &DocxXmlDocument,
    changes: &'a [PropertyChange],
) -> Vec<Cow<'a, PropertyChange>> {
    let is_there = |change: &PropertyChange| {
        let has = |id: XmlNodeId| xml.element(id).is_some();
        has(change.change)
            && has(change.owner)
            && change
                .cell
                .is_none_or(|(cell, table)| has(cell) && has(table))
    };
    let mut there: Vec<_> = changes
        .iter()
        .filter(|change| change.equation.is_some() || is_there(change))
        .map(Cow::Borrowed)
        .collect();
    let moved: Vec<_> = changes
        .iter()
        .filter(|change| change.equation.is_none() && !is_there(change))
        .collect();
    if !moved.is_empty() {
        there.extend(
            property_changes(xml.root())
                .into_iter()
                .filter(|change| {
                    moved
                        .iter()
                        .any(|old| old.name == change.name && old.attributes == change.attributes)
                })
                .map(Cow::Owned),
        );
    }
    there
}

/// Decides `changes` in `xml`. The marks and text of the rest of the
/// document are decided before this, so a change can be gone with them.
fn decide(
    xml: &mut DocxXmlDocument,
    changes: &[Cow<'_, PropertyChange>],
    decision: RevisionDecision,
) {
    let mut cells: HashMap<XmlNodeId, HashSet<XmlNodeId>> = HashMap::new();
    for change in changes {
        if let Some(paragraph) = change.equation {
            decide_equation(xml, paragraph, change, decision);
            continue;
        }
        if let Some((cell, table)) = change.cell.filter(|_| removes_cell(decision, &change.name)) {
            cells.entry(table).or_default().insert(cell);
            continue;
        }
        if decision == RevisionDecision::Reject && change.name == "ins" {
            // The paragraph had no numbering of its own.
            if let Some(path) = xml.path(change.owner) {
                let _ = xml.remove_node(&path);
            }
            continue;
        }
        if let Some(owner) = xml.element_mut(change.owner) {
            decide_properties(owner, change.change, decision);
        }
    }
    for (table, removed) in cells {
        let keeps_rows = xml
            .element_mut(table)
            .is_none_or(|table| remove_cells(table, &removed));
        if !keeps_rows {
            if let Some(path) = xml.path(table) {
                let _ = xml.remove_node(&path);
            }
        }
    }
    xml.rebuild_index();
}

impl WordDocument {
    pub(crate) fn property_revision_snapshots(&self) -> Vec<HeadlessRevisionSnapshot> {
        self.listed_property_changes()
            .into_iter()
            .map(|(snapshot, _)| snapshot)
            .collect()
    }

    /// The changes of the main story, each listed at its first paragraph.
    fn listed_property_changes(&self) -> Vec<(HeadlessRevisionSnapshot, PropertyChange)> {
        let changes = self
            .raw_document
            .as_ref()
            .map_or(Vec::new(), |raw| property_changes(raw.root()));
        if changes.is_empty() {
            return Vec::new();
        }
        let index_of: HashMap<XmlNodeId, usize> = (0..self.paragraph_count())
            .filter_map(|index| Some((self.paragraph(index)?.node_id?, index)))
            .collect();
        changes
            .into_iter()
            .filter_map(|change| {
                let attribute = |name: &str| {
                    change
                        .attributes
                        .iter()
                        .find(|attribute| attribute.name == name)
                        .map(|attribute| attribute.value.clone())
                };
                let snapshot = HeadlessRevisionSnapshot {
                    id: change.id.clone(),
                    kind: change.kind.into(),
                    author: attribute("w:author"),
                    date: attribute("w:date"),
                    date_utc: attribute("w16du:dateUtc"),
                    paragraph: *index_of.get(&change.paragraph?)?,
                    start_offset: 0,
                    end_offset: 0,
                    text: change.text.clone(),
                    paragraph_mark: change.paragraph_mark,
                };
                Some((snapshot, change))
            })
            .collect()
    }

    /// The changes of the main story's display equations a decision takes.
    pub(super) fn equation_changes_to_decide(
        &self,
        kind_filter: Option<&RevisionKind>,
        ids: Option<RevisionIdFilter<'_>>,
        range: Option<(usize, usize)>,
        targets: Option<&RevisionTargets>,
    ) -> Vec<PropertyChange> {
        let mut changes = self.property_changes_to_decide(kind_filter, ids, range, targets);
        changes.retain(|change| change.equation.is_some());
        changes
    }

    /// The changes of the main story a decision takes.
    pub(super) fn property_changes_to_decide(
        &self,
        kind_filter: Option<&RevisionKind>,
        ids: Option<RevisionIdFilter<'_>>,
        range: Option<(usize, usize)>,
        targets: Option<&RevisionTargets>,
    ) -> Vec<PropertyChange> {
        let selected = |change: &PropertyChange| {
            kind_filter.is_none_or(|kind| match change.kind {
                INSERTED_CELL | "inserted" => *kind == RevisionKind::Inserted,
                DELETED_CELL | "deleted" => *kind == RevisionKind::Deleted,
                "movedFrom" => *kind == RevisionKind::MovedFrom,
                "movedTo" => *kind == RevisionKind::MovedTo,
                _ => false,
            }) && ids.is_none_or(|filter| filter.matches(change.id.as_deref()))
        };
        if range.is_none() && targets.is_none() {
            // Some are in no paragraph the editor lists.
            return self
                .raw_document
                .as_ref()
                .map_or(Vec::new(), |raw| property_changes(raw.root()))
                .into_iter()
                .filter(selected)
                .collect();
        }
        self.listed_with_places()
            .into_iter()
            .filter(|(snapshot, nth, change)| {
                selected(change)
                    && range.is_none_or(|(start, end)| {
                        start <= snapshot.paragraph && snapshot.paragraph <= end
                    })
                    && targets.is_none_or(|targets| targets.names_property_change(snapshot, *nth))
            })
            .map(|(_, _, change)| change)
            .collect()
    }

    /// The listed changes, each with its place among those its
    /// [`property_change_place`] does not tell apart.
    fn listed_with_places(&self) -> Vec<(HeadlessRevisionSnapshot, usize, PropertyChange)> {
        let mut nth = Nth::default();
        self.listed_property_changes()
            .into_iter()
            .map(|(snapshot, change)| {
                let nth = nth.of(property_change_place(&snapshot))
                    + self.own_marks_listed_like(&snapshot);
                (snapshot, nth, change)
            })
            .collect()
    }

    /// `targets` but for those that name the change of an equation.
    pub(super) fn without_equation_changes(&self, targets: &RevisionTargets) -> RevisionTargets {
        let mut rest = targets.clone();
        for (snapshot, nth, change) in self.listed_with_places() {
            if change.equation.is_some() {
                rest.remove_property_change(&snapshot, nth);
            }
        }
        rest
    }

    /// How many changes of its own mark an empty paragraph has that are listed
    /// as `listed`, the change of an equation's mark beside it, is.
    fn own_marks_listed_like(&self, listed: &HeadlessRevisionSnapshot) -> usize {
        if !listed.paragraph_mark {
            return 0;
        }
        let element = self
            .paragraph(listed.paragraph)
            .filter(|paragraph| paragraph.runs.iter().all(|run| run.text.is_empty()))
            .and_then(|paragraph| self.raw_document.as_ref()?.element(paragraph.node_id?));
        element.map_or(0, |element| {
            paragraph_mark_revision_snapshots(element, listed.paragraph, 0)
                .iter()
                .filter(|own| own.kind == listed.kind && own.id == listed.id)
                .count()
        })
    }

    /// Decides `changes`, collected before the rest of the decision, and,
    /// for one that reaches the whole document, those of the notes. The
    /// document is read back from the XML.
    pub(super) fn decide_property_changes(
        &mut self,
        decision: RevisionDecision,
        changes: Vec<PropertyChange>,
        notes: Option<(Option<&RevisionKind>, Option<RevisionIdFilter<'_>>)>,
    ) -> Result<usize, String> {
        let mut parts = Vec::new();
        let mut count = changes.len();
        if let Some((kind_filter, ids)) = notes {
            for kind in [NoteKind::Footnote, NoteKind::Endnote] {
                let Ok(path) = self.resolve_existing_notes_part_path(kind) else {
                    continue;
                };
                let Some(content) = self.read_xml_part_content(&path).filter(|content| {
                    [
                        "cellIns",
                        "cellDel",
                        "cellMerge",
                        "Change ",
                        "w:numPr",
                        "m:oMathPara",
                    ]
                    .iter()
                    .any(|name| content.contains(name))
                }) else {
                    continue;
                };
                let mut xml =
                    DocxXmlDocument::parse(&content).map_err(|error| error.to_string())?;
                let selected: Vec<_> = property_changes(xml.root())
                    .into_iter()
                    .filter(|change| {
                        kind_filter.is_none()
                            && ids.is_none_or(|filter| filter.matches(change.id.as_deref()))
                    })
                    .collect();
                if !selected.is_empty() {
                    count += selected.len();
                    let selected: Vec<_> = selected.into_iter().map(Cow::Owned).collect();
                    decide(&mut xml, &selected, decision);
                    parts.push((path, xml.to_string().map_err(|error| error.to_string())?));
                }
            }
        }
        if count == 0 {
            return Ok(0);
        }
        let mut rewrite: rewrite::XmlRewrite = Box::new(move |xml, document| {
            decide(xml, &found_again(xml, &changes), decision);
            for (path, content) in std::mem::take(&mut parts) {
                document.upsert_xml_part_content(&path, content);
            }
            Ok(rewrite::CaretAfter::Keep)
        });
        self.rewrite_document_xml(&mut rewrite)?;
        Ok(count)
    }
}

#[cfg(test)]
#[path = "table_property_revisions_tests.rs"]
mod tests;
