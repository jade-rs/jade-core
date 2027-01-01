//! Table rows inserted or deleted with changes tracked (`w:trPr/w:ins`,
//! `w:trPr/w:del`, ECMA-376 Part 1 §17.13.5): listed with the other
//! changes, marked when a row is inserted or deleted while changes are
//! tracked, and decided — an accepted deletion or a rejected insertion
//! takes the row out, the other way the mark goes.

use super::review_tools::{child, local};
use super::table_property_revisions::Nth;
use super::*;

const ROW_CHANGE_NAMESPACE: &str = "urn:jade:row-change:v1";
const MC_NAMESPACE: &str = "http://schemas.openxmlformats.org/markup-compatibility/2006";

fn xml_attribute<'a>(element: &'a XmlElement, name: &str) -> Option<&'a str> {
    element
        .attributes
        .iter()
        .find(|attribute| attribute.name == name)
        .map(|attribute| attribute.value.as_str())
}

fn namespace_prefix<'a>(root: &'a XmlElement, namespace: &str) -> Option<&'a str> {
    root.attributes.iter().find_map(|attribute| {
        attribute
            .name
            .strip_prefix("xmlns:")
            .filter(|_| attribute.value == namespace)
    })
}

fn declare_namespace(root: &mut XmlElement, preferred_prefix: &str, namespace: &str) -> String {
    if let Some(prefix) = namespace_prefix(root, namespace) {
        return prefix.to_owned();
    }
    let prefix = std::iter::once(preferred_prefix.to_owned())
        .chain((1..).map(|index| format!("{preferred_prefix}{index}")))
        .find(|prefix| xml_attribute(root, &format!("xmlns:{prefix}")).is_none())
        .expect("an unused namespace prefix exists");
    root.attributes.push(XmlAttribute {
        name: format!("xmlns:{prefix}"),
        value: namespace.into(),
    });
    prefix
}

/// Row, paragraph mark and content deletions each have their own Word IDs.
/// This ignorable attribute links the changes Jade creates as one row edit.
fn row_change_attribute(raw: &mut DocxXmlDocument) -> String {
    let root_id = raw.root().id;
    let root = raw.element_mut(root_id).expect("document root exists");
    let prefix = declare_namespace(root, "jrow", ROW_CHANGE_NAMESPACE);
    let mc = declare_namespace(root, "mc", MC_NAMESPACE);
    let ignorable_name = format!("{mc}:Ignorable");
    if let Some(ignorable) = root
        .attributes
        .iter_mut()
        .find(|attribute| attribute.name == ignorable_name)
    {
        if !ignorable
            .value
            .split_whitespace()
            .any(|part| part == prefix)
        {
            ignorable.value.push(' ');
            ignorable.value.push_str(&prefix);
        }
    } else {
        root.attributes.push(XmlAttribute {
            name: ignorable_name,
            value: prefix.clone(),
        });
    }
    format!("{prefix}:row")
}

fn link_content_deletions(
    element: &mut XmlElement,
    attribute: &str,
    row: &str,
    run_mark: Option<&str>,
    paragraph_mark: Option<&str>,
) {
    if element.name == "w:del" {
        if let Some(id) = xml_attribute(element, "w:id") {
            if Some(id) == run_mark || Some(id) == paragraph_mark {
                element.attributes.push(XmlAttribute {
                    name: attribute.into(),
                    value: row.into(),
                });
            }
        }
    }
    for child in &mut element.children {
        if let XmlNode::Element(child) = child {
            link_content_deletions(child, attribute, row, run_mark, paragraph_mark);
        }
    }
}

fn collect_linked_content_deletions(
    element: &XmlElement,
    attribute: &str,
    row: &str,
    ids: &mut HashSet<String>,
) {
    if element.name == "w:del" && xml_attribute(element, attribute) == Some(row) {
        if let Some(id) = xml_attribute(element, "w:id") {
            ids.insert(id.into());
        }
    }
    for child in &element.children {
        if let XmlNode::Element(child) = child {
            collect_linked_content_deletions(child, attribute, row, ids);
        }
    }
}

/// A table row inserted or deleted with changes tracked.
#[derive(Clone, Debug, PartialEq)]
pub struct RowRevision {
    /// The table, by its order in the document.
    pub table: usize,
    pub row: usize,
    pub mark: RevisionMark,
    /// The row's paragraphs, in document order.
    pub paragraphs: Vec<usize>,
}

/// The kind the row change `mark` is listed under.
pub(crate) fn row_change_kind(mark: &RevisionMark) -> &'static str {
    if mark.is_deletion() {
        "deletedRow"
    } else {
        "insertedRow"
    }
}

impl RevisionTargets {
    /// Whether a target names `row`, the `nth` row change of its kind and id
    /// listed at the row's first paragraph, or its id in one of its paragraphs.
    fn names_row(&self, row: &RowRevision, nth: usize) -> bool {
        row.paragraphs.iter().enumerate().any(|(at, paragraph)| {
            self.runs.get(paragraph).is_some_and(|targets| {
                targets.iter().any(|target| {
                    target.names(row_change_kind(&row.mark), &row.mark)
                        && (target.change.is_none() || at == 0 && target.is_nth(nth))
                })
            })
        })
    }
}

// A deleted outer row also hides paragraphs in nested tables and text boxes.
pub(super) fn collect_row_paragraphs(
    elements: &[BodyElement],
    index_of: &HashMap<XmlNodeId, usize>,
    paragraphs: &mut Vec<usize>,
    include_boxed_stories: bool,
) {
    for element in elements {
        match element {
            BodyElement::Paragraph(paragraph) => {
                if let Some(index) = paragraph.node_id.and_then(|id| index_of.get(&id)) {
                    paragraphs.push(*index);
                }
                if include_boxed_stories {
                    for run in &paragraph.runs {
                        if let Some(text_box) = &run.text_box {
                            collect_row_paragraphs(&text_box.blocks, index_of, paragraphs, true);
                        }
                    }
                }
            }
            BodyElement::Table(table) => {
                for row in &table.rows {
                    for cell in &row.cells {
                        collect_row_paragraphs(
                            &cell.blocks,
                            index_of,
                            paragraphs,
                            include_boxed_stories,
                        );
                    }
                }
            }
            BodyElement::Math(_) => {}
        }
    }
}

/// The paragraph right after the paragraph `id`.
/// The paragraph after `id`, in or out of a content control beside it. A
/// decision may have emptied one between them.
fn next_paragraph(raw: &DocxXmlDocument, id: XmlNodeId) -> Option<XmlNodeId> {
    let (parent, at) = raw.parent_with_child_position(id)?;
    let next = content_revisions::elements(&parent.children[at + 1..])
        .filter(|next| is_block(next))
        .find_map(first_block);
    if let Some(next) = next {
        return (local(&next.name) == "p").then_some(next.id);
    }
    if local(&parent.name) != "sdtContent" {
        return None;
    }
    let (control, _) = raw.parent_with_child_position(parent.id)?;
    next_paragraph(raw, control.id)
}

/// `block`, or what the content control `block` begins with.
fn first_block(block: &XmlElement) -> Option<&XmlElement> {
    if local(&block.name) != "sdt" {
        return Some(block);
    }
    content_revisions::elements(&child(block, "sdtContent")?.children)
        .filter(|block| is_block(block))
        .find_map(first_block)
}

fn is_above_a_table(raw: &DocxXmlDocument, id: XmlNodeId) -> bool {
    next_block(raw, id).is_some_and(|next| local(&next.name) == "tbl")
}

