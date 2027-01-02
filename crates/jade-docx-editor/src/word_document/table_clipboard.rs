//! Keeps an authored table's grid separate from the text and objects on the
//! clipboard. During paste the destination paragraphs bring their own XML and
//! package relationships into the grid.

use super::{BodyElement, ParagraphSurface, PathEntry, Table, TableCellRectangle, WordDocument};
use crate::commands::snapshot_edit::SnapshotEditCommand;
use crate::docx_xml::{DocxXmlDocument, XmlAttribute, XmlElement, XmlNode, XmlNodeId};
use jade_docx_reader::docx_xml::attach_table_xml_ids;
use std::ops::Range;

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
    /// Builds a clipboard grid from a table layout. Text and objects in its
    /// paragraphs become slots for the destination's already pasted content.
    pub fn from_layout(mut table: Table) -> Option<Self> {
        let paragraphs = empty_table(&mut table)?;
        if paragraphs == 0 {
            return None;
        }
        let mut raw = DocxXmlDocument::parse(
            r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body/></w:document>"#,
        ).ok()?;
        let grid = write_layout(&mut raw, &mut table)?;
        Some(Self {
            table,
            grid,
            paragraphs,
        })
    }

    /// The grid's rows, cell geometry, and paragraph and nested table slots.
    pub fn layout(&self) -> &Table {
        &self.table
    }

    /// Number of copied body paragraphs, including paragraphs in nested cells.
    pub fn paragraph_count(&self) -> usize {
        self.paragraphs
    }

    /// Number of logical grid columns in the copied region.
    pub fn column_count(&self) -> usize {
        WordDocument::resolved_table_column_count(&self.table)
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
    /// Captures the selected grid and any nested tables in its cells. Cell
    /// contents are taken separately by the clipboard's ordinary text path.
    pub fn copy_nested_table(
        &self,
        rectangle: &TableCellRectangle,
    ) -> Option<NestedTableClipboard> {
        let source = rectangle.table(self)?;
        if !rectangle.cells().iter().any(|&(row, cell)| {
            source.rows[row].cells[cell]
                .blocks
                .iter()
                .any(|block| matches!(block, BodyElement::Table(_)))
        }) {
            return None;
        }
        self.copy_table_fragment(
            source,
            rectangle.cells(),
            rectangle.paragraphs(self).count(),
            false,
        )
    }

    /// Captures the whole grid width for rows reached from outside a table.
    pub fn copy_table_row_grid(
        &self,
        selection: &super::SelectedTableRows,
    ) -> Option<NestedTableClipboard> {
        let source = self.table_by_order(selection.table_order)?;
        let cells: Vec<_> = source
            .rows
            .get(selection.rows.clone())?
            .iter()
            .enumerate()
            .flat_map(|(offset, row)| {
                (0..row.cells.len()).map(move |cell| (selection.rows.start + offset, cell))
            })
            .collect();
        self.copy_table_fragment(source, &cells, selection.paragraphs.len(), true)
    }

    fn copy_table_fragment(
        &self,
        source: &Table,
        cells: &[(usize, usize)],
        expected_paragraphs: usize,
        keep_grid_width: bool,
    ) -> Option<NestedTableClipboard> {
        let whole = cells.len() == source.rows.iter().map(|row| row.cells.len()).sum::<usize>();
        let raw = self.raw_document.as_ref()?.element(source.node_id?)?;
        let mut slots = 0;
        let (mut table, grid) = if whole {
            (source.clone(), copy_grid(raw, &mut slots)?)
        } else {
            let mut crop = TableCrop::from_selection(source, cells)?;
            if keep_grid_width {
                crop.columns = 0..crop.source_columns;
                crop.keep_row_layout = true;
            }
            let grid = crop.copy_grid(raw, &mut slots)?;
            (crop.copy_table(source), grid)
        };
        let paragraphs = empty_table(&mut table)?;
        if paragraphs == 0 || paragraphs != expected_paragraphs || slots != paragraphs {
            return None;
        }
        Some(NestedTableClipboard {
            table,
            grid,
            paragraphs,
        })
    }
}

