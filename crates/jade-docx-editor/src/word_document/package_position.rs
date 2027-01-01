//! Where a place in the text is in the saved XML.
//!
//! A host that edits the saved package cuts it at XML elements. How much of a
//! paragraph each element takes is known here alone (a page field at the value
//! it shows, a note mark at its number's length), so the host gets the element
//! and never counts a paragraph itself. A host that puts something in the
//! package says where that ends in the same way.
//!
//! Elements are counted in the order the part is written in, not the one its
//! tree holds: a file may have a paragraph's `w:pPr` behind its text.

use super::{Paragraph, RenderedPiece, RevisionKind, RevisionMark, Run, WordDocument};
use crate::commands::text_edit::create_run_from_template;
use crate::document::RunProperties;
use crate::docx_xml::{ChildOrder, DocxXmlDocument, XmlElement, XmlNode, XmlNodeId};
use jade_docx_layout::selection::TextPosition;
use std::collections::HashMap;

/// A place in `word/document.xml`: `element.units` into `element`.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct PackagePosition {
    /// The `w:p` it is in, counted in document order through the whole part.
    pub paragraph: usize,
    /// What follows; `None` at the paragraph's end.
    pub element: Option<PackageElement>,
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct PackageElement {
    /// Which of the paragraph's descendants it is, in document order; `None`
    /// for the paragraph itself, `units` into it.
    pub index: Option<usize>,
    /// Its name, to check that both sides mean the same XML.
    pub name: String,
    /// The bytes of its text, and one for each object in it, that come before
    /// the place.
    pub units: usize,
}

impl PackagePosition {
    /// `units` into the `paragraph`th `w:p`, for a story whose offsets are
    /// those of its XML.
    pub fn in_paragraph(paragraph: usize, units: usize) -> Self {
        Self {
            paragraph,
            element: Some(PackageElement {
                index: None,
                name: "w:p".into(),
                units,
            }),
        }
    }
}

/// A run or an equation that an edit of the text around it leaves as it is:
/// deleted already with changes tracked, or left out of the view.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct KeptElement {
    /// As in [`PackagePosition`].
    pub paragraph: usize,
    /// As in [`PackageElement`].
    pub index: usize,
    pub name: String,
    /// Whether the view shows it.
    pub shown: bool,
}

impl WordDocument {
    /// What an edit of the `paragraphs` (`w:p` counted through the part) of
    /// `word/document.xml`, or of the header or footer `story_part`, leaves
    /// as it is. `hides` says what the view leaves out, told whether the
    /// style of a table around the paragraph switches its hidden text.
    pub fn kept_elements(
        &self,
        story_part: Option<&str>,
        paragraphs: std::ops::RangeInclusive<usize>,
        hides: impl Fn(&Paragraph, &Run, bool) -> bool,
    ) -> Option<Vec<KeptElement>> {
        let story = match story_part {
            Some(path) => Some(DocxXmlDocument::parse(&self.exported_xml_part(path)?).ok()?),
            None => None,
        };
        let order = match story {
            Some(_) => ChildOrder::Held,
            None => ChildOrder::Written,
        };
        let raw = story.as_ref().or(self.raw_document.as_ref())?;
        let model: HashMap<XmlNodeId, usize> = (0..self.paragraph_count())
            .filter(|_| story.is_none())
            .filter_map(|index| Some((self.paragraph(index)?.node_id?, index)))
            .collect();
        let unread = Paragraph {
            runs: Vec::new(),
            properties: None,
            node_id: None,
            comment_ranges: Vec::new(),
            comment_markers: Vec::new(),
        };
        let mut kept = Vec::new();
        let elements = descendants(raw.root(), order).filter(|element| element.name == "w:p");
        for (at, element) in elements
            .enumerate()
            .skip(*paragraphs.start())
            .take_while(|(at, _)| paragraphs.contains(at))
        {
            let read = model.get(&element.id).copied();
            let paragraph = read
                .and_then(|index| self.paragraph(index))
                .unwrap_or(&unread);
            let table_switches = read.is_some_and(|it| self.table_switches_hidden_text(it));
            let mut index = 0;
            for_each_run(
                element,
                order,
                None,
                &mut index,
                &mut |run, change, index| {
                    let read = (paragraph.runs.iter()).find(|read| read.node_id == Some(run.id));
                    let read = read.cloned().unwrap_or_else(|| {
                        let mut read = create_run_from_template(None, "");
                        read.revision = change.cloned();
                        read.properties = is_formatted_hidden(run).then(|| RunProperties {
                            vanish: Some(true),
                            ..RunProperties::default()
                        });
                        read
                    });
                    let hidden = hides(paragraph, &read, table_switches);
                    if hidden
                        || read
                            .revision
                            .as_ref()
                            .is_some_and(RevisionMark::is_deletion)
                    {
                        kept.push(KeptElement {
                            paragraph: at,
                            index,
                            name: run.name.clone(),
                            shown: !hidden,
                        });
                    }
                },
            );
        }
        Some(kept)
    }