fn next_block(raw: &DocxXmlDocument, id: XmlNodeId) -> Option<&XmlElement> {
    let (parent, at) = raw.parent_with_child_position(id)?;
    parent.children[at + 1..]
        .iter()
        .find_map(|node| match node {
            XmlNode::Element(next) if is_block(next) => Some(next),
            _ => None,
        })
}

fn is_block(element: &XmlElement) -> bool {
    matches!(
        local(&element.name),
        "p" | "tbl" | "sdt" | "customXml" | "sectPr"
    )
}

/// Whether `content` has nothing but markers in it.
fn holds_nothing(content: &XmlElement) -> bool {
    content.children.iter().all(|node| {
        let XmlNode::Element(block) = node else {
            return true;
        };
        let name = local(&block.name);
        name.starts_with("bookmark") || name.contains("Range")
    })
}

/// Takes the paragraph `id` out of `xml` and gives what was in it.
fn take_paragraph(xml: &mut DocxXmlDocument, id: XmlNodeId) -> Vec<XmlNode> {
    let Some((parent, at)) = xml
        .parent_with_child_position(id)
        .map(|(parent, at)| (parent.id, at))
    else {
        return Vec::new();
    };
    let taken = xml
        .element_mut(parent)
        .map(|parent| parent.children.remove(at));
    xml.rebuild_index();
    match taken {
        Some(XmlNode::Element(paragraph)) => paragraph
            .children
            .into_iter()
            .filter(|node| !matches!(node, XmlNode::Element(child) if local(&child.name) == "pPr"))
            .collect(),
        _ => Vec::new(),
    }
}

/// Whether `decision` on the changes left in `paragraph` takes something out,
/// and whether nothing is in it then.
fn what_goes(paragraph: &XmlElement, decision: RevisionDecision) -> (bool, bool) {
    /// Whether something in `nodes` goes and whether something stays.
    fn sort(nodes: &[XmlNode], decision: RevisionDecision, goes: &mut bool, stays: &mut bool) {
        for node in nodes {
            let XmlNode::Element(child) = node else {
                continue;
            };
            match (local(&child.name), decision) {
                ("del" | "moveFrom", RevisionDecision::Accept)
                | ("ins" | "moveTo", RevisionDecision::Reject) => *goes = true,
                (
                    "ins" | "moveTo" | "del" | "moveFrom" | "hyperlink" | "sdt" | "sdtContent"
                    | "smartTag" | "customXml" | "dir" | "bdo" | "fldSimple",
                    _,
                ) => sort(&child.children, decision, goes, stays),
                ("pPr" | "sdtPr" | "sdtEndPr" | "proofErr", _) => {}
                (name, _) if name.contains("Range") || name.starts_with("bookmark") => {}
                _ => *stays = true,
            }
        }
    }
    let (mut goes, mut stays) = (false, false);
    sort(&paragraph.children, decision, &mut goes, &mut stays);
    (goes, !stays)
}

fn ends_section(paragraph: &XmlElement) -> bool {
    child(paragraph, "pPr").is_some_and(|properties| child(properties, "sectPr").is_some())
}

/// Whether nothing is left of `paragraph` above a table, whose mark `decision`
/// takes, once it is made on the changes left in it. A section break that was
/// put in goes; one in a deleted paragraph stays.
fn nothing_stays(paragraph: &XmlElement, decision: RevisionDecision) -> bool {
    what_goes(paragraph, decision).1
        && (decision == RevisionDecision::Reject || !ends_section(paragraph))
}

/// Whether nothing is left of `paragraph`, whose mark `decision` takes, once
/// `decision` is made on the changes left in it.
fn all_goes_with(paragraph: &XmlElement, decision: RevisionDecision) -> bool {
    let (goes, is_empty) = what_goes(paragraph, decision);
    // One that ends a section gives its formatting to the next paragraph, as
    // it does with nothing recorded, but not when it was put in.
    is_empty
        && if ends_section(paragraph) {
            decision == RevisionDecision::Reject
        } else {
            goes
        }
}

/// Whether the paragraph `id`, whose mark `decision` takes while something in
/// it or its section break stays, has a table after it once the same is decided on the changes
/// left: it joins none of the paragraphs that go until then. `removable` are
/// the tables that can go too.
pub(super) fn gets_above_a_table(
    raw: &DocxXmlDocument,
    id: XmlNodeId,
    decision: RevisionDecision,
    removable: impl FnOnce() -> HashSet<XmlNodeId>,
) -> bool {
    if raw
        .element(id)
        .is_none_or(|paragraph| nothing_stays(paragraph, decision))
    {
        return false;
    }
    let mut last = id;
    while let Some(next) = next_paragraph(raw, last).and_then(|next| raw.element(next)) {
        let mut marks = Vec::new();
        collect_join_paragraph_mark_revision_ids(next, decision, None, None, &mut marks);
        if marks.is_empty() || !what_goes(next, decision).1 {
            return false;
        }
        last = next.id;
    }
    last != id
        && next_block(raw, last)
            .is_some_and(|next| local(&next.name) == "tbl" && !removable().contains(&next.id))
}

impl WordDocument {
    /// Only whole tables physically removed by this decision may be crossed.
    pub(super) fn table_ids_removed_by_rows(
        &self,
        rows: &[(usize, usize, bool)],
    ) -> HashSet<XmlNodeId> {
        let removed: HashSet<_> = rows
            .iter()
            .filter(|(_, _, removes)| *removes)
            .map(|(table, row, _)| (*table, *row))
            .collect();
        let mut tables = HashSet::new();
        let Some(last) = removed.iter().map(|(table, _)| *table).max() else {
            return tables;
        };
        let mut order = 0;
        let _ = self.visit_body_tables(|table| {
            if let Some(id) = table.node_id {
                if !table.rows.is_empty()
                    && (0..table.rows.len()).all(|row| removed.contains(&(order, row)))
                {
                    tables.insert(id);
                }
            }
            if order == last {
                return ControlFlow::Break(());
            }
            order += 1;
            ControlFlow::Continue(())
        });
        tables
    }

    /// A paragraph mark may cross selected deleted tables, never a surviving
    /// table, math block, content control, or a different container.
    pub(crate) fn paragraph_after_removed_tables(
        &self,
        paragraph: usize,
        tables: &HashSet<XmlNodeId>,
    ) -> Option<usize> {
        let raw = self.raw_document.as_ref()?;
        let id = self.paragraph(paragraph)?.node_id?;
        let parent = raw.element(raw.parent_id(id)?)?;
        let start = parent
            .children
            .iter()
            .position(|node| matches!(node, XmlNode::Element(element) if element.id == id))?;
        let mut crossed = false;
        for node in &parent.children[start + 1..] {
            match node {
                XmlNode::Element(element)
                    if local(&element.name) == "tbl" && tables.contains(&element.id) =>
                {
                    crossed = true
                }
                XmlNode::Element(element) if local(&element.name) == "p" && crossed => {
                    return (paragraph + 1..self.paragraph_count()).find(|index| {
                        self.paragraph(*index).and_then(|p| p.node_id) == Some(element.id)
                    });
                }
                XmlNode::Text(text) if text.trim().is_empty() => {}
                XmlNode::Comment(_) => {}
                _ => return None,
            }
        }
        None
    }

