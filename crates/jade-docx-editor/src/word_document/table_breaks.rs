//! A section break typed in a table cell splits the table: the break ends
//! its section on an empty paragraph between the two halves, or in front of
//! the table from its first row ([`WordDocument::insert_section_break_at`]).
//! Deleting that paragraph's mark — rejecting it as tracked, say — takes the
//! paragraph and its section out, and the halves become one table again, as
//! Word joins two tables that share a grid once nothing is left between them.

use super::review_tools::local;
use super::section_revisions::same_markup;
use super::*;

/// The `w:tblPr` and `w:tblGrid` of a raw `w:tbl`: what its rows are laid
/// out by.
fn table_layout(table: &XmlElement) -> Vec<&XmlElement> {
    table
        .children
        .iter()
        .filter_map(|node| match node {
            XmlNode::Element(element) if matches!(local(&element.name), "tblPr" | "tblGrid") => {
                Some(element)
            }
            _ => None,
        })
        .collect()
}

/// Whether a child of the break paragraph can go with it: its properties,
/// a run the decision emptied, a proofing mark, or a bookmark, which moves
/// on to the table after it.
fn leaves_with_the_break(node: &XmlNode) -> bool {
    match node {
        XmlNode::Element(element) => match local(&element.name) {
            "pPr" | "proofErr" => true,
            "r" => element.children.iter().all(
                |child| matches!(child, XmlNode::Element(child) if local(&child.name) == "rPr"),
            ),
            _ => is_bookmark(node),
        },
        _ => true,
    }
}

fn is_bookmark(node: &XmlNode) -> bool {
    matches!(node, XmlNode::Element(element)
        if matches!(local(&element.name), "bookmarkStart" | "bookmarkEnd"))
}

/// Content controls and custom XML, which can wrap rows, cells and blocks.
fn is_wrapper(element: &XmlElement) -> bool {
    matches!(local(&element.name), "sdt" | "sdtContent" | "customXml")
}

/// The first child of `element` named `name`, looking inside wrappers.
fn first_wrapped<'a>(element: &'a XmlElement, name: &str) -> Option<&'a XmlElement> {
    element.children.iter().find_map(|node| match node {
        XmlNode::Element(child) if local(&child.name) == name => Some(child),
        XmlNode::Element(child) if is_wrapper(child) => first_wrapped(child, name),
        _ => None,
    })
}

/// The first paragraph or table in `element`, looking inside wrappers, with
/// the element holding it and its place there.
fn first_block(element: &XmlElement) -> Option<(&XmlElement, usize, &XmlElement)> {
    element
        .children
        .iter()
        .enumerate()
        .find_map(|(index, node)| match node {
            XmlNode::Element(child) if matches!(local(&child.name), "p" | "tbl") => {
                Some((element, index, child))
            }
            XmlNode::Element(child) if is_wrapper(child) => first_block(child),
            _ => None,
        })
}

/// Where bookmarks go at the start of raw `w:tbl` `table`: in its first
/// cell's first paragraph after its properties, or in front of a table
/// that opens the cell. `None` when the first cell holds neither.
fn bookmark_place(table: &XmlElement) -> Option<(XmlNodeId, usize)> {
    let cell = first_wrapped(first_wrapped(table, "tr")?, "tc")?;
    let (parent, index, block) = first_block(cell)?;
    if local(&block.name) == "tbl" {
        return Some((parent.id, index));
    }
    let properties = block
        .children
        .iter()
        .take_while(
            |node| matches!(node, XmlNode::Element(element) if local(&element.name) == "pPr"),
        )
        .count();
    Some((block.id, properties))
}

impl WordDocument {
    /// Where deleting the mark of paragraph `index` takes the paragraph out
    /// rather than joining it with the next one: its body index, and whether
    /// the tables on either side join. That is a top-level paragraph ending
    /// a section, in front of a table, with no table before it or one of the
    /// same layout. Between tables that do not share one it is `None`: the
    /// paragraph stays, so the rows keep their own grid.
    ///
    /// Between compatible tables, the decision can empty the paragraph
    /// before removing it. Before a single table, only a properties-only
    /// paragraph qualifies: a revision on an ordinary paragraph can carry
    /// an existing section boundary.
    fn table_break_at(&self, index: usize) -> Option<(usize, bool)> {
        let Some(ParagraphSurface::Body { path }) = self.paragraph_surfaces.get(index) else {
            return None;
        };
        let [PathEntry::Element(body_index)] = path.as_slice() else {
            return None;
        };
        let body_index = *body_index;
        let elements = &self.document.as_ref()?.body.as_ref()?.elements;
        let BodyElement::Paragraph(paragraph) = elements.get(body_index)? else {
            return None;
        };
        paragraph.properties.as_ref()?.section.as_ref()?;
        let raw = self.raw_document.as_ref()?;
        let BodyElement::Table(next) = elements.get(body_index + 1)? else {
            return None;
        };
        match body_index
            .checked_sub(1)
            .and_then(|before| elements.get(before))
        {
            Some(BodyElement::Table(previous)) => {
                let layout = |table: &Table| table.node_id.and_then(|id| raw.element(id));
                let (previous, next) = (layout(previous)?, layout(next)?);
                let (a, b) = (table_layout(previous), table_layout(next));
                let attributes = |table: &XmlElement| {
                    table
                        .attributes
                        .iter()
                        .map(|attribute| (attribute.name.clone(), attribute.value.clone()))
                        .collect::<Vec<_>>()
                };
                let joinable = attributes(previous) == attributes(next)
                    && a.len() == b.len()
                    && a.iter().zip(&b).all(|(a, b)| same_markup(a, b));
                joinable.then_some((body_index, true))
            }
            _ => raw
                .element(paragraph.node_id?)?
                .children
                .iter()
                .all(|node| {
                    matches!(node, XmlNode::Element(element) if local(&element.name) == "pPr")
                })
                .then_some((body_index, false)),
        }
    }