    /// `None` for a place outside the main document part, such as a note.
    pub fn package_position(&self, position: TextPosition) -> Option<PackagePosition> {
        let raw = self.raw_document.as_ref()?;
        let paragraph = self.paragraph(position.paragraph)?;
        let id = paragraph.node_id?;
        let element = raw.element(id)?;
        let follows = self.piece_after(position);
        let element = match follows {
            None => None,
            Some((run, inside)) => {
                // An equation is no run of the XML: its place is counted from
                // the run before it.
                let known = (0..=run)
                    .rev()
                    .find(|&at| paragraph.runs[at].node_id.is_some());
                let node = known.and_then(|known| paragraph.runs[known].node_id);
                let first = known.map_or(0, |known| {
                    (0..known)
                        .rev()
                        .take_while(|&at| paragraph.runs[at].node_id == node)
                        .last()
                        .unwrap_or(known)
                });
                let before: usize = (first..run)
                    .map(|earlier| self.run_units(position.paragraph, earlier))
                    .sum();
                let (index, name) = match node {
                    None => (None, "w:p".to_string()),
                    Some(node) => (
                        Some(
                            descendants(element, ChildOrder::Written)
                                .position(|child| child.id == node)?,
                        ),
                        raw.element(node)?.name.clone(),
                    ),
                };
                Some(PackageElement {
                    index,
                    name,
                    units: before + inside,
                })
            }
        };
        let paragraph = descendants(raw.root(), ChildOrder::Written)
            .filter(|element| element.name == "w:p")
            .position(|paragraph| paragraph.id == id)?;
        Some(PackagePosition { paragraph, element })
    }

    /// Where the text of a range that starts at `start` does. A computed field
    /// goes with a range as a whole or not at all, so one that `start` is
    /// inside stays out of it.
    pub fn after_split_field(&self, start: TextPosition) -> TextPosition {
        let (mut at, mut offset) = (0, start.offset);
        self.for_each_rendered_piece(start.paragraph, |piece| {
            let from = at;
            at += piece.text().len();
            if matches!(piece, RenderedPiece::Field(..)) && from < start.offset && start.offset < at
            {
                offset = at;
            }
        });
        TextPosition { offset, ..start }
    }

    /// The run of the character after `position`, and the units of the run
    /// before it.
    fn piece_after(&self, position: TextPosition) -> Option<(usize, usize)> {
        let mut at = 0;
        let mut found = None;
        let mut units = 0;
        let mut in_run = None;
        self.for_each_rendered_piece(position.paragraph, |piece| {
            let start = at;
            at += piece.text().len();
            let Some(run) = piece.run() else {
                return;
            };
            if in_run != Some(run) {
                (in_run, units) = (Some(run), 0);
            }
            if found.is_none() && at > position.offset {
                let inside = match piece {
                    RenderedPiece::Text(..) => position.offset.saturating_sub(start),
                    _ => 0,
                };
                found = Some((run, units + inside));
            }
            units += piece_units(&piece);
        });
        found
    }

    fn run_units(&self, index: usize, run: usize) -> usize {
        let mut units = 0;
        self.for_each_rendered_piece(index, |piece| {
            if piece.run() == Some(run) {
                units += piece_units(&piece);
            }
        });
        units
    }

    /// Where the caret goes in this document, which a host edited and gave
    /// back: at `position`, counted in the part as the host sent it. When it
    /// has no such element, `offset` bytes into the paragraph, or at the end of
    /// the nearest text before it.
    pub fn place_after_edit(&self, position: &PackagePosition, offset: usize) -> Option<TextPlace> {
        self.place_of(position).or_else(|| {
            let raw = self.raw_document.as_ref()?;
            let model: HashMap<XmlNodeId, usize> = (0..self.paragraph_count())
                .filter_map(|index| Some((self.paragraph(index)?.node_id?, index)))
                .collect();
            let (at, paragraph) = (descendants(raw.root(), ChildOrder::Held))
                .filter(|element| element.name == "w:p")
                .take(position.paragraph + 1)
                .enumerate()
                .filter_map(|(at, element)| Some((at, *model.get(&element.id)?)))
                .last()?;
            let mut source = String::new();
            self.for_each_rendered_piece(paragraph, |piece| {
                source.push_str(self.piece_source(paragraph, &piece));
            });
            let offset = if at == position.paragraph {
                offset
            } else {
                source.len()
            };
            Some(TextPlace {
                paragraph,
                ahead: source.floor_char_boundary(offset),
            })
        })
    }

