//! An edit that takes all the text a bookmark encloses takes the bookmark,
//! as in Word. Left behind, its markers would stand in the text that follows,
//! and every reference to the deleted clause would name the next one.

use super::raw_xml_undo::RawXmlUndo;
use super::{Command, CommandContext, CommandError, CommandResult};
use crate::docx_xml::{DocxXmlDocument, XmlElement, XmlNode, XmlNodeId};
use crate::word_document::WordDocument;
use jade_docx_layout::selection::{SelectionRange, TextPosition};
use std::collections::HashMap;

/// The markers of a bookmark, and whether there is anything between them.
struct Marked {
    start: XmlNodeId,
    end: Option<XmlNodeId>,
    holds_content: bool,
}

#[derive(Default)]
struct MarkedByName {
    bookmarks: HashMap<String, Marked>,
    /// (`w:id`, name) of the bookmarks started and not ended.
    open: Vec<(String, String)>,
    /// The ends met before their start: `w:id` to node.
    early_ends: HashMap<String, XmlNodeId>,
}

impl MarkedByName {
    fn in_elements<'a>(elements: impl Iterator<Item = &'a XmlElement>) -> Self {
        let mut found = Self::default();
        elements.for_each(|element| found.visit(element));
        for (id, name) in std::mem::take(&mut found.open) {
            if let (Some(end), Some(marked)) = (
                found.early_ends.get(&id),
                found.bookmarks.get_mut(&name).filter(|it| it.end.is_none()),
            ) {
                marked.end = Some(*end);
                marked.holds_content = false;
            }
        }
        found
    }

    fn content(&mut self) {
        for (_, name) in &self.open {
            if let Some(marked) = self.bookmarks.get_mut(name) {
                marked.holds_content = true;
            }
        }
    }

    fn visit(&mut self, element: &XmlElement) {
        let attribute = |name| {
            (element.attributes.iter())
                .find(|attribute| attribute.name == name)
                .map(|attribute| attribute.value.clone())
        };
        match element.name.as_str() {
            "w:bookmarkStart" => {
                let (Some(id), Some(name)) = (attribute("w:id"), attribute("w:name")) else {
                    return;
                };
                // Word takes the first of two bookmarks with one name.
                if !self.bookmarks.contains_key(&name) {
                    let marked = Marked {
                        start: element.id,
                        end: None,
                        holds_content: false,
                    };
                    self.bookmarks.insert(name.clone(), marked);
                    self.open.push((id, name));
                }
                return;
            }
            "w:bookmarkEnd" => {
                let Some(id) = attribute("w:id") else {
                    return;
                };
                match self.open.iter().position(|(open, _)| *open == id) {
                    Some(at) => {
                        let (_, name) = self.open.remove(at);
                        if let Some(marked) = self.bookmarks.get_mut(&name) {
                            marked.end = Some(element.id);
                        }
                    }
                    None => {
                        self.early_ends.insert(id, element.id);
                    }
                }
                return;
            }
            "w:pPr" | "w:rPr" => return,
            "m:oMath" => self.content(),
            _ => {}
        }
        for child in &element.children {
            let XmlNode::Element(child) = child else {
                continue;
            };
            let blank = match child.name.as_str() {
                "w:rPr" | "w:lastRenderedPageBreak" => true,
                "w:t" | "w:delText" => (child.children.iter())
                    .all(|node| matches!(node, XmlNode::Text(text) if text.is_empty())),
                _ => false,
            };
            if element.name == "w:r" && !blank {
                self.content();
            }
            self.visit(child);
        }
        if element.name == "w:p" {
            self.content();
        }
    }
}

/// The bookmarks an edit can empty, looked at before it.
pub(crate) struct WatchedBookmarks {
    /// The paragraphs they are all in; `None` for the whole document.
    paragraphs: Option<Vec<XmlNodeId>>,
    /// Those with something in them.
    filled: Vec<String>,
    /// Those that go whatever stands between their markers after the edit.
    enclosed: Vec<String>,
}

