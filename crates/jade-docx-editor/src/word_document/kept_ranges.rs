//! Ranges that reach out of a deleted part of a table. A bookmark (or an
//! editing permission) opened before a row and closed inside it loses only
//! its closing marker when the row goes, and a start without an end is no
//! bookmark: Word, and the next load, drop it. Word closes the range at the
//! text before the row instead, and opens one that began in the row at the
//! text after it.

use super::*;

/// A marker of a range inside a table, and the paragraph it is in or, for
/// one between paragraphs, next to.
struct TableMarker {
    element: XmlElement,
    is_end: bool,
    paragraph: usize,
}

/// The range markers of a table before an edit that deletes part of it.
pub(crate) struct TableRanges {
    /// Every paragraph of the document, in order.
    paragraphs: Vec<XmlNodeId>,
    markers: Vec<TableMarker>,
}

fn range_marker(element: &XmlElement) -> Option<(&str, bool)> {
    match element.name.as_str() {
        "w:bookmarkStart" => Some(("bookmark", false)),
        "w:bookmarkEnd" => Some(("bookmark", true)),
        "w:permStart" => Some(("perm", false)),
        "w:permEnd" => Some(("perm", true)),
        _ => None,
    }
}

fn marker_id(element: &XmlElement) -> Option<&str> {
    element
        .attributes
        .iter()
        .find(|attribute| attribute.name == "w:id")
        .map(|attribute| attribute.value.as_str())
}

/// Calls `visit` with every element of the main story, text boxes left out.
fn walk<'a>(element: &'a XmlElement, visit: &mut impl FnMut(&'a XmlElement)) {
    visit(element);
    for child in &element.children {
        if let XmlNode::Element(child) = child {
            if child.name != "w:txbxContent" {
                walk(child, visit);
            }
        }
    }
}

impl WordDocument {
    /// The range markers of the table, to call
    /// [`Self::keep_ranges_out_of_deleted_cells`] with after deleting part of
    /// it. `None` when it has none.
    pub(crate) fn table_ranges(&self, table_order_index: usize) -> Option<TableRanges> {
        let raw = self.raw_document.as_ref()?;
        let table = raw.element(self.table_by_order(table_order_index)?.node_id?)?;
        let mut inside = HashSet::new();
        walk(table, &mut |element| {
            if range_marker(element).is_some() {
                inside.insert(element.id);
            }
        });
        if inside.is_empty() {
            return None;
        }
        let mut paragraphs = Vec::new();
        let mut markers = Vec::new();
        walk(raw.root(), &mut |element| {
            if element.name == "w:p" {
                paragraphs.push(element.id);
            } else if let Some((_, is_end)) = range_marker(element) {
                if inside.contains(&element.id) {
                    markers.push(TableMarker {
                        element: element.clone(),
                        is_end,
                        paragraph: paragraphs.len().saturating_sub(1),
                    });
                }
            }
        });
        Some(TableRanges {
            paragraphs,
            markers,
        })
    }

    /// Puts back the markers of `before` the edit deleted whose other end is
    /// still in the document: an end at the end of the last paragraph before
    /// it that is left, a start at the front of the next one. Returns the new
    /// elements, for undo to remove.
    pub(crate) fn keep_ranges_out_of_deleted_cells(
        &mut self,
        before: TableRanges,
    ) -> Vec<XmlNodeId> {
        let Some(raw) = self.raw_document.as_mut() else {
            return Vec::new();
        };
        let mut left = HashSet::new();
        let mut paragraphs = HashSet::new();
        walk(raw.root(), &mut |element| {
            if element.name == "w:p" {
                paragraphs.insert(element.id);
            } else if let (Some((kind, is_end)), Some(id)) =
                (range_marker(element), marker_id(element))
            {
                left.insert((kind.to_string(), id.to_string(), is_end));
            }
        });
        let mut added = Vec::new();
        for marker in before.markers {
            let (Some((kind, is_end)), Some(id)) =
                (range_marker(&marker.element), marker_id(&marker.element))
            else {
                continue;
            };
            let key = |is_end| (kind.to_string(), id.to_string(), is_end);
            if left.contains(&key(is_end)) || !left.contains(&key(!is_end)) {
                continue;
            }
            let stays = |id: &&XmlNodeId| paragraphs.contains(*id);
            let host = if marker.is_end {
                before
                    .paragraphs
                    .iter()
                    .take(marker.paragraph + 1)
                    .rev()
                    .find(stays)
            } else {
                before
                    .paragraphs
                    .iter()
                    .skip(marker.paragraph + 1)
                    .find(stays)
            };
            let Some(&host) = host else {
                continue;
            };
            let Some(paragraph) = raw.element(host) else {
                continue;
            };
            let at = if marker.is_end {
                paragraph.children.len()
            } else {
                paragraph
                    .children
                    .iter()
                    .position(
                        |child| !matches!(child, XmlNode::Element(child) if child.name == "w:pPr"),
                    )
                    .unwrap_or(paragraph.children.len())
            };
            let element = raw.create_element(
                &marker.element.name,
                marker.element.attributes.clone(),
                Vec::new(),
            );
            if let Ok(Some(id)) = raw.insert_node(host, at, XmlNode::Element(element)) {
                added.push(id);
            }
            raw.rebuild_index_for_subtree(host);
        }
        added
    }

    /// Takes out the markers [`Self::keep_ranges_out_of_deleted_cells`] added.
    pub(crate) fn remove_kept_range_markers(
        &mut self,
        markers: Vec<XmlNodeId>,
    ) -> Result<(), String> {
        let Some(raw) = self.raw_document.as_mut() else {
            return Ok(());
        };
        for id in markers {
            if let Some(path) = raw.path(id) {
                raw.remove_node(&path).map_err(|error| error.to_string())?;
            }
        }
        Ok(())
    }
}
