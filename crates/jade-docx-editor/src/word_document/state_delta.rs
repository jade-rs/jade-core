//! What one edit changed in a document, small enough to keep for every step
//! of the undo history.
//!
//! Typing in a header rewrites one part. Its undo step used to hold two copies
//! of the whole document, and putting one back also put back everything else
//! the document held then. A [`DocumentStateDelta`] keeps the other side of
//! what differs and nothing else, and [`DocumentStateDelta::exchange`] swaps
//! it with the document's side, so the same value undoes and redoes the edit.

use super::kept_state::same_part;
use super::*;

/// The state on the other side of an edit, for each thing the edit changed.
pub(crate) struct DocumentStateDelta {
    source: Option<PackageSource>,
    main: MainStoryDelta,
    parts: MapDelta<DocumentPart>,
    binary_parts: MapDelta<Vec<u8>>,
    comments: MapDelta<DocumentComment>,
    removed_parts: Option<HashSet<String>>,
    relationships: Option<Vec<Relationship>>,
    document_part: Option<Option<DocumentPart>>,
    numbering_part: Option<Option<NumberingPart>>,
    styles_part: Option<Option<StylesPart>>,
    lines: Vec<(LinesField, Option<Vec<HeaderLine>>)>,
    title_page: bool,
    even_and_odd_headers: bool,
    next_revision_id: u32,
}

/// The package a document was read from, and its bytes.
type PackageSource = (Option<OpenXmlPackage>, Option<Rc<[u8]>>);
/// The entries of a map an edit added, changed or removed.
type MapDelta<T> = Vec<(String, Option<T>)>;
type LinesField = fn(&mut WordDocument) -> &mut Option<Vec<HeaderLine>>;

/// `document.xml` and its model.
enum MainStoryDelta {
    Same,
    Sections(Box<SectionsDelta>),
    /// Anything else, such as a bookmark put in the body for a reference from
    /// a header. The model finds its elements by their node ids, so the two
    /// are kept and put back together.
    Whole(Box<KeptStory>),
}

/// The section properties, which name the headers and footers. They are found
/// by where they stand: a body edit that was undone and redone in between has
/// made its elements anew, under other node ids.
struct SectionsDelta {
    /// The changed `w:sectPr` elements, each with the child indices that lead
    /// to it from the root.
    elements: Vec<(Vec<usize>, XmlElement)>,
    /// Those the body's paragraphs hold, in document order.
    in_paragraphs: Vec<SectionProperties>,
    default_section: Option<SectionProperties>,
    header_reference: Option<String>,
    footer_reference: Option<String>,
}

/// How an edit wrote what it changed.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum EditReach {
    /// In place.
    Parts,
    /// By putting another package in the document's place.
    Package,
}

const HEADER_FOOTER_LINES: [LinesField; 6] = [
    |document| &mut document.header_lines,
    |document| &mut document.footer_lines,
    |document| &mut document.header_lines_first,
    |document| &mut document.footer_lines_first,
    |document| &mut document.header_lines_even,
    |document| &mut document.footer_lines_even,
];

impl DocumentStateDelta {
    /// What `current` differs from `before` in, holding the values of
    /// `before`; `None` when the edit changed nothing.
    pub(crate) fn since(
        mut before: WordDocument,
        current: &mut WordDocument,
        reach: EditReach,
    ) -> Option<Self> {
        let main = MainStoryDelta::since(&mut before, current, reach);
        let source = (reach == EditReach::Package)
            .then(|| (before.package.take(), before.source_archive.take()));
        let lines = HEADER_FOOTER_LINES
            .into_iter()
            .filter_map(|field| {
                let lines = field(&mut before).take();
                (lines != *field(current)).then_some((field, lines))
            })
            .collect();
        let delta = Self {
            source,
            main,
            parts: map_delta(before.parts, &current.parts, same_part),
            binary_parts: map_delta(before.binary_parts, &current.binary_parts, Vec::eq),
            comments: map_delta(before.comments, &current.comments, DocumentComment::eq),
            removed_parts: changed(before.removed_parts, &current.removed_parts),
            relationships: changed(before.relationships, &current.relationships),
            document_part: match (&before.document_part, &current.document_part) {
                (Some(old), Some(new)) if same_part(old, new) => None,
                (None, None) => None,
                _ => Some(before.document_part.take()),
            },
            numbering_part: changed(before.numbering_part, &current.numbering_part),
            styles_part: changed(before.styles_part, &current.styles_part),
            lines,
            title_page: before.title_page,
            even_and_odd_headers: before.even_and_odd_headers,
            next_revision_id: before.next_revision_id,
        };
        let changed = delta.source.is_some()
            || delta.reaches_beyond_stories()
            || !delta.parts.is_empty()
            || !delta.binary_parts.is_empty()
            || !delta.comments.is_empty()
            || delta.removed_parts.is_some()
            || delta.relationships.is_some()
            || delta.document_part.is_some()
            || !delta.lines.is_empty()
            || delta.title_page != current.title_page
            || delta.even_and_odd_headers != current.even_and_odd_headers;
        changed.then_some(delta)
    }

