//! A new text for a note that keeps what the words that stay look like.

use super::content_revisions::{align, attribute, elements, is_revision, takes_out};
use super::*;

/// A character of the note's text, by its place in the paragraph.
#[derive(Clone, Copy)]
struct Place {
    character: char,
    /// The `w:t`, or the element that stands for the character.
    element: XmlNodeId,
    run: XmlNodeId,
    is_text: bool,
}

/// The text of `element` in order, or `None` when it holds what a plain text
/// does not say, which writing the text anew would lose.
fn places(element: &XmlElement, run: Option<XmlNodeId>, out: &mut Vec<Place>) -> Option<()> {
    for child in elements(&element.children) {
        match (child.name.as_str(), run) {
            ("w:pPr" | "w:rPr" | "w:footnoteRef" | "w:endnoteRef" | "w:proofErr", _) => {}
            _ if takes_out(child) => {}
            _ if is_revision(child) => places(child, None, out)?,
            ("w:r", None) => places(child, Some(child.id), out)?,
            ("w:t", Some(run)) => {
                for node in &child.children {
                    if let XmlNode::Text(text) = node {
                        out.extend(text.chars().map(|character| Place {
                            character,
                            element: child.id,
                            run,
                            is_text: true,
                        }));
                    }
                }
            }
            ("w:tab", Some(run)) => out.push(Place {
                character: '\t',
                element: child.id,
                run,
                is_text: false,
            }),
            _ => return None,
        }
    }
    Some(())
}

/// The start and end of each word in `text`, and of each other character.
fn words(text: &[char]) -> Vec<(usize, usize)> {
    let mut words: Vec<(usize, usize)> = Vec::new();
    for (at, character) in text.iter().enumerate() {
        match words.last_mut() {
            Some((_, end))
                if character.is_ascii_alphanumeric() && text[at - 1].is_ascii_alphanumeric() =>
            {
                *end = at + 1;
            }
            _ => words.push((at, at + 1)),
        }
    }
    words
}

/// The part `content` with `text` as the text of the note `id`, or `None`
/// when the note is more than one paragraph of text.
fn with_note_text(content: &str, tag: &str, id: &str, text: &str) -> Option<String> {
    let mut part = DocxXmlDocument::parse(content).ok()?;
    let mut old = Vec::new();
    {
        let note = elements(&part.root().children)
            .find(|note| note.name == tag && attribute(note, "w:id") == Some(id))?;
        let mut blocks = elements(&note.children);
        let paragraph = blocks.next().filter(|block| block.name == "w:p")?;
        if blocks.next().is_some() {
            return None;
        }
        places(paragraph, None, &mut old)?;
    }
    // The space Word puts after the note's number is no part of its text.
    let is_spaced = old.first().is_some_and(|place| place.character == ' ');
    let first = usize::from(is_spaced);
    let kept: Vec<char> = old[first..].iter().map(|place| place.character).collect();
    if kept.is_empty() {
        return None;
    }
    let new: Vec<char> = text.chars().collect();
    let (old_words, new_words) = (words(&kept), words(&new));
    let matched = align(old_words.len(), new_words.len(), |a, b| {
        kept[old_words[a].0..old_words[a].1] == new[new_words[b].0..new_words[b].1]
    });

    // What each element holds afterwards, as the characters put in go where
    // the ones they stand for were.
    let mut texts: HashMap<XmlNodeId, String> = HashMap::new();
    for place in &old {
        texts.entry(place.element).or_default();
    }
    if is_spaced {
        texts.get_mut(&old[0].element)?.push(' ');
    }
    let places = &old[first..];
    let mut next = 0;
    let mut holder = places.iter().find(|place| place.is_text)?.element;
    for (word, (start, end)) in new_words.iter().enumerate() {
        match matched[word] {
            Some(index) => {
                for place in &places[old_words[index].0..old_words[index].1] {
                    texts.get_mut(&place.element)?.push(place.character);
                    if place.is_text {
                        holder = place.element;
                    }
                }
                next = old_words[index].1;
            }
            None => {
                // In place of what goes here, or else after what stays.
                let end_of_gap = matched[word..]
                    .iter()
                    .flatten()
                    .next()
                    .map_or(places.len(), |&index| old_words[index].0);
                if let Some(place) = places[next.min(end_of_gap)..end_of_gap]
                    .iter()
                    .find(|place| place.is_text)
                {
                    holder = place.element;
                }
                next = end_of_gap;
                texts.get_mut(&holder)?.extend(&new[*start..*end]);
            }
        }
    }

    let runs: HashSet<XmlNodeId> = old.iter().map(|place| place.run).collect();
    for (id, text) in texts {
        let element = part.element_mut(id)?;
        if element.name == "w:t" {
            element.children = vec![XmlNode::Text(text)];
            element
                .attributes
                .retain(|attribute| attribute.name != "xml:space");
            element.attributes.push(XmlAttribute {
                name: "xml:space".into(),
                value: "preserve".into(),
            });
        } else if text.is_empty() {
            element.name = "w:t".into();
            element.children = Vec::new();
        }
    }
    for run in runs {
        let run = part.element_mut(run)?;
        run.children.retain(|node| {
            !matches!(node, XmlNode::Element(text) if text.name == "w:t"
                && text.children.iter().all(|node| matches!(node, XmlNode::Text(text) if text.is_empty())))
        });
        if elements(&run.children).all(|child| child.name == "w:rPr") {
            run.name = String::new();
        }
    }
    let root = part.root().id;
    remove_emptied(part.element_mut(root)?);
    part.to_string().ok()
}

/// Takes out the runs left without a name for having nothing in them, and
/// the insertions left without a run.
fn remove_emptied(element: &mut XmlElement) {
    element.children.retain_mut(|node| {
        let XmlNode::Element(child) = node else {
            return true;
        };
        let had_content = !child.children.is_empty();
        remove_emptied(child);
        let lost_its_runs = had_content && child.children.is_empty() && is_revision(child);
        !child.name.is_empty() && !lost_its_runs
    });
}

impl WordDocument {
    /// Gives the note `id` the text `text`, the words that stay as they
    /// were. `false` when the note is no single paragraph of text.
    pub(super) fn edit_note_text(
        &mut self,
        kind: NoteKind,
        part: &str,
        id: &str,
        text: &str,
    ) -> Result<bool, String> {
        let content = self
            .read_xml_part_content(part)
            .and_then(|content| with_note_text(&content, kind.note_tag(), id, text));
        let Some(content) = content else {
            return Ok(false);
        };
        let part = part.to_string();
        let mut rewrite: rewrite::XmlRewrite = Box::new(move |_, document| {
            document.upsert_xml_part_content(&part, content.clone());
            Ok(rewrite::CaretAfter::Keep)
        });
        self.rewrite_document_xml(&mut rewrite)?;
        Ok(true)
    }
}