    /// Joins `paragraphs`, whose marks were decided before the tables below
    /// them, with the paragraph after those tables. They go below the tables,
    /// so the row changes are still there to decide, and the text is the same
    /// in whichever order they are.
    pub(super) fn join_below_tables(
        &mut self,
        paragraphs: &[XmlNodeId],
        decision: RevisionDecision,
    ) -> Result<(), String> {
        for &id in paragraphs.iter().rev() {
            let mut rewrite: rewrite::XmlRewrite = Box::new(move |xml, _| {
                let Some((parent, at)) = xml.parent_with_child_position(id) else {
                    return Ok(rewrite::CaretAfter::Keep);
                };
                let below = parent.children[at + 1..].iter().position(
                    |node| matches!(node, XmlNode::Element(next) if local(&next.name) == "p"),
                );
                let parent = parent.id;
                if let (Some(below), Some(parent)) = (below, xml.element_mut(parent)) {
                    parent.children[at..=at + below].rotate_left(1);
                    xml.rebuild_index();
                }
                Ok(rewrite::CaretAfter::Keep)
            });
            self.rewrite_document_xml(&mut rewrite)?;
            if self.goes_with_its_mark(id, decision) {
                self.move_into_next_paragraph(id)?;
            } else if let Some(index) = self.surface_of(id) {
                self.take_mark_left_by(id, decision)?;
                self.join_reviewed_paragraph(index)?;
            }
        }
        Ok(())
    }

    /// Whether nothing stays of the paragraph `id`, whose mark `decision`
    /// takes: the paragraph after it keeps its own formatting.
    pub(super) fn goes_with_its_mark(&self, id: XmlNodeId, decision: RevisionDecision) -> bool {
        self.raw_document.as_ref().is_some_and(|raw| {
            raw.element(id)
                .is_some_and(|paragraph| all_goes_with(paragraph, decision))
                && next_paragraph(raw, id).is_some()
        })
    }

    /// Gives the paragraph `id`, whose mark `decision` takes, the formatting
    /// of the mark that stays when the decision is a rejection. Two
    /// paragraphs whose mark is deleted join as they do with nothing
    /// recorded, where the first keeps its formatting.
    pub(super) fn take_mark_left_by(
        &mut self,
        id: XmlNodeId,
        decision: RevisionDecision,
    ) -> Result<(), String> {
        fn formatting(paragraph: &XmlElement) -> Vec<XmlNode> {
            child(paragraph, "pPr").map_or_else(Vec::new, |properties| {
                properties
                    .children
                    .iter()
                    .filter(|node| {
                        matches!(node, XmlNode::Element(property)
                            if !matches!(local(&property.name), "rPr" | "sectPr"))
                    })
                    .cloned()
                    .collect()
            })
        }
        let Some(raw) = self.raw_document.as_ref() else {
            return Ok(());
        };
        let Some((paragraph, next)) = raw
            .element(id)
            .zip(next_paragraph(raw, id).and_then(|next| raw.element(next)))
        else {
            return Ok(());
        };
        let left = formatting(next);
        if decision == RevisionDecision::Accept
            || content_revisions::same_nodes(&formatting(paragraph), &left)
        {
            return Ok(());
        }
        let mut rewrite: rewrite::XmlRewrite = Box::new(move |xml, _| {
            let properties = xml
                .element(id)
                .and_then(|paragraph| child(paragraph, "pPr"))
                .map(|properties| properties.id);
            let properties = match properties {
                Some(properties) => properties,
                None => {
                    let properties = xml.create_element("w:pPr", Vec::new(), Vec::new());
                    xml.insert_node(id, 0, XmlNode::Element(properties))
                        .map_err(|error| error.to_string())?
                        .ok_or("failed to create joined paragraph properties")?
                }
            };
            if let Some(properties) = xml.element_mut(properties) {
                // Those of the mark itself come after the formatting, and a
                // recorded change of the formatting last.
                properties.children.retain(|node| {
                    matches!(node, XmlNode::Element(property)
                        if matches!(local(&property.name), "rPr" | "sectPr"))
                });
                let (changes, formatting): (Vec<_>, Vec<_>) =
                    left.iter().cloned().partition(|node| {
                        matches!(node, XmlNode::Element(property)
                            if local(&property.name) == "pPrChange")
                    });
                properties.children.splice(0..0, formatting);
                properties.children.extend(changes);
            }
            xml.rebuild_index();
            Ok(rewrite::CaretAfter::Keep)
        });
        self.rewrite_document_xml(&mut rewrite).map(|_| ())
    }

    /// The content controls among the blocks that hold nothing.
    pub(super) fn empty_controls(&self) -> HashSet<XmlNodeId> {
        fn collect(element: &XmlElement, empty: &mut HashSet<XmlNodeId>) {
            for node in &element.children {
                let XmlNode::Element(block) = node else {
                    continue;
                };
                match local(&block.name) {
                    "p" => {}
                    "sdt" => {
                        if child(block, "sdtContent").is_none_or(holds_nothing) {
                            empty.insert(block.id);
                        } else {
                            collect(block, empty);
                        }
                    }
                    _ => collect(block, empty),
                }
            }
        }
        let mut empty = HashSet::new();
        if let Some(raw) = self.raw_document.as_ref() {
            collect(raw.root(), &mut empty);
        }
        empty
    }

    /// Takes out the content controls that a decision left with nothing in
    /// them: `before` were empty before it. The markers in one stay.
    pub(super) fn remove_emptied_controls(&mut self, before: &HashSet<XmlNodeId>) {
        loop {
            let emptied: Vec<_> = self
                .empty_controls()
                .into_iter()
                .filter(|id| !before.contains(id))
                .collect();
            let Some(raw) = self.raw_document.as_mut().filter(|_| !emptied.is_empty()) else {
                return;
            };
            for id in emptied {
                let markers = raw
                    .element(id)
                    .and_then(|control| child(control, "sdtContent"))
                    .map_or_else(Vec::new, |content| content.children.clone());
                let place = raw
                    .parent_with_child_position(id)
                    .map(|(parent, at)| (parent.id, at));
                if let Some((parent, at)) = place {
                    if let Some(parent) = raw.element_mut(parent) {
                        parent.children.splice(at..=at, markers);
                    }
                }
                raw.rebuild_index();
            }
        }
    }

    /// Takes the section break out of the paragraph `id`, which goes: the
    /// section after it keeps the headers and footers it showed.
    fn end_no_section(&mut self, id: XmlNodeId) -> Result<(), String> {
        match self.surface_of(id) {
            Some(index) => self.remove_section_break_at_paragraph(index).map(|_| ()),
            None => Ok(()),
        }
    }

    /// Puts the content of the paragraph `id` in front of that of the one
    /// after it, which keeps its mark.
    pub(super) fn move_into_next_paragraph(&mut self, id: XmlNodeId) -> Result<(), String> {
        self.end_no_section(id)?;
        let mut rewrite: rewrite::XmlRewrite = Box::new(move |xml, _| {
            if let Some(next) = next_paragraph(xml, id) {
                let content = take_paragraph(xml, id);
                if let Some(next) = xml.element_mut(next) {
                    let at = usize::from(child(next, "pPr").is_some());
                    next.children.splice(at..at, content);
                }
                xml.rebuild_index();
            }
            Ok(rewrite::CaretAfter::Keep)
        });
        self.rewrite_document_xml(&mut rewrite).map(|_| ())
    }