    /// Whether the edit can have changed how the body is laid out other than
    /// by the height of a header or footer.
    pub(crate) fn reaches_beyond_stories(&self) -> bool {
        !matches!(self.main, MainStoryDelta::Same)
            || self.numbering_part.is_some()
            || self.styles_part.is_some()
    }

    /// Swaps the kept state with the document's: undoes the edit, and called
    /// again redoes it.
    pub(crate) fn exchange(&mut self, document: &mut WordDocument) -> Result<(), String> {
        self.main.exchange(document)?;
        if let Some((package, archive)) = self.source.as_mut() {
            std::mem::swap(package, &mut document.package);
            std::mem::swap(archive, &mut document.source_archive);
        }
        exchange_map(&mut self.parts, &mut document.parts);
        exchange_map(&mut self.binary_parts, &mut document.binary_parts);
        exchange_map(&mut self.comments, &mut document.comments);
        exchange_field(&mut self.removed_parts, &mut document.removed_parts);
        exchange_field(&mut self.relationships, &mut document.relationships);
        exchange_field(&mut self.document_part, &mut document.document_part);
        exchange_field(&mut self.numbering_part, &mut document.numbering_part);
        exchange_field(&mut self.styles_part, &mut document.styles_part);
        for (field, lines) in &mut self.lines {
            std::mem::swap(lines, field(document));
        }
        std::mem::swap(&mut self.title_page, &mut document.title_page);
        std::mem::swap(
            &mut self.even_and_odd_headers,
            &mut document.even_and_odd_headers,
        );
        std::mem::swap(&mut self.next_revision_id, &mut document.next_revision_id);
        Ok(())
    }
}

impl MainStoryDelta {
    fn since(before: &mut WordDocument, current: &WordDocument, reach: EditReach) -> Self {
        let whole = |before: &mut WordDocument| {
            // Shares with what the history already holds of this document.
            before.share_states_with(current);
            let story = before.keep_story();
            current.share_states_with(before);
            Self::Whole(Box::new(story))
        };
        if reach == EditReach::Package {
            return whole(before);
        }
        let mut elements = Vec::new();
        // Without a tree on both sides the other was prepared on demand,
        // which is no edit.
        if let (Some(before), Some(current)) = (&before.raw_document, &current.raw_document) {
            changed_elements(
                before.root(),
                current.root(),
                &mut Vec::new(),
                &mut elements,
            );
        }
        if elements
            .iter()
            .any(|(_, element)| element.name != "w:sectPr")
        {
            return whole(before);
        }
        let same_model = match (&before.document, &current.document) {
            (Some(before), Some(current)) => Rc::ptr_eq(before, current),
            (None, None) => true,
            _ => false,
        };
        let Some(model) = before.document.as_deref().filter(|_| !same_model) else {
            return Self::Same;
        };
        let in_paragraphs = model
            .body
            .iter()
            .flat_map(|body| &body.elements)
            .filter_map(|element| element.as_paragraph()?.properties.as_ref()?.section.clone())
            .collect();
        Self::Sections(Box::new(SectionsDelta {
            elements,
            in_paragraphs,
            default_section: model.default_section.clone(),
            header_reference: model.header_reference.clone(),
            footer_reference: model.footer_reference.clone(),
        }))
    }

    fn exchange(&mut self, document: &mut WordDocument) -> Result<(), String> {
        match self {
            Self::Same => Ok(()),
            Self::Sections(sections) => sections.exchange(document),
            Self::Whole(story) => {
                let other = document.keep_story();
                document.put_story_back(story);
                **story = other;
                Ok(())
            }
        }
    }
}