struct TableCrop {
    first_row: usize,
    columns: Range<usize>,
    source_columns: usize,
    keep_row_layout: bool,
    rows: Vec<RowCrop>,
}

struct RowCrop {
    cells: Range<usize>,
    columns: Range<usize>,
    raw_row: XmlNodeId,
    raw_cells: Vec<XmlNodeId>,
}

impl TableCrop {
    fn from_selection(table: &Table, cells: &[(usize, usize)]) -> Option<Self> {
        let first_row = cells.first()?.0;
        let mut rows = Vec::new();
        for (offset, selected) in cells.chunk_by(|a, b| a.0 == b.0).enumerate() {
            let (row_index, first_cell) = selected[0];
            if row_index != first_row + offset
                || !selected
                    .iter()
                    .enumerate()
                    .all(|(offset, &(_, cell))| cell == first_cell + offset)
            {
                return None;
            }
            let cells = first_cell..first_cell + selected.len();
            let row = table.rows.get(row_index)?;
            let boundaries = WordDocument::row_cell_boundaries(row);
            let selected = boundaries.get(cells.clone())?;
            rows.push(RowCrop {
                columns: selected.first()?.start..selected.last()?.end,
                raw_row: row.node_id?,
                raw_cells: row
                    .cells
                    .get(cells.clone())?
                    .iter()
                    .map(|cell| cell.node_id)
                    .collect::<Option<_>>()?,
                cells,
            });
        }
        let columns = rows.iter().map(|row| row.columns.start).min()?
            ..rows.iter().map(|row| row.columns.end).max()?;
        let source_columns = WordDocument::resolved_table_column_count(table);
        (columns.end <= source_columns).then_some(Self {
            first_row,
            columns,
            source_columns,
            keep_row_layout: false,
            rows,
        })
    }

    fn narrower(&self) -> bool {
        self.columns.len() != self.source_columns
    }

    fn copy_table(&self, source: &Table) -> Table {
        let rows = self
            .rows
            .iter()
            .zip(&source.rows[self.first_row..])
            .map(|(crop, source)| {
                let mut row = source.clone();
                row.cells.truncate(crop.cells.end);
                row.cells.drain(..crop.cells.start);
                if !self.keep_row_layout {
                    let (before, after) = self.omissions(crop);
                    row.grid_before = (before != 0).then_some(before as u32);
                    row.grid_after = (after != 0).then_some(after as u32);
                    row.width_before = None;
                    row.width_after = None;
                }
                row
            })
            .collect();
        let columns = self
            .columns
            .clone()
            .map(|index| source.columns.get(index).cloned().unwrap_or_default())
            .collect();
        let mut style = source.style.clone();
        if self.narrower() {
            style.remove("width");
        }
        // Clone only the selected rows, not the unselected document content.
        Table {
            rows,
            columns,
            style,
            cell_style: source.cell_style.clone(),
            style_name: source.style_name.clone(),
            class_name: source.class_name.clone(),
            col_band_size: source.col_band_size,
            row_band_size: source.row_band_size,
            look: source.look,
            resolved_style: None,
            borders: source.borders.clone(),
            cell_margins: source.cell_margins.clone(),
            cell_spacing: source.cell_spacing,
            table_layout: source.table_layout,
            bidi_visual: source.bidi_visual,
            node_id: source.node_id,
        }
    }

    fn omissions(&self, row: &RowCrop) -> (usize, usize) {
        (
            row.columns.start - self.columns.start,
            self.columns.end - row.columns.end,
        )
    }