    /// Of paragraphs above a table whose marks all go, the first stays above
    /// it, with its own mark, when nothing stays of those after it: they are
    /// taken out of `joins`, the paragraphs that join the next one, into
    /// `unjoined`.
    pub(super) fn keep_marks_above_tables(
        &mut self,
        joins: &mut Vec<XmlNodeId>,
        unjoined: &mut HashSet<XmlNodeId>,
        decision: RevisionDecision,
    ) -> Result<(), String> {
        let Some(raw) = self.raw_document.as_ref() else {
            return Ok(());
        };
        let mut pairs = Vec::new();
        for &id in joins.iter().rev() {
            let next = next_paragraph(raw, id).filter(|next| {
                unjoined.contains(next)
                    && (is_above_a_table(raw, *next) || pairs.iter().any(|(into, _)| into == next))
                    && raw
                        .element(*next)
                        .is_some_and(|next| what_goes(next, decision).1)
            });
            if let Some(next) = next {
                pairs.push((id, next));
                unjoined.remove(&next);
                unjoined.insert(id);
            }
        }
        if pairs.is_empty() {
            return Ok(());
        }
        joins.retain(|id| !pairs.iter().any(|(into, _)| into == id));
        for (_, next) in &pairs {
            self.end_no_section(*next)?;
        }
        let mut rewrite: rewrite::XmlRewrite = Box::new(move |xml, _| {
            for &(into, next) in &pairs {
                let content = take_paragraph(xml, next);
                if let Some(into) = xml.element_mut(into) {
                    into.children.extend(content);
                }
                xml.rebuild_index();
            }
            Ok(rewrite::CaretAfter::Keep)
        });
        self.rewrite_document_xml(&mut rewrite).map(|_| ())
    }

    /// Puts what `decision` is still to take out of the paragraphs whose mark
    /// it took before a table into the paragraph before each: an empty one
    /// would be left above the table once the rest is decided too.
    pub(super) fn join_pending_above_tables(
        &mut self,
        paragraphs: &HashSet<XmlNodeId>,
        decision: RevisionDecision,
    ) -> Result<(), String> {
        let Some(raw) = self.raw_document.as_ref() else {
            return Ok(());
        };
        let pending: Vec<XmlNodeId> = paragraphs
            .iter()
            .copied()
            .filter(|&id| {
                paragraph_above_a_table(raw, id)
                    && raw.element(id).is_some_and(|paragraph| {
                        let (goes, _) = what_goes(paragraph, decision);
                        (goes || ends_section(paragraph)) && nothing_stays(paragraph, decision)
                    })
            })
            .collect();
        if pending.is_empty() {
            return Ok(());
        }
        for &id in &pending {
            self.end_no_section(id)?;
        }
        let mut rewrite: rewrite::XmlRewrite = Box::new(move |xml, _| {
            for &id in &pending {
                let Some((parent, at)) = xml.parent_with_child_position(id) else {
                    continue;
                };
                // Between two tables it keeps them apart.
                let before = parent.children[..at]
                    .iter()
                    .rev()
                    .find_map(|node| match node {
                        XmlNode::Element(before) if is_block(before) => Some(before),
                        _ => None,
                    })
                    .filter(|before| local(&before.name) == "p")
                    .map(|before| before.id);
                let Some(before) = before else {
                    continue;
                };
                let content = take_paragraph(xml, id);
                if let Some(before) = xml.element_mut(before) {
                    before.children.extend(content);
                }
                xml.rebuild_index();
            }
            Ok(rewrite::CaretAfter::Keep)
        });
        self.rewrite_document_xml(&mut rewrite).map(|_| ())
    }

    /// The cells that `decision` on the changes left would take out.
    fn cells_leaving(&self, decision: RevisionDecision) -> HashSet<XmlNodeId> {
        fn visit(element: &XmlElement, decision: RevisionDecision, out: &mut HashSet<XmlNodeId>) {
            for node in &element.children {
                let XmlNode::Element(child) = node else {
                    continue;
                };
                if local(&element.name) == "tc" && local(&child.name) == "tcPr" {
                    let leaves = child.children.iter().any(|node| {
                        matches!(node, XmlNode::Element(change)
                            if table_property_revisions::removes_cell(decision, local(&change.name)))
                    });
                    if leaves {
                        out.insert(element.id);
                    }
                }
                visit(child, decision, out);
            }
        }
        let mut cells = HashSet::new();
        if let Some(raw) = self.raw_document.as_ref() {
            visit(raw.root(), decision, &mut cells);
        }
        cells
    }

    fn surface_of(&self, id: XmlNodeId) -> Option<usize> {
        (0..self.paragraph_count())
            .find(|index| self.paragraph(*index).and_then(|p| p.node_id) == Some(id))
    }

    /// Visits each bound table's paragraphs in document order. All tables
    /// use the same index of editable surfaces, including nested stories.
    pub(crate) fn visit_table_paragraphs(&self, mut visit: impl FnMut(XmlNodeId, &[usize])) {
        let mut indices = None;
        let mut paragraphs = Vec::new();
        let _: ControlFlow<()> = self.visit_body_tables(|table| {
            let Some(id) = table.node_id else {
                return ControlFlow::Continue(());
            };
            let indices = indices.get_or_insert_with(|| {
                (0..self.paragraph_count())
                    .filter_map(|index| self.paragraph(index)?.node_id.map(|id| (id, index)))
                    .collect::<HashMap<_, _>>()
            });
            paragraphs.clear();
            for row in &table.rows {
                for cell in &row.cells {
                    collect_row_paragraphs(&cell.blocks, indices, &mut paragraphs, true);
                }
            }
            paragraphs.sort_unstable();
            paragraphs.dedup();
            visit(id, &paragraphs);
            ControlFlow::Continue(())
        });
    }

    /// Cancelling our inserted row must not discard another author's later edits.
    pub(crate) fn row_has_foreign_revisions(
        &self,
        table: usize,
        row: usize,
        author: Option<&str>,
    ) -> bool {
        fn in_xml(element: &XmlElement, author: Option<&str>) -> bool {
            element.attributes.iter().any(|attribute| {
                local(&attribute.name) == "author" && Some(attribute.value.as_str()) != author
            }) || element
                .children
                .iter()
                .any(|node| matches!(node, XmlNode::Element(child) if in_xml(child, author)))
        }
        fn in_mark(mark: &RevisionMark, author: Option<&str>) -> bool {
            mark.author.as_deref() != author
                || mark
                    .insertion
                    .as_deref()
                    .is_some_and(|mark| in_mark(mark, author))
        }
        fn in_blocks(blocks: &[BodyElement], author: Option<&str>) -> bool {
            blocks.iter().any(|block| match block {
                BodyElement::Paragraph(paragraph) => paragraph.runs.iter().any(|run| {
                    run.revision
                        .as_ref()
                        .is_some_and(|mark| in_mark(mark, author))
                        || run
                            .text_box
                            .as_ref()
                            .is_some_and(|text_box| in_blocks(&text_box.blocks, author))
                }),
                BodyElement::Table(table) => table.rows.iter().any(|row| {
                    row.revision
                        .as_deref()
                        .is_some_and(|mark| in_mark(mark, author))
                        || row.cells.iter().any(|cell| in_blocks(&cell.blocks, author))
                }),
                BodyElement::Math(_) => false,
            })
        }
        self.table_by_order(table)
            .and_then(|table| table.rows.get(row))
            .is_some_and(|row| {
                row.node_id
                    .and_then(|node| self.raw_document.as_ref()?.element(node))
                    .is_some_and(|element| in_xml(element, author))
                    || row.cells.iter().any(|cell| in_blocks(&cell.blocks, author))
            })
    }