impl SectionsDelta {
    fn exchange(&mut self, document: &mut WordDocument) -> Result<(), String> {
        if !self.elements.is_empty() {
            let raw = document
                .raw_document
                .as_mut()
                .ok_or("the document XML is unavailable")?;
            let ids = self
                .elements
                .iter()
                .map(|(path, element)| {
                    path.iter()
                        .try_fold(raw.root(), |parent, index| {
                            match parent.children.get(*index) {
                                Some(XmlNode::Element(child)) => Some(child),
                                _ => None,
                            }
                        })
                        .filter(|found| found.name == element.name)
                        .map(|found| found.id)
                })
                .collect::<Option<Vec<_>>>()
                .ok_or("the document XML no longer matches the history")?;
            let edits = ids.into_iter().zip(&mut self.elements).collect();
            raw.edit_subtrees(edits, |element, (_, other)| {
                std::mem::swap(&mut element.attributes, &mut other.attributes);
                std::mem::swap(&mut element.children, &mut other.children);
            });
        }
        let model = document
            .document_mut()
            .ok_or("the document model is unavailable")?;
        let in_paragraphs = model
            .body
            .iter_mut()
            .flat_map(|body| &mut body.elements)
            .filter_map(|element| {
                element
                    .as_paragraph_mut()?
                    .properties
                    .as_mut()?
                    .section
                    .as_mut()
            });
        for (current, other) in in_paragraphs.zip(&mut self.in_paragraphs) {
            std::mem::swap(current, other);
        }
        std::mem::swap(&mut model.default_section, &mut self.default_section);
        std::mem::swap(&mut model.header_reference, &mut self.header_reference);
        std::mem::swap(&mut model.footer_reference, &mut self.footer_reference);
        WordDocument::rebuild_section_ranges(model);
        Ok(())
    }
}

fn changed<T: PartialEq>(before: T, current: &T) -> Option<T> {
    (before != *current).then_some(before)
}

fn exchange_field<T>(kept: &mut Option<T>, current: &mut T) {
    if let Some(kept) = kept {
        std::mem::swap(kept, current);
    }
}

fn exchange_map<T>(kept: &mut MapDelta<T>, current: &mut HashMap<String, T>) {
    for (key, value) in kept {
        *value = match value.take() {
            Some(other) => current.insert(key.clone(), other),
            None => current.remove(key),
        };
    }
}

fn map_delta<T>(
    before: HashMap<String, T>,
    current: &HashMap<String, T>,
    same: impl Fn(&T, &T) -> bool,
) -> MapDelta<T> {
    let mut delta: MapDelta<T> = current
        .keys()
        .filter(|key| !before.contains_key(*key))
        .map(|key| (key.clone(), None))
        .collect();
    delta.extend(before.into_iter().filter_map(|(key, value)| {
        let kept = current.get(&key).is_some_and(|now| same(&value, now));
        (!kept).then_some((key, Some(value)))
    }));
    delta
}

/// Collects the topmost elements of `before` that `current` holds under the
/// same id with other contents. Both trees grew from one parse.
fn changed_elements(
    before: &XmlElement,
    current: &XmlElement,
    path: &mut Vec<usize>,
    changed: &mut Vec<(Vec<usize>, XmlElement)>,
) {
    let same_shape = before.name == current.name
        && before.attributes == current.attributes
        && before.children.len() == current.children.len()
        && before
            .children
            .iter()
            .zip(&current.children)
            .all(|pair| match pair {
                (XmlNode::Element(a), XmlNode::Element(b)) => a.id == b.id,
                (XmlNode::Text(a), XmlNode::Text(b))
                | (XmlNode::CData(a), XmlNode::CData(b))
                | (XmlNode::Comment(a), XmlNode::Comment(b)) => a == b,
                _ => false,
            });
    if !same_shape {
        changed.push((path.clone(), before.clone()));
        return;
    }
    for (index, pair) in before.children.iter().zip(&current.children).enumerate() {
        if let (XmlNode::Element(before), XmlNode::Element(current)) = pair {
            path.push(index);
            changed_elements(before, current, path, changed);
            path.pop();
        }
    }
}

impl WordDocument {
    /// Whether this document saves the same parts as `other` beside
    /// `document.xml`.
    pub(crate) fn shares_other_parts_with(&self, other: &Self) -> bool {
        let main = self.document_part.as_ref().map(|part| &part.path);
        self.binary_parts == other.binary_parts
            && self.removed_parts == other.removed_parts
            && self.parts.len() == other.parts.len()
            && self.parts.iter().all(|(path, part)| {
                Some(path) == main
                    || other
                        .parts
                        .get(path)
                        .is_some_and(|other| part.content == other.content)
            })
    }
}