impl WatchedBookmarks {
    /// `paragraphs` are the ones the edit is confined to. `None` when the
    /// edit has no bookmark to empty.
    pub(crate) fn before(
        document: &WordDocument,
        paragraphs: Option<std::ops::RangeInclusive<usize>>,
        replaced: Option<SelectionRange>,
    ) -> Option<Self> {
        let bookmarks = &document.document.as_ref()?.bookmarks;
        if bookmarks.is_empty() {
            return None;
        }
        let paragraphs: Option<Vec<_>> = paragraphs.map(|paragraphs| {
            paragraphs
                .filter(|&index| !document.is_note_paragraph_surface(index))
                .filter_map(|index| document.paragraph(index)?.node_id)
                .collect()
        });
        let marked = marked_in(document.raw_document.as_ref()?, paragraphs.as_deref());
        let filled: Vec<_> = (marked.bookmarks.iter())
            .filter(|(_, marked)| marked.holds_content)
            .map(|(name, _)| name.clone())
            .collect();
        // Replacement text can come to stand between the markers of a clause
        // that went whole.
        let live = replaced.and_then(|_| document.live_bookmark_markers());
        let enclosed: Vec<_> = (replaced.iter().zip(&live))
            .flat_map(|(range, live)| {
                let (first, last) = range.normalized();
                bookmarks.iter().filter(move |bookmark| {
                    let Some((start, end)) = document.live_bookmark_range(bookmark, live) else {
                        return false;
                    };
                    let at = |position: TextPosition| (position.paragraph, position.offset);
                    let edge = start == end && start == first && first.offset > 0;
                    at(first) <= at(start) && at(start) < at(last) && at(end) <= at(last) && !edge
                })
            })
            .map(|bookmark| bookmark.name.clone())
            .collect();
        (!filled.is_empty() || !enclosed.is_empty()).then_some(Self {
            paragraphs,
            filled,
            enclosed,
        })
    }

    /// Those the edit emptied, to remove.
    pub(crate) fn emptied(self, document: &WordDocument) -> Option<RemoveBookmarksCommand> {
        let marked = marked_in(document.raw_document.as_ref()?, self.paragraphs.as_deref());
        let names: Vec<_> = (marked.bookmarks.into_iter())
            .filter(|(name, marked)| {
                marked.end.is_some()
                    && (self.enclosed.contains(name)
                        || !marked.holds_content && self.filled.contains(name))
            })
            .map(|(name, _)| name)
            .collect();
        (!names.is_empty()).then(|| RemoveBookmarksCommand {
            names,
            xml: RawXmlUndo::default(),
            before: Vec::new(),
        })
    }
}

fn marked_in(raw: &DocxXmlDocument, paragraphs: Option<&[XmlNodeId]>) -> MarkedByName {
    match paragraphs {
        Some(ids) => MarkedByName::in_elements(ids.iter().filter_map(|id| raw.element(*id))),
        None => MarkedByName::in_elements(std::iter::once(raw.root())),
    }
}

/// Removes bookmarks, not the text around them. Part of the edit that emptied
/// them, and named as one, so that what allows that edit allows this.
pub(crate) struct RemoveBookmarksCommand {
    names: Vec<String>,
    xml: RawXmlUndo,
    before: Vec<crate::document::Bookmark>,
}

impl Command for RemoveBookmarksCommand {
    fn name(&self) -> &'static str {
        "delete_text"
    }

    fn apply(&mut self, ctx: &mut CommandContext<'_>) -> CommandResult<()> {
        self.xml.begin(ctx);
        let raw = (ctx.document.raw_document.as_mut()).ok_or(CommandError::DocumentUnavailable)?;
        let marked = marked_in(raw, None);
        let nodes = (self.names.iter())
            .filter_map(|name| marked.bookmarks.get(name))
            .flat_map(|marked| [Some(marked.start), marked.end])
            .flatten();
        let removed = nodes.into_iter().try_for_each(|node| {
            let path = raw.path(node).ok_or(CommandError::DocumentUnavailable)?;
            (raw.remove_node(&path).map(|_| ()))
                .map_err(|error| CommandError::Custom(error.to_string()))
        });
        if removed.is_err() {
            self.xml.abort(ctx);
            return removed;
        }
        self.xml.finish(ctx, true);
        let document = (ctx.document.document_mut()).ok_or(CommandError::DocumentUnavailable)?;
        self.before = document.bookmarks.clone();
        (document.bookmarks).retain(|bookmark| !self.names.contains(&bookmark.name));
        Ok(())
    }

    fn undo(&mut self, ctx: &mut CommandContext<'_>) -> CommandResult<()> {
        let before = std::mem::take(&mut self.before);
        std::mem::take(&mut self.xml).undo(ctx, |ctx| {
            let document =
                (ctx.document.document_mut()).ok_or(CommandError::DocumentUnavailable)?;
            document.bookmarks = before;
            Ok(())
        })
    }
}