    pub(crate) fn body_paragraph_is_in_deleted_row(&self, paragraph: usize) -> bool {
        let Some(ParagraphSurface::Body { path }) = self.paragraph_surfaces.get(paragraph) else {
            return false;
        };
        let Some(body) = self.document.as_ref().and_then(|doc| doc.body.as_ref()) else {
            return false;
        };
        let mut blocks = &body.elements;
        let mut entries = path.iter();
        while let Some(PathEntry::Element(index)) = entries.next() {
            let Some(BodyElement::Table(table)) = blocks.get(*index) else {
                break;
            };
            let Some(PathEntry::TableCell { row, cell }) = entries.next() else {
                break;
            };
            let Some(row) = table.rows.get(*row) else {
                break;
            };
            if row
                .revision
                .as_deref()
                .is_some_and(RevisionMark::is_deletion)
            {
                return true;
            }
            let Some(cell) = row.cells.get(*cell) else {
                break;
            };
            blocks = &cell.blocks;
        }
        false
    }

    /// Every row inserted or deleted with changes tracked, in document
    /// order.
    pub fn table_row_revisions(&self) -> Vec<RowRevision> {
        let mut index_of = None;
        let mut out = Vec::new();
        let mut order = 0;
        let _: ControlFlow<()> = self.visit_body_tables(|table| {
            for (row_index, row) in table.rows.iter().enumerate() {
                let Some(mark) = row.revision.as_deref() else {
                    continue;
                };
                let index_of = index_of.get_or_insert_with(|| {
                    (0..self.paragraph_count())
                        .filter_map(|index| Some((self.paragraph(index)?.node_id?, index)))
                        .collect()
                });
                let mut paragraphs = Vec::new();
                for cell in &row.cells {
                    collect_row_paragraphs(&cell.blocks, index_of, &mut paragraphs, true);
                }
                for layer in mark
                    .insertion
                    .iter()
                    .map(Box::as_ref)
                    .chain(std::iter::once(mark))
                {
                    let mut layer = layer.clone();
                    layer.insertion = None;
                    out.push(RowRevision {
                        table: order,
                        row: row_index,
                        mark: layer,
                        paragraphs: paragraphs.clone(),
                    });
                }
            }
            order += 1;
            ControlFlow::Continue(())
        });
        out
    }

    /// Separate OOXML change IDs written for the contents of deleted rows.
    /// Older revisions in those rows are independent of the row deletion.
    pub(crate) fn row_content_deletion_ids(
        &self,
        rows: impl IntoIterator<Item = (usize, usize)>,
    ) -> HashSet<String> {
        let mut ids = HashSet::new();
        let Some(raw) = &self.raw_document else {
            return ids;
        };
        let Some(prefix) = namespace_prefix(raw.root(), ROW_CHANGE_NAMESPACE) else {
            return ids;
        };
        let attribute = format!("{prefix}:row");
        let mut pending = HashMap::<usize, Vec<usize>>::new();
        for (table, row) in rows {
            pending.entry(table).or_default().push(row);
        }
        if pending.is_empty() {
            return ids;
        }
        let mut order = 0;
        let _: ControlFlow<()> = self.visit_body_tables(|table| {
            if let Some(rows) = pending.remove(&order) {
                for row in rows.into_iter().filter_map(|index| table.rows.get(index)) {
                    let Some(id) = row
                        .revision
                        .as_deref()
                        .filter(|mark| mark.is_deletion())
                        .and_then(|mark| mark.id.as_deref())
                    else {
                        continue;
                    };
                    if let Some(element) = row.node_id.and_then(|node_id| raw.element(node_id)) {
                        collect_linked_content_deletions(element, &attribute, id, &mut ids);
                    }
                }
            }
            order += 1;
            if pending.is_empty() {
                ControlFlow::Break(())
            } else {
                ControlFlow::Continue(())
            }
        });
        ids
    }

    /// Marks row `row` of table `table` inserted or deleted (`Some`), or
    /// takes its mark away (`None`), in the model and the XML.
    pub fn set_table_row_revision(
        &mut self,
        table: usize,
        row: usize,
        mark: Option<RevisionMark>,
    ) -> Result<(), String> {
        let node = {
            let row = self
                .table_mut_by_order(table)
                .ok_or_else(|| format!("table {table} was not found"))?
                .rows
                .get_mut(row)
                .ok_or_else(|| format!("row {row} is out of range"))?;
            row.revision = mark.clone().map(Box::new);
            row.node_id
        };
        let (Some(raw), Some(node)) = (self.raw_document.as_mut(), node) else {
            return Ok(());
        };
        let has_tr_pr = raw
            .element(node)
            .is_some_and(|row| child(row, "trPr").is_some());
        if !has_tr_pr {
            if mark.is_none() {
                return Ok(());
            }
            let tr_pr = raw.create_element("w:trPr", Vec::new(), Vec::new());
            let row = raw.element_mut(node).ok_or("the row went missing")?;
            // After `w:tblPrEx`, which comes first in a row.
            let at = row
                .children
                .iter()
                .position(|node| matches!(node, XmlNode::Element(child) if local(&child.name) == "tblPrEx"))
                .map_or(0, |at| at + 1);
            row.children.insert(at, XmlNode::Element(tr_pr));
        }
        // Reuse unchanged XML so extension attributes and original metadata survive.
        let existing: Vec<_> = raw
            .element(node)
            .and_then(|row| child(row, "trPr"))
            .map(|properties| properties.children.clone())
            .unwrap_or_default();
        let mut elements = Vec::new();
        for mark in mark.iter().flat_map(|mark| {
            mark.insertion
                .iter()
                .map(Box::as_ref)
                .chain(std::iter::once(mark))
        }) {
            let name = if mark.is_deletion() { "w:del" } else { "w:ins" };
            if let Some(element) = existing.iter().find_map(|node| match node {
                XmlNode::Element(element)
                    if local(&element.name) == local(name)
                        && [
                            ("id", mark.id.as_deref()),
                            ("author", mark.author.as_deref()),
                            ("date", mark.date.as_deref()),
                            ("dateUtc", mark.date_utc.as_deref()),
                        ]
                        .into_iter()
                        .all(|(name, value)| {
                            element
                                .attributes
                                .iter()
                                .find(|attr| local(&attr.name) == name)
                                .map(|attr| attr.value.as_str())
                                == value
                        }) =>
                {
                    Some(element.clone())
                }
                _ => None,
            }) {
                elements.push(element);
                continue;
            }
            let mut attributes = Vec::new();
            for (name, value) in [
                ("w:id", mark.id.as_deref()),
                ("w:author", mark.author.as_deref()),
                ("w:date", mark.date.as_deref()),
                ("w16du:dateUtc", mark.date_utc.as_deref()),
            ] {
                if let Some(value) = value {
                    attributes.push(XmlAttribute {
                        name: name.into(),
                        value: value.into(),
                    });
                }
            }
            elements.push(raw.create_element(name, attributes, Vec::new()));
        }
        let row = raw.element_mut(node).ok_or("the row went missing")?;
        let Some(XmlNode::Element(tr_pr)) = row
            .children
            .iter_mut()
            .find(|node| matches!(node, XmlNode::Element(child) if local(&child.name) == "trPr"))
        else {
            return Ok(());
        };
        tr_pr.children.retain(
            |node| !matches!(node, XmlNode::Element(child) if matches!(local(&child.name), "ins" | "del")),
        );
        for element in elements {
            // `w:ins` and `w:del` follow the row's other properties and come
            // before `w:trPrChange`.
            let at = tr_pr
                .children
                .iter()
                .position(|node| matches!(node, XmlNode::Element(child) if local(&child.name) == "trPrChange"))
                .unwrap_or(tr_pr.children.len());
            tr_pr.children.insert(at, XmlNode::Element(element));
        }
        Ok(())
    }