    /// Whether deleting the mark of paragraph `index` takes it out with its
    /// section ([`Self::remove_table_break`]) rather than joining it with the
    /// next paragraph.
    pub(super) fn mark_deletion_removes_table_break(&self, index: usize) -> bool {
        self.table_break_at(index).is_some()
    }

    /// Takes out the section break paragraph `index` in front of a table,
    /// with its section (the following one keeps the headers and footers
    /// it showed), and joins the tables on either side into the first: its
    /// rows, then the second's, each keeping its properties. Its bookmarks
    /// move to the start of the table after it, as Word moves them.
    ///
    /// A paragraph still holding text or other content, or bookmarks with
    /// no paragraph or table opening the next table's first cell, stays with its
    /// section, as a mark that cannot join what follows it does: only the
    /// mark's change goes, which the caller has already taken out.
    ///
    /// Everything that can fail is checked before the first change, and the
    /// review decision calling this puts the document back if it fails.
    pub(super) fn remove_table_break(&mut self, index: usize) -> Result<(), String> {
        let (body_index, join) = self
            .table_break_at(index)
            .ok_or("the section break is not in front of a table")?;
        let (paragraph_id, first_id, second_id) = {
            let elements = self
                .document
                .as_ref()
                .and_then(|document| document.body.as_ref())
                .map(|body| &body.elements)
                .ok_or("document body is unavailable")?;
            let id = |index: usize| match elements.get(index) {
                Some(BodyElement::Paragraph(paragraph)) => paragraph.node_id,
                Some(BodyElement::Table(table)) => table.node_id,
                _ => None,
            };
            (
                id(body_index),
                join.then(|| id(body_index - 1)).flatten(),
                id(body_index + 1),
            )
        };
        let mut bookmarks_to = None;
        if let Some(raw) = self.raw_document.as_ref() {
            let paragraph = paragraph_id
                .and_then(|id| raw.element(id))
                .ok_or("section break paragraph has no XML")?;
            if !paragraph.children.iter().all(leaves_with_the_break) {
                return Ok(());
            }
            let second = second_id
                .and_then(|id| raw.element(id))
                .ok_or("table XML is unavailable")?;
            if paragraph.children.iter().any(is_bookmark) {
                // With nowhere to put them, the paragraph stays.
                let Some(place) = bookmark_place(second) else {
                    return Ok(());
                };
                bookmarks_to = Some(place);
            }
            if join && first_id.and_then(|id| raw.element(id)).is_none() {
                return Err("the tables to join have no XML".into());
            }
        }

        self.remove_section_break_at_paragraph(index)?;
        if let Some(raw) = self.raw_document.as_mut() {
            let paragraph_id = paragraph_id.ok_or("section break paragraph has no XML")?;
            let path = raw
                .path(paragraph_id)
                .ok_or("section break paragraph is not indexed")?;
            let XmlNode::Element(paragraph) =
                raw.remove_node(&path).map_err(|error| error.to_string())?
            else {
                return Err("section break paragraph is not an element".into());
            };
            if let Some((to, at)) = bookmarks_to {
                let bookmarks: Vec<XmlNode> =
                    paragraph.children.into_iter().filter(is_bookmark).collect();
                raw.insert_nodes_preserving_ids(to, at, bookmarks)
                    .map_err(|error| error.to_string())?;
            }
            if let (true, Some(first_id), Some(second_id)) = (join, first_id, second_id) {
                let rows: Vec<usize> = raw
                    .element(second_id)
                    .ok_or("table XML is unavailable")?
                    .children
                    .iter()
                    .enumerate()
                    .filter(|(_, node)| {
                        !matches!(node, XmlNode::Element(element)
                            if matches!(local(&element.name), "tblPr" | "tblGrid"))
                    })
                    .map(|(index, _)| index)
                    .collect();
                // The rows keep their ids, so the model's bindings hold.
                let rows = raw
                    .remove_child_nodes(second_id, &rows)
                    .map_err(|error| error.to_string())?;
                let end = raw
                    .element(first_id)
                    .ok_or("table XML is unavailable")?
                    .children
                    .len();
                raw.insert_nodes_preserving_ids(first_id, end, rows)
                    .map_err(|error| error.to_string())?;
                let path = raw.path(second_id).ok_or("table XML is not indexed")?;
                raw.remove_node(&path).map_err(|error| error.to_string())?;
            }
        }

        let document = self
            .document_mut()
            .ok_or_else(|| "document is unavailable".to_string())?;
        let body = document
            .body
            .as_mut()
            .ok_or_else(|| "document body is unavailable".to_string())?;
        body.elements.remove(body_index);
        if join {
            let BodyElement::Table(second) = body.elements.remove(body_index) else {
                return Err("the second table is unavailable".into());
            };
            let Some(BodyElement::Table(first)) = body.elements.get_mut(body_index - 1) else {
                return Err("the first table is unavailable".into());
            };
            first.rows.extend(second.rows);
        }
        Self::rebuild_section_ranges(document);
        self.rebuild_paragraph_surfaces();
        if let Some(first_id) = first_id {
            self.refresh_table_paragraph_properties_by_id(first_id);
        }
        Ok(())
    }
}
