//! Keeps an authored table's grid separate from the text and objects on the
//! clipboard. During paste the destination paragraphs bring their own XML and
//! package relationships into the grid.

use super::{BodyElement, ParagraphSurface, PathEntry, Table, TableCellRectangle, WordDocument};
use crate::commands::snapshot_edit::SnapshotEditCommand;
use crate::docx_xml::{DocxXmlDocument, XmlElement, XmlNode, XmlNodeId};
use jade_docx_reader::docx_xml::attach_table_xml_ids;

/// A copied table and its nested grids, with slots for the pasted paragraphs.
#[derive(Clone, Debug)]
pub struct NestedTableClipboard {
    table: Table,
    grid: XmlElement,
    paragraphs: usize,
}

impl PartialEq for NestedTableClipboard {
    fn eq(&self, other: &Self) -> bool {
        format!("{self:?}") == format!("{other:?}")
    }
}

impl NestedTableClipboard {
    /// Number of copied body paragraphs, including paragraphs in nested cells.
    pub fn paragraph_count(&self) -> usize {
        self.paragraphs
    }

    /// Replaces consecutive pasted paragraphs with the copied grid as one edit.
    /// The paragraph sequence and existing XML node IDs stay the same.
    pub fn wrap_paragraphs(&self, first: usize) -> SnapshotEditCommand {
        let clip = self.clone();
        SnapshotEditCommand::new("paste_nested_table", move |document| {
            clip.wrap(document, first)
        })
    }

    fn wrap(&self, document: &mut WordDocument, first: usize) -> Result<(), String> {
        let end = first
            .checked_add(self.paragraphs)
            .ok_or("table paragraph range is too large")?;
        let Some(ParagraphSurface::Body { path }) = document.paragraph_surfaces.get(first) else {
            return Err("the pasted table needs body paragraphs".into());
        };
        let path = path.clone();
        let Some((PathEntry::Element(start), container)) = path.split_last() else {
            return Err("the first pasted paragraph has no container".into());
        };
        let start = *start;
        let mut ids = Vec::with_capacity(self.paragraphs);
        for (offset, index) in (first..end).enumerate() {
            let Some(ParagraphSurface::Body { path }) = document.paragraph_surfaces.get(index)
            else {
                return Err("a pasted paragraph is missing".into());
            };
            if path.split_last() != Some((&PathEntry::Element(start + offset), container)) {
                return Err("the pasted paragraphs are not siblings".into());
            }
            let id = document
                .paragraph(index)
                .and_then(|p| p.node_id)
                .ok_or("a pasted paragraph has no XML")?;
            ids.push(id);
        }

        let mut block = BodyElement::from_table(self.table.clone());
        if let Some(styles) = &document.styles_part {
            WordDocument::apply_table_styles_to_elements(std::slice::from_mut(&mut block), styles);
        }
        let raw = document
            .raw_document
            .as_mut()
            .ok_or("the destination has no round-trip XML")?;
        let parent = raw
            .parent_id(ids[0])
            .ok_or("the pasted paragraphs have no XML parent")?;
        let parent_element = raw
            .element(parent)
            .ok_or("the pasted paragraphs' XML parent is missing")?;
        if !matches!(parent_element.name.as_str(), "w:body" | "w:tc") {
            return Err("the pasted table must be in the body or a table cell".into());
        }
        let positions: Vec<_> = ids
            .iter()
            .map(|&id| {
                let xml_path = raw.path(id)?;
                (raw.parent_id(id)? == parent)
                    .then(|| xml_path.as_slice().last().copied())
                    .flatten()
            })
            .collect::<Option<_>>()
            .ok_or("the pasted paragraphs do not share an XML parent")?;
        if positions.windows(2).any(|pair| pair[0] >= pair[1]) {
            return Err("the pasted paragraphs are out of XML order".into());
        }

        let detached = raw
            .remove_child_nodes(parent, &positions)
            .map_err(|error| error.to_string())?;
        let mut paragraphs = detached.into_iter();
        let mut grid = self.grid.clone();
        paste_grid(raw, &mut grid, &mut paragraphs)?;
        let grid_id = grid.id;
        raw.insert_node_preserving_ids(parent, positions[0], XmlNode::Element(grid))
            .map_err(|error| error.to_string())?;
        // Bind only the new table. Unrelated paragraphs keep their existing
        // bindings and the pasted objects still use the destination package.
        let raw = document
            .raw_document
            .take()
            .ok_or("the destination XML is missing")?;
        let result = (|| {
            let doc = document
                .document_mut()
                .ok_or("the destination has no document")?;
            let body = doc.body.as_mut().ok_or("the destination has no body")?;
            let (siblings, _) =
                WordDocument::locate_paragraph_container_mut(&mut body.elements, &path)
                    .ok_or("the pasted paragraphs' container is missing")?;
            let mut paragraphs = siblings.drain(start..start + self.paragraphs);
            let BodyElement::Table(table) = &mut block else {
                unreachable!("the fragment stores a table")
            };
            fill_table(table, &mut paragraphs);
            drop(paragraphs);
            let grid = raw.element(grid_id).ok_or("the pasted table has no XML")?;
            attach_table_xml_ids(table, grid, &raw);
            siblings.insert(start, block);
            WordDocument::rebuild_section_ranges(doc);
            Ok::<(), String>(())
        })();
        document.raw_document = Some(raw);
        result?;
        document.rebuild_paragraph_surfaces();
        Ok(())
    }
}