    /// A new tracked mark of `kind` from the open revision session.
    pub(crate) fn new_row_revision(&mut self, kind: RevisionKind) -> Option<RevisionMark> {
        let session = self.recording_revision_session()?;
        Some(RevisionMark {
            kind,
            id: Some(self.allocate_revision_id().to_string()),
            author: session.author.clone(),
            date: session.date.clone(),
            date_utc: session.date_utc.clone(),
            insertion: None,
        })
    }

    /// Returns true only when cancelling our insertion can safely remove the row.
    pub(crate) fn track_table_row_deletion(
        &mut self,
        table: usize,
        row: usize,
    ) -> Result<bool, String> {
        Ok(!self
            .track_table_rows_deletion(table, std::iter::once(row))?
            .is_empty())
    }

    /// Records the rows of one selection against one surface index. The
    /// caller removes returned rows after recording the whole selection.
    pub(crate) fn track_table_rows_deletion(
        &mut self,
        table: usize,
        rows: impl IntoIterator<Item = usize>,
    ) -> Result<Vec<usize>, String> {
        let indices = (0..self.paragraph_count())
            .filter(|&index| !self.is_note_paragraph_surface(index))
            .filter_map(|index| Some((self.paragraph(index)?.node_id?, index)))
            .collect();
        let mut cancelled = Vec::new();
        let mut removed_box = false;
        for row in rows {
            if self.track_table_row_deletion_with_indices(table, row, &indices, &mut removed_box)? {
                cancelled.push(row);
            }
        }
        if removed_box {
            self.rebuild_paragraph_surfaces();
        }
        Ok(cancelled)
    }

    fn track_table_row_deletion_with_indices(
        &mut self,
        table: usize,
        row: usize,
        indices: &HashMap<XmlNodeId, usize>,
        removed_box: &mut bool,
    ) -> Result<bool, String> {
        let existing = self
            .table_by_order(table)
            .and_then(|table| table.rows.get(row))
            .ok_or_else(|| format!("row {row} is out of range"))?
            .revision
            .as_deref()
            .cloned();
        if existing.as_ref().is_some_and(RevisionMark::is_deletion) {
            return Ok(false);
        }
        let author = self
            .revision_session()
            .and_then(|session| session.author.clone());
        if existing.as_ref().is_some_and(|mark| mark.author == author)
            && !self.row_has_foreign_revisions(table, row, author.as_deref())
        {
            return Ok(true);
        }
        let mut deletion = self
            .new_row_revision(RevisionKind::Deleted)
            .ok_or("change tracking is not active")?;
        deletion.insertion = existing.map(Box::new);
        self.set_table_row_revision(table, row, Some(deletion.clone()))?;
        *removed_box |= self.track_deleted_row_contents(table, row, &deletion, indices)?;
        Ok(false)
    }

    fn track_deleted_row_contents(
        &mut self,
        table: usize,
        row: usize,
        row_mark: &RevisionMark,
        indices: &HashMap<XmlNodeId, usize>,
    ) -> Result<bool, String> {
        let row_id = row_mark.id.as_deref().ok_or("row deletion has no ID")?;
        let mut paragraphs = Vec::new();
        if let Some(row) = self
            .table_by_order(table)
            .and_then(|table| table.rows.get(row))
        {
            for cell in &row.cells {
                collect_row_paragraphs(&cell.blocks, indices, &mut paragraphs, false);
            }
        }

        let count_boxes = |paragraph: &Paragraph| {
            paragraph
                .runs
                .iter()
                .filter(|run| run.text_box.is_some())
                .count()
        };
        let mut removed_box = false;
        for index in paragraphs {
            let Some(paragraph) = self.paragraph(index) else {
                continue;
            };
            let boxes = count_boxes(paragraph);
            let length = paragraph.runs.iter().map(|run| run.text.len()).sum();
            let had_deleted_mark = paragraph
                .properties
                .as_ref()
                .and_then(|props| props.mark_revision.as_deref())
                .is_some_and(RevisionMark::is_deletion);
            let mut run_mark = row_mark.clone();
            run_mark.id = Some(self.allocate_revision_id().to_string());
            run_mark.insertion = None;
            let text = self.apply_text_deletion_revision(index, 0, length, Some(&run_mark));
            let objects = self.mark_objects_deleted(index, None, Some(&run_mark));
            if text || objects {
                self.sync_paragraph_text_preserving_drawings(index);
            }
            let paragraph_mark = if had_deleted_mark {
                None
            } else {
                self.mark_deleted_paragraph_break_raw(index)?;
                self.paragraph(index)
                    .and_then(|paragraph| paragraph.properties.as_ref())
                    .and_then(|props| props.mark_revision.as_deref())
                    .and_then(|mark| mark.id.clone())
            };
            removed_box |= self
                .paragraph(index)
                .is_some_and(|p| count_boxes(p) < boxes);
            if self.raw_document.is_some() {
                self.edit_paragraph_xml(index, |raw, id| {
                    let attribute = row_change_attribute(raw);
                    let element = raw
                        .element_mut(id)
                        .ok_or("row content paragraph was lost")?;
                    link_content_deletions(
                        element,
                        &attribute,
                        row_id,
                        run_mark.id.as_deref(),
                        paragraph_mark.as_deref(),
                    );
                    Ok(())
                })?;
            }
        }
        Ok(removed_box)
    }

    /// The row revisions a decision with these filters reaches: the row's
    /// XML node, and whether deciding it removes the row.
    pub(crate) fn rows_to_decide(
        &self,
        accept: bool,
        kind_filter: Option<&RevisionKind>,
        id_filter: Option<RevisionIdFilter<'_>>,
        range: Option<(usize, usize)>,
        targets: Option<&RevisionTargets>,
    ) -> Vec<(usize, usize, bool, bool)> {
        let mut nth = Nth::default();
        self.table_row_revisions()
            .into_iter()
            .filter(|revision| {
                let nth = nth.of((
                    revision.paragraphs.first().copied(),
                    row_change_kind(&revision.mark),
                    revision.mark.id.clone(),
                ));
                kind_filter.is_none_or(|kind| kind == &revision.mark.kind)
                    && id_filter.is_none_or(|filter| filter.matches(revision.mark.id.as_deref()))
                    && range.is_none_or(|(start, end)| {
                        revision
                            .paragraphs
                            .iter()
                            .any(|paragraph| (start..=end).contains(paragraph))
                    })
                    && targets.is_none_or(|targets| targets.names_row(revision, nth))
            })
            .map(|revision| {
                let removes = revision.mark.is_deletion() == accept;
                (
                    revision.table,
                    revision.row,
                    removes,
                    revision.mark.is_deletion(),
                )
            })
            .collect()
    }

    /// The XML ids of the tables at the places `orders`.
    pub(super) fn table_nodes(
        &self,
        orders: impl Iterator<Item = usize>,
    ) -> HashMap<usize, XmlNodeId> {
        let orders: HashSet<usize> = orders.collect();
        let mut nodes = HashMap::new();
        if orders.is_empty() {
            return nodes;
        }
        let mut order = 0;
        let _ = self.visit_body_tables(|table| {
            if let Some(id) = table.node_id.filter(|_| orders.contains(&order)) {
                nodes.insert(order, id);
            }
            order += 1;
            ControlFlow::<()>::Continue(())
        });
        nodes
    }