    fn copy_grid(&self, source: &XmlElement, slots: &mut usize) -> Option<XmlElement> {
        let mut grid = grid_shell(source);
        let mut row_index = 0usize;
        let mut has_grid = false;
        for child in grid_children(source, &["w:tblPr", "w:tblGrid", "w:tr"]) {
            let child = child?;
            match child.name.as_str() {
                "w:tblPr" => {
                    let mut props = copy_grid_properties(child);
                    if self.narrower() {
                        props.children.retain(|node| !is_element(node, "w:tblW"));
                    }
                    grid.children.push(XmlNode::Element(props));
                }
                "w:tblGrid" => {
                    if has_grid {
                        return None;
                    }
                    let columns = grid_children(child, &["w:gridCol", "w:tblGridChange"])
                        .collect::<Option<Vec<_>>>()?;
                    let columns: Vec<_> = columns
                        .into_iter()
                        .filter(|col| col.name == "w:gridCol")
                        .collect();
                    let mut copied = grid_shell(child);
                    copied.children =
                        self.columns
                            .clone()
                            .map(|index| {
                                XmlNode::Element(columns.get(index).map_or_else(
                                    || empty_element("w:gridCol"),
                                    |col| (*col).clone(),
                                ))
                            })
                            .collect();
                    grid.children.push(XmlNode::Element(copied));
                    has_grid = true;
                }
                "w:tr" => {
                    if let Some(crop) = row_index
                        .checked_sub(self.first_row)
                        .and_then(|index| self.rows.get(index))
                    {
                        if !has_grid {
                            let mut columns = empty_element("w:tblGrid");
                            columns.children = self
                                .columns
                                .clone()
                                .map(|_| XmlNode::Element(empty_element("w:gridCol")))
                                .collect();
                            grid.children.push(XmlNode::Element(columns));
                            has_grid = true;
                        }
                        grid.children
                            .push(XmlNode::Element(self.copy_row(child, crop, slots)?));
                    }
                    row_index += 1;
                }
                _ => unreachable!("validated grid child"),
            }
        }
        (row_index >= self.first_row + self.rows.len()).then_some(grid)
    }

    fn copy_row(
        &self,
        source: &XmlElement,
        crop: &RowCrop,
        slots: &mut usize,
    ) -> Option<XmlElement> {
        if source.id != crop.raw_row {
            return None;
        }
        let mut row = grid_shell(source);
        let mut properties = empty_element("w:trPr");
        let mut cells = Vec::with_capacity(crop.cells.len());
        let mut cell_index = 0;
        for child in grid_children(source, &["w:tblPrEx", "w:trPr", "w:tc"]) {
            let child = child?;
            match child.name.as_str() {
                "w:tblPrEx" => row
                    .children
                    .push(XmlNode::Element(copy_grid_properties(child))),
                "w:trPr" => properties = copy_grid_properties(child),
                "w:tc" => {
                    if crop.cells.contains(&cell_index) {
                        if crop.raw_cells.get(cells.len()) != Some(&child.id) {
                            return None;
                        }
                        cells.push(XmlNode::Element(copy_grid(child, slots)?));
                    }
                    cell_index += 1;
                }
                _ => unreachable!("validated row child"),
            }
        }
        if cells.len() != crop.cells.len() {
            return None;
        }
        if !self.keep_row_layout {
            properties.children.retain(|node| {
                !["w:gridBefore", "w:gridAfter", "w:wBefore", "w:wAfter"]
                    .iter()
                    .any(|name| is_element(node, name))
            });
            let at = properties
                .children
                .iter()
                .take_while(|node| is_element(node, "w:cnfStyle") || is_element(node, "w:divId"))
                .count();
            let (before, after) = self.omissions(crop);
            let omissions = [("w:gridBefore", before), ("w:gridAfter", after)]
                .into_iter()
                .filter(|&(_, count)| count > 0)
                .map(|(name, count)| {
                    let mut element = empty_element(name);
                    element.attributes.push(crate::docx_xml::XmlAttribute {
                        name: String::from("w:val"),
                        value: count.to_string(),
                    });
                    XmlNode::Element(element)
                });
            properties.children.splice(at..at, omissions);
        }
        if !properties.children.is_empty() || !properties.attributes.is_empty() {
            row.children.push(XmlNode::Element(properties));
        }
        row.children.extend(cells);
        Some(row)
    }
}