    /// The place `position` names in the part this document was read from, the
    /// way back from [`Self::package_position`]. `None` when it does not have
    /// the element.
    fn place_of(&self, position: &PackagePosition) -> Option<TextPlace> {
        let raw = self.raw_document.as_ref()?;
        // As it was read, not as it would be written.
        let order = ChildOrder::Held;
        let element = (descendants(raw.root(), order))
            .filter(|element| element.name == "w:p")
            .nth(position.paragraph)?;
        let index = (0..self.paragraph_count())
            .find(|&at| (self.paragraph(at)).is_some_and(|it| it.node_id == Some(element.id)))?;
        let runs = &self.paragraph(index)?.runs;
        let (run, mut units) = match &position.element {
            None => (runs.len(), 0),
            Some(PackageElement {
                index: None, units, ..
            }) => (0, *units),
            Some(PackageElement {
                index: Some(at),
                name,
                units,
            }) => {
                let found = descendants(element, order).nth(*at);
                found.filter(|found| found.name == *name)?;
                (first_run_from(element, order, *at, runs), *units)
            }
        };
        let mut ahead = 0;
        self.for_each_rendered_piece(index, |piece| {
            let source = self.piece_source(index, &piece).len();
            if piece.run().is_some_and(|at| at < run) {
                ahead += source;
            } else if units > 0 {
                let inside = piece_units(&piece);
                ahead += match piece {
                    RenderedPiece::Text(..) => units.min(source),
                    _ => source,
                };
                units = units.saturating_sub(inside);
            }
        });
        Some(TextPlace {
            paragraph: index,
            ahead,
        })
    }

    /// The place `position` is at, with the reference marks `gone` says are
    /// taken out next not counted.
    pub(crate) fn place_without_marks(
        &self,
        position: TextPosition,
        gone: impl Fn(&str, bool) -> bool,
    ) -> TextPlace {
        let (mut at, mut ahead) = (0, 0);
        self.for_each_rendered_piece(position.paragraph, |piece| {
            let start = at;
            at += piece.text().len();
            if start >= position.offset {
                return;
            }
            if at <= position.offset {
                ahead += self.piece_source(position.paragraph, &piece).len();
            } else if matches!(piece, RenderedPiece::Text(..)) {
                ahead += position.offset - start;
            }
        });
        let taken = (self
            .rendered_reference_marks(position.paragraph)
            .into_iter())
        .filter(|(start, mark)| *start < position.offset && gone(&mark.note_id, mark.is_footnote))
        .count();
        TextPlace {
            paragraph: position.paragraph,
            ahead: ahead - taken * UNIT.len(),
        }
    }

    /// Where `place` is with the values the fields show now.
    pub fn position_of(&self, place: TextPlace) -> TextPosition {
        let (mut left, mut offset) = (place.ahead, 0);
        self.for_each_rendered_piece(place.paragraph, |piece| {
            let source = self.piece_source(place.paragraph, &piece).len();
            offset += match &piece {
                piece if left >= source => piece.text().len(),
                RenderedPiece::Text(..) => left,
                _ => 0,
            };
            left = left.saturating_sub(source);
        });
        TextPosition::new(place.paragraph, offset)
    }

    /// `piece` of paragraph `index` as the document holds it, whatever a
    /// layout shows for it: one character for a computed field, a note mark
    /// or an object, and none for a note's own number.
    fn piece_source(&self, index: usize, piece: &RenderedPiece<'_>) -> &str {
        match *piece {
            RenderedPiece::Number(_) => "",
            RenderedPiece::Mark(..) | RenderedPiece::Object(_) => UNIT,
            RenderedPiece::Field(_, run) | RenderedPiece::Text(_, run) => {
                match self.paragraph(index).map(|paragraph| &paragraph.runs[run]) {
                    Some(run) if run.field.is_some() && run.text.is_empty() => UNIT,
                    Some(run) => &run.text,
                    None => "",
                }
            }
        }
    }
}

/// What [`WordDocument::piece_source`] gives for a piece that is no text.
const UNIT: &str = "\u{fffc}";

/// A place in a paragraph that a layout does not move. Offsets count a field
/// at the value it shows, which a document has only once it is laid out;
/// [`WordDocument::position_of`] gives the offset then.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TextPlace {
    pub paragraph: usize,
    /// The bytes ahead of it, as `WordDocument::piece_source` gives them.
    ahead: usize,
}