    /// `rows` with the places their tables have now. `nodes` are the ids of
    /// the tables at the places they had; the rows of a table that is gone are
    /// left out.
    pub(super) fn rows_at_nodes(
        &self,
        rows: Vec<(usize, usize, bool, bool)>,
        nodes: &HashMap<usize, XmlNodeId>,
    ) -> Vec<(usize, usize, bool, bool)> {
        if rows.is_empty() {
            return rows;
        }
        let mut places = HashMap::new();
        let mut order = 0;
        let _ = self.visit_body_tables(|table| {
            if let Some(id) = table.node_id {
                places.insert(id, order);
            }
            order += 1;
            ControlFlow::<()>::Continue(())
        });
        rows.into_iter()
            .filter_map(|(table, row, removes, deletion)| {
                let table = match nodes.get(&table) {
                    Some(id) => *places.get(id)?,
                    None => table,
                };
                Some((table, row, removes, deletion))
            })
            .collect()
    }

    /// Decides the row revisions `rows_to_decide` found, last row first so
    /// the others keep their places.
    pub(crate) fn decide_rows(
        &mut self,
        rows: Vec<(usize, usize, bool, bool)>,
    ) -> Result<usize, String> {
        let count = rows.len();
        let comments_before = (!self.comments.is_empty()
            && rows.iter().any(|(_, _, removes, _)| *removes))
        .then(|| self.comment_anchor_ids());
        let mut grouped = std::collections::BTreeMap::<_, Vec<_>>::new();
        for (table, row, removes, deletion) in rows {
            grouped
                .entry((table, row))
                .or_default()
                .push((removes, deletion));
        }
        // A row-only rejection must also reject the cell changes recorded
        // with it. Earlier edits, even by the same author in the same
        // session, carry their own IDs and have no link to this row change.
        let restored_rows = grouped.iter().filter_map(|(&row, decisions)| {
            (!decisions.iter().any(|&(removes, _)| removes)
                && decisions.iter().any(|&(_, deletion)| deletion))
            .then_some(row)
        });
        let ids = self.row_content_deletion_ids(restored_rows);
        if !ids.is_empty() {
            self.apply_revision_decision(
                RevisionDecision::Reject,
                Some(RevisionKind::Deleted),
                None,
                None,
                Some(RevisionIdFilter::Set(&ids)),
                None,
                false,
            )?;
        }
        for ((table, row), decisions) in grouped.into_iter().rev() {
            if decisions.iter().any(|(removes, _)| *removes) {
                if self
                    .table_by_order(table)
                    .is_some_and(|table| table.rows.len() == 1)
                {
                    let mut selection = None;
                    let mut context = crate::commands::CommandContext::new(self, &mut selection);
                    crate::commands::delete_table::DeleteTableCommand::new(table)
                        .apply_untracked(&mut context)
                        .map_err(|error| error.to_string())?;
                } else {
                    let decision = match decisions.iter().any(|&(removes, is)| removes && is) {
                        true => RevisionDecision::Accept,
                        false => RevisionDecision::Reject,
                    };
                    let leaving = self.cells_leaving(decision);
                    self.delete_table_row_beside(table, row, &leaving)?;
                }
            } else {
                let mut mark = self
                    .table_by_order(table)
                    .and_then(|table| table.rows.get(row))
                    .and_then(|row| row.revision.as_deref())
                    .cloned();
                for (_, deletion) in decisions {
                    mark = match mark {
                        Some(mut mark) if mark.is_deletion() && !deletion => {
                            mark.insertion = None;
                            Some(mark)
                        }
                        Some(mark) if mark.is_deletion() => mark.insertion.map(|mark| *mark),
                        _ => None,
                    };
                }
                self.set_table_row_revision(table, row, mark)?;
            }
        }
        if let Some(comments_before) = comments_before {
            let orphaned = comments_before.removed_after(&self.comment_anchor_ids());
            crate::commands::snapshot_edit::delete_orphaned_comments(self, &orphaned)?;
        }
        Ok(count)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::word_document::review_tools::tests::docx_with_body;
    use futures::executor;

    fn table_document() -> WordDocument {
        let body = r#"<w:p><w:r><w:t>Before</w:t></w:r></w:p>
<w:tbl><w:tblPr/><w:tblGrid><w:gridCol w:w="2000"/></w:tblGrid>
<w:tr><w:tc><w:p><w:r><w:t>one</w:t></w:r></w:p></w:tc></w:tr>
<w:tr><w:trPr><w:ins w:id="5" w:author="Ann" w:date="2026-01-01T00:00:00Z"/></w:trPr><w:tc><w:p><w:r><w:t>two</w:t></w:r></w:p></w:tc></w:tr>
<w:tr><w:trPr><w:del w:id="6" w:author="Bob"/></w:trPr><w:tc><w:p><w:r><w:t>three</w:t></w:r></w:p></w:tc></w:tr>
</w:tbl><w:p/>"#;
        executor::block_on(WordDocument::load(
            &docx_with_body(body),
            &Options::default(),
        ))
        .unwrap()
    }

    fn row_texts(document: &WordDocument) -> Vec<String> {
        document
            .table_by_order(0)
            .unwrap()
            .rows
            .iter()
            .map(|row| {
                row.cells
                    .iter()
                    .flat_map(|cell| cell.blocks.iter())
                    .filter_map(|block| match block {
                        BodyElement::Paragraph(paragraph) => Some(
                            paragraph
                                .runs
                                .iter()
                                .map(|run| run.text.as_str())
                                .collect::<String>(),
                        ),
                        _ => None,
                    })
                    .collect()
            })
            .collect()
    }

    #[test]
    fn row_revisions_are_listed_with_their_paragraphs() {
        let document = table_document();
        let rows = document.table_row_revisions();
        assert_eq!(rows.len(), 2);
        assert_eq!(
            (rows[0].row, rows[0].mark.kind.clone()),
            (1, RevisionKind::Inserted)
        );
        assert_eq!(rows[0].mark.author.as_deref(), Some("Ann"));
        assert_eq!(
            document.paragraph(rows[0].paragraphs[0]).unwrap().runs[0].text,
            "two"
        );
        assert_eq!(
            (rows[1].row, rows[1].mark.kind.clone()),
            (2, RevisionKind::Deleted)
        );
    }

    #[test]
    fn accepting_all_keeps_the_insertion_and_drops_the_deletion() {
        let mut document = table_document();
        document
            .decide_revisions(true, None, None, None, None, None)
            .unwrap();
        assert_eq!(row_texts(&document), ["one", "two"]);
        assert!(document.table_row_revisions().is_empty());
        let saved = document.export_docx().unwrap();
        let reloaded = executor::block_on(WordDocument::load(&saved, &Options::default())).unwrap();
        assert_eq!(row_texts(&reloaded), ["one", "two"]);
        assert!(reloaded.table_row_revisions().is_empty());
    }

    #[test]
    fn rejecting_one_row_by_its_id_takes_only_that_row_out() {
        let mut document = table_document();
        document
            .decide_revisions(
                false,
                None,
                None,
                None,
                Some(RevisionIdFilter::One("5")),
                None,
            )
            .unwrap();
        assert_eq!(row_texts(&document), ["one", "three"]);
        let left = document.table_row_revisions();
        assert_eq!(left.len(), 1);
        assert_eq!(left[0].mark.kind, RevisionKind::Deleted);
        // Rejecting the deletion keeps the row and takes its mark away.
        document
            .decide_revisions(false, None, None, None, None, None)
            .unwrap();
        assert_eq!(row_texts(&document), ["one", "three"]);
        let saved = document.export_docx().unwrap();
        let reloaded = executor::block_on(WordDocument::load(&saved, &Options::default())).unwrap();
        assert!(reloaded.table_row_revisions().is_empty());
        assert_eq!(row_texts(&reloaded), ["one", "three"]);
    }

    #[test]
    fn rows_inserted_or_deleted_with_changes_tracked_are_marked() {
        use crate::commands::table_structure::{TableStructureCommand, TableStructureOp};
        use crate::commands::{CommandContext, CommandExecutor};
        let mut document = table_document();
        document.set_revision_session(Some(RevisionSession {
            author: Some("Dee".into()),
            date: Some("2026-02-03T00:00:00Z".into()),
            date_utc: None,
        }));
        let mut executor = CommandExecutor::new();
        let mut selection = None;
        let mut run = |document: &mut WordDocument, op| {
            let mut ctx = CommandContext::new(document, &mut selection);
            executor
                .execute(Box::new(TableStructureCommand::new(0, op)), &mut ctx)
                .unwrap();
        };
        // Below "one": a new row, an insertion by Dee.
        run(
            &mut document,
            TableStructureOp::InsertRow {
                row_index: 1,
                template_row: Some(0),
            },
        );
        let rows = document.table_row_revisions();
        let new = rows.iter().find(|row| row.row == 1).unwrap();
        assert_eq!(new.mark.kind, RevisionKind::Inserted);
        assert_eq!(new.mark.author.as_deref(), Some("Dee"));
        // "one" deleted: it stays, marked.
        run(&mut document, TableStructureOp::DeleteRow { row_index: 0 });
        assert_eq!(row_texts(&document).len(), 4);
        assert_eq!(
            document.table_row_revisions()[0].mark.kind,
            RevisionKind::Deleted
        );
        // The inserted row deleted again simply goes.
        run(&mut document, TableStructureOp::DeleteRow { row_index: 1 });
        assert_eq!(row_texts(&document), ["one", "two", "three"]);
        // Accepting everything leaves the rows a reader sees.
        document
            .decide_revisions(true, None, None, None, None, None)
            .unwrap();
        assert_eq!(row_texts(&document), ["two"]);
    }

    #[test]
    fn overlapping_row_deletion_and_repeated_noop_support_undo_redo_and_rebuild() {
        use crate::commands::table_structure::{TableStructureCommand, TableStructureOp};
        use crate::commands::{CommandContext, CommandExecutor};
        for whole_table in [false, true] {
            let mut document = table_document();
            document.set_revision_session(Some(RevisionSession {
                author: Some("Dee".into()),
                date: Some("2026-02-03T00:00:00Z".into()),
                date_utc: Some("2026-02-03T00:00:00Z".into()),
            }));
            let mut executor = CommandExecutor::new();
            let mut selection = None;
            for _ in 0..2 {
                let command: Box<dyn crate::commands::Command> = if whole_table {
                    Box::new(crate::commands::delete_table::DeleteTableCommand::new(0))
                } else {
                    Box::new(TableStructureCommand::new(
                        0,
                        TableStructureOp::DeleteRow { row_index: 1 },
                    ))
                };
                executor
                    .execute(
                        command,
                        &mut CommandContext::new(&mut document, &mut selection),
                    )
                    .unwrap();
            }
            assert_eq!(
                document
                    .table_row_revisions()
                    .iter()
                    .filter(|row| row.row == 1)
                    .count(),
                2
            );
            for _ in 0..2 {
                assert!(executor
                    .undo(&mut CommandContext::new(&mut document, &mut selection))
                    .unwrap());
            }
            assert_eq!(document.table_row_revisions().len(), 2);
            for _ in 0..2 {
                assert!(executor
                    .redo(&mut CommandContext::new(&mut document, &mut selection))
                    .unwrap());
            }
            // A later structural rewrite must preserve both marks and their authors.
            executor
                .execute(
                    Box::new(TableStructureCommand::new(
                        0,
                        TableStructureOp::InsertRow {
                            row_index: 0,
                            template_row: None,
                        },
                    )),
                    &mut CommandContext::new(&mut document, &mut selection),
                )
                .unwrap();
            let bytes = document.export_docx().unwrap();
            let loaded =
                executor::block_on(WordDocument::load(&bytes, &Options::default())).unwrap();
            assert!(loaded
                .table_row_revisions()
                .iter()
                .filter(|row| row.mark.author.as_deref() == Some("Dee"))
                .all(|row| row.mark.date_utc.as_deref() == Some("2026-02-03T00:00:00Z")));
            let marks: Vec<_> = loaded
                .table_row_revisions()
                .into_iter()
                .filter(|row| row.row == 2)
                .map(|row| (row.mark.kind, row.mark.author))
                .collect();
            assert_eq!(
                marks,
                vec![
                    (RevisionKind::Inserted, Some("Ann".into())),
                    (RevisionKind::Deleted, Some("Dee".into()))
                ]
            );
        }
    }

    #[test]
    fn a_row_mark_is_written_into_the_row_properties() {
        let mut document = table_document();
        document
            .set_table_row_revision(
                0,
                0,
                Some(RevisionMark {
                    kind: RevisionKind::Inserted,
                    id: Some("9".into()),
                    author: Some("Cy".into()),
                    date: None,
                    date_utc: None,
                    insertion: None,
                }),
            )
            .unwrap();
        let saved = document.export_docx().unwrap();
        let reloaded = executor::block_on(WordDocument::load(&saved, &Options::default())).unwrap();
        let rows = reloaded.table_row_revisions();
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[0].mark.author.as_deref(), Some("Cy"));
    }