fn elements_named_mut<'a>(
    parent: &'a mut XmlElement,
    name: &'static str,
) -> impl Iterator<Item = &'a mut XmlElement> {
    parent
        .children
        .iter_mut()
        .filter_map(move |node| match node {
            XmlNode::Element(element) if element.name == name => Some(element),
            _ => None,
        })
}

fn write_layout(raw: &mut DocxXmlDocument, table: &mut Table) -> Option<XmlElement> {
    if table.rows.is_empty() {
        return None;
    }
    for row in &table.rows {
        if row.cells.is_empty() {
            return None;
        }
        row.cells
            .iter()
            .try_fold(row.grid_before.unwrap_or(0) as usize, |column, cell| {
                column.checked_add(cell.span.unwrap_or(1).max(1) as usize)
            })?;
    }

    // The loop below inserts nested grids in block order, with their
    // own cell shading. Leave only paragraph slots in each cell here.
    let mut grid = WordDocument::create_table_grid(raw, table, false);
    for (grid_row, row) in elements_named_mut(&mut grid, "w:tr").zip(&mut table.rows) {
        for (grid_cell, cell) in elements_named_mut(grid_row, "w:tc").zip(&mut row.cells) {
            let mut contents = std::mem::take(&mut grid_cell.children)
                .into_iter()
                .peekable();
            let mut properties = match contents.next_if(|node| is_element(node, "w:tcPr")) {
                Some(XmlNode::Element(properties)) => properties,
                _ => empty_element("w:tcPr"),
            };
            if let Some(fill) = cell
                .style
                .get("background-color")
                .and_then(|color| WordDocument::normalize_hex_color(color).ok())
            {
                let mut shading = empty_element("w:shd");
                shading.attributes.push(XmlAttribute {
                    name: "w:fill".into(),
                    value: fill,
                });
                properties.children.push(XmlNode::Element(shading));
            }
            if !properties.children.is_empty() {
                grid_cell.children.push(XmlNode::Element(properties));
            }
            for block in &mut cell.blocks {
                grid_cell.children.push(match block {
                    BodyElement::Paragraph(_) => contents.next()?,
                    BodyElement::Table(table) => XmlNode::Element(write_layout(raw, table)?),
                    BodyElement::Math(_) => return None,
                });
            }
        }
    }
    Some(grid)
}

fn empty_table(table: &mut Table) -> Option<usize> {
    let mut paragraphs = 0;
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
                    BodyElement::Table(table) => paragraphs += empty_table(table)?,
                    BodyElement::Math(_) => return None,
                }
            }
        }
    }
    Some(paragraphs)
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
    let mut grid = grid_shell(source);
    for child in grid_children(source, allowed) {
        let child = child?;
        let child = match child.name.as_str() {
            "w:p" => {
                *slots += 1;
                empty_element("w:p")
            }
            "w:tbl" | "w:tr" | "w:tc" => copy_grid(child, slots)?,
            _ => copy_grid_properties(child),
        };
        grid.children.push(XmlNode::Element(child));
    }
    Some(grid)
}

fn grid_children<'a, 'b>(
    source: &'a XmlElement,
    allowed: &'b [&'b str],
) -> impl Iterator<Item = Option<&'a XmlElement>> + use<'a, 'b> {
    source
        .children
        .iter()
        .filter(|node| !matches!(node, XmlNode::Text(text) if text.trim().is_empty()))
        .map(|node| match node {
            XmlNode::Element(child) if allowed.contains(&child.name.as_str()) => Some(child),
            _ => None,
        })
}

fn is_element(node: &XmlNode, name: &str) -> bool {
    matches!(node, XmlNode::Element(element) if element.name == name)
}

fn empty_element(name: &str) -> XmlElement {
    XmlElement {
        id: XmlNodeId::new(0),
        name: name.into(),
        attributes: Vec::new(),
        children: Vec::new(),
    }
}

fn grid_shell(source: &XmlElement) -> XmlElement {
    XmlElement {
        attributes: source.attributes.clone(),
        ..empty_element(&source.name)
    }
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