fn piece_units(piece: &RenderedPiece<'_>) -> usize {
    match piece {
        RenderedPiece::Number(_) | RenderedPiece::Field(..) => 0,
        RenderedPiece::Mark(..) | RenderedPiece::Object(_) => 1,
        RenderedPiece::Text(text, _) => text.len(),
    }
}

/// Every run and equation of the paragraph `element`, but not those of the
/// paragraphs in it, with the change it is part of and its index among the
/// paragraph's descendants.
fn for_each_run(
    element: &XmlElement,
    order: ChildOrder,
    change: Option<&RevisionMark>,
    index: &mut usize,
    each: &mut impl FnMut(&XmlElement, Option<&RevisionMark>, usize),
) {
    for child in element.children_in(order, None) {
        let XmlNode::Element(child) = child else {
            continue;
        };
        let at = *index;
        *index += 1;
        let kind = match child.name.as_str() {
            "w:p" => {
                *index += descendants(child, order).count();
                continue;
            }
            "w:r" | "m:oMath" | "m:oMathPara" => {
                each(child, change, at);
                None
            }
            "w:ins" => Some(RevisionKind::Inserted),
            "w:moveTo" => Some(RevisionKind::MovedTo),
            "w:del" => Some(RevisionKind::Deleted),
            "w:moveFrom" => Some(RevisionKind::MovedFrom),
            _ => None,
        };
        // A deletion of an insertion is a deletion, whichever is outside.
        let own = kind
            .filter(|_| !change.is_some_and(RevisionMark::is_deletion))
            .map(|kind| RevisionMark {
                kind,
                id: None,
                author: (child.attributes.iter())
                    .find(|attribute| attribute.name == "w:author")
                    .map(|attribute| attribute.value.clone()),
                date: None,
                date_utc: None,
                insertion: None,
            });
        for_each_run(child, order, own.as_ref().or(change), index, each);
    }
}

/// Whether `run`'s own formatting is hidden text (`w:vanish`).
fn is_formatted_hidden(run: &XmlElement) -> bool {
    let on = |property: &XmlElement| {
        matches!(property.name.as_str(), "w:vanish" | "w:specVanish")
            && !(property.attributes.iter()).any(|attribute| {
                attribute.name == "w:val"
                    && matches!(attribute.value.as_str(), "0" | "false" | "off")
            })
    };
    (run.children.iter()).any(|child| {
        matches!(child, XmlNode::Element(child)
            if child.name == "w:rPr" && descendants(child, ChildOrder::Held).any(on))
    })
}

/// The first of `runs`, the runs of the paragraph `element`, that is at the
/// `from`th of its descendants or after it.
fn first_run_from(element: &XmlElement, order: ChildOrder, from: usize, runs: &[Run]) -> usize {
    let places: HashMap<XmlNodeId, usize> = descendants(element, order)
        .enumerate()
        .map(|(at, element)| (element.id, at))
        .collect();
    let (mut equations, mut ends) = (Vec::new(), 0);
    for_each_run(element, order, None, &mut 0, &mut |element, _, at| {
        if element.name != "m:oMath" {
            // One in a run is the run's, and a display equation is a block.
            ends = ends.max(at + 1 + descendants(element, order).count());
        } else if at >= ends && !element.children.is_empty() {
            equations.push(at);
        }
    });
    let mut equations = equations.into_iter();
    // An equation is no `w:r`: the paragraph's nth is the XML's. Any other run
    // without an element is the rest of the one before it.
    let is_after = |run: &Run| {
        let place = match (run.node_id, &run.field) {
            (Some(id), _) => places.get(&id).copied(),
            (None, _) if run.math.is_some() => equations.next(),
            (None, Some(field)) => (field.source_field_id).and_then(|id| places.get(&id).copied()),
            _ => None,
        };
        place.is_some_and(|place| place >= from)
    };
    runs.iter().position(is_after).unwrap_or(runs.len())
}

/// What is inside `element`, in document order, without itself.
fn descendants(element: &XmlElement, order: ChildOrder) -> impl Iterator<Item = &XmlElement> {
    let mut rest = vec![element.children_in(order, None)];
    let mut names = vec![element.name.as_str()];
    std::iter::from_fn(move || loop {
        match rest.last_mut()?.next() {
            Some(XmlNode::Element(child)) => {
                rest.push(child.children_in(order, names.last().copied()));
                names.push(&child.name);
                return Some(child);
            }
            Some(_) => {}
            None => {
                rest.pop();
                names.pop();
            }
        }
    })
}