    /// A decision keeps the paragraphs it walks for undo unless it may take
    /// one out: a mark with nothing to join only loses its change, but the
    /// paragraph above a table may then go, emptied. A cell's last
    /// paragraph never does.
    #[test]
    fn a_mark_with_nothing_to_join_keeps_its_paragraph_scope_unless_above_a_table() {
        const CHANGE: &str = r#"w:author="A" w:date="2026-01-01T00:00:00Z""#;
        let marked = |text: &str| {
            format!(
                r#"<w:p><w:pPr><w:rPr><w:ins w:id="90" {CHANGE}/></w:rPr></w:pPr><w:r><w:t>{text}</w:t></w:r></w:p>"#
            )
        };
        let plain = |text: &str| format!("<w:p><w:r><w:t>{text}</w:t></w:r></w:p>");
        let table = |cell: &str| {
            format!(
                r#"<w:tbl><w:tblGrid><w:gridCol w:w="4000"/></w:tblGrid><w:tr><w:tc>{cell}</w:tc></w:tr></w:tbl>"#
            )
        };
        let load = |body: &str| {
            executor::block_on(WordDocument::load(
                &docx_with_body(body),
                &Options::default(),
            ))
            .unwrap()
        };
        let scope = |document: &WordDocument, index: usize| {
            document.revision_decision_scope(false, None, Some(index), Some(index), None, None)
        };
        let in_cell = load(&[table(&[plain("A"), marked("B")].concat()), plain("End")].concat());
        assert_eq!(scope(&in_cell, 1), EditScope::Paragraphs(Some((1, 1))));
        let above_table = load(&[marked("B"), table(&plain("Cell")), plain("End")].concat());
        assert_eq!(scope(&above_table, 0), EditScope::Document);
    }
}