impl WordDocument {
    /// Captures a full rectangular table containing another table. Cell
    /// contents are taken separately by the clipboard's ordinary text path.
    pub fn copy_nested_table(
        &self,
        rectangle: &TableCellRectangle,
    ) -> Option<NestedTableClipboard> {
        let source = rectangle.table(self)?;
        if rectangle.cells().len() != source.rows.iter().map(|row| row.cells.len()).sum::<usize>() {
            return None;
        }
        let mut table = source.clone();
        let (paragraphs, nested) = empty_table(&mut table)?;
        if !nested || paragraphs == 0 || paragraphs != rectangle.paragraphs(self).count() {
            return None;
        }
        let mut slots = 0;
        let grid = copy_grid(
            self.raw_document.as_ref()?.element(source.node_id?)?,
            &mut slots,
        )?;
        (slots == paragraphs).then_some(NestedTableClipboard {
            table,
            grid,
            paragraphs,
        })
    }
}

fn empty_table(table: &mut Table) -> Option<(usize, bool)> {
    let mut paragraphs = 0;
    let mut nested = false;
    table.resolved_style = None;
    for row in &mut table.rows {
        row.revision = None;
        for cell in &mut row.cells {
            if cell.blocks.is_empty() {
                return None;
            }
            for block in &mut cell.blocks {
                match block {
                    BodyElement::Paragraph(paragraph) => {
                        paragraph.runs.clear();
                        paragraph.properties = None;
                        paragraph.node_id = None;
                        paragraph.comment_ranges.clear();
                        paragraph.comment_markers.clear();
                        paragraphs += 1;
                    }
                    BodyElement::Table(table) => {
                        let (count, _) = empty_table(table)?;
                        paragraphs += count;
                        nested = true;
                    }
                    BodyElement::Math(_) => return None,
                }
            }
        }
    }
    Some((paragraphs, nested))
}

// Keep authored widths, styles, borders, and cell geometry. The actual
// paragraph content (including relationships) is taken from the destination.
fn copy_grid(source: &XmlElement, slots: &mut usize) -> Option<XmlElement> {
    let allowed: &[&str] = match source.name.as_str() {
        "w:tbl" => &["w:tblPr", "w:tblGrid", "w:tr"],
        "w:tr" => &["w:tblPrEx", "w:trPr", "w:tc"],
        "w:tc" => &["w:tcPr", "w:p", "w:tbl"],
        _ => return None,
    };
    let mut children = Vec::new();
    for node in &source.children {
        let child = match node {
            XmlNode::Text(text) if text.trim().is_empty() => continue,
            XmlNode::Element(child) if allowed.contains(&child.name.as_str()) => child,
            _ => return None,
        };
        let child = match child.name.as_str() {
            "w:p" => {
                *slots += 1;
                XmlElement {
                    id: XmlNodeId::new(0),
                    name: String::from("w:p"),
                    attributes: Vec::new(),
                    children: Vec::new(),
                }
            }
            "w:tbl" | "w:tr" | "w:tc" => copy_grid(child, slots)?,
            _ => copy_grid_properties(child),
        };
        children.push(XmlNode::Element(child));
    }
    Some(XmlElement {
        id: XmlNodeId::new(0),
        name: source.name.clone(),
        attributes: source.attributes.clone(),
        children,
    })
}

fn copy_grid_properties(source: &XmlElement) -> XmlElement {
    let mut properties = source.clone();
    properties.children.retain(|node| {
        !matches!(node, XmlNode::Element(child) if child.name.ends_with("Change")
            || matches!(child.name.as_str(), "w:ins" | "w:del" | "w:cellIns" | "w:cellDel" | "w:cellMerge"))
    });
    properties
}

fn paste_grid(
    document: &mut DocxXmlDocument,
    grid: &mut XmlElement,
    paragraphs: &mut impl Iterator<Item = XmlNode>,
) -> Result<(), String> {
    grid.id = document.allocate_node_id();
    for child in &mut grid.children {
        if let XmlNode::Element(element) = child {
            if element.name == "w:p" {
                *child = paragraphs
                    .next()
                    .ok_or("the copied table has too many paragraph slots")?;
            } else {
                paste_grid(document, element, paragraphs)?;
            }
        }
    }
    Ok(())
}

fn fill_table(table: &mut Table, paragraphs: &mut impl Iterator<Item = BodyElement>) {
    for block in table
        .rows
        .iter_mut()
        .flat_map(|row| &mut row.cells)
        .flat_map(|cell| &mut cell.blocks)
    {
        match block {
            BodyElement::Paragraph(_) => {
                *block = paragraphs.next().expect("matching paragraph slots")
            }
            BodyElement::Table(table) => fill_table(table, paragraphs),
            BodyElement::Math(_) => {
                unreachable!("clipboard templates only contain paragraphs and tables")
            }
        }
    }
}
