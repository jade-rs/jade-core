//! Absolute position tabs (`w:ptab`) across text edits.
//!
//! The model holds one as a tab character plus an entry, by the tab's ordinal
//! in the paragraph, in `ParagraphProperties::positional_tabs`. Only the XML
//! element says which tab it is once the text has changed, so an edit matches
//! the tabs of the old and the new text and the model follows the XML.

use super::*;
use crate::document::PositionalTab;

/// The tab characters a paragraph's children hold, and the text around them.
pub(super) struct TabsBefore {
    text: String,
    /// The `w:ptab` of each tab, or `None` for a plain one.
    tabs: Vec<Option<XmlElement>>,
}

impl TabsBefore {
    /// `None` when none of them is a `w:ptab`.
    pub(super) fn read(children: &[XmlNode]) -> Option<Self> {
        if !children.iter().any(holds_position_tab) {
            return None;
        }
        let mut before = Self {
            text: String::new(),
            tabs: Vec::new(),
        };
        read_children(children, false, &mut before.text, &mut |tab| {
            before
                .tabs
                .push((tab.name == "w:ptab").then(|| tab.clone()));
        });
        Some(before)
    }

    /// Makes the tabs of `children`, written again from the model, that the
    /// edit left alone the `w:ptab`s they were.
    pub(super) fn restore(self, children: &mut [XmlNode]) {
        let mut text = String::new();
        read_children(children, false, &mut text, &mut |_| {});
        let kept = matching_tabs(&self.text, &text);
        let mut ordinal = 0;
        edit_tabs(children, false, &mut |tab| {
            let source = kept.get(ordinal).copied().flatten();
            ordinal += 1;
            if let Some(Some(source)) = source.and_then(|index| self.tabs.get(index)) {
                tab.name.clone_from(&source.name);
                tab.attributes.clone_from(&source.attributes);
            }
        });
    }
}

/// For each tab of `new`, the tab of `old` it is, when it stands in the text
/// the two start or end with.
pub(super) fn matching_tabs(old: &str, new: &str) -> Vec<Option<usize>> {
    let tabs = |text: &str| text.matches('\t').count();
    let start: usize = old
        .chars()
        .zip(new.chars())
        .take_while(|(old, new)| old == new)
        .map(|(ch, _)| ch.len_utf8())
        .sum();
    let end: usize = old[start..]
        .chars()
        .rev()
        .zip(new[start..].chars().rev())
        .take_while(|(old, new)| old == new)
        .map(|(ch, _)| ch.len_utf8())
        .sum();
    let (old_tabs, new_tabs) = (tabs(old), tabs(new));
    let first = tabs(&new[..start]);
    let last = tabs(&new[new.len() - end..]);
    (0..new_tabs)
        .map(|index| {
            if index < first {
                Some(index)
            } else if index >= new_tabs - last {
                Some(old_tabs - (new_tabs - index))
            } else {
                None
            }
        })
        .collect()
}

/// The entries of `positional_tabs` for a paragraph written as `children`.
/// `None` when its tabs are not the model's `runs`' tabs, one for one.
fn model_entries(children: &[XmlNode], runs: &[Run]) -> Option<Vec<PositionalTab>> {
    let mut entries = Vec::new();
    let mut count = 0;
    read_children(children, false, &mut String::new(), &mut |tab| {
        if tab.name == "w:ptab" {
            entries.push(PositionalTab::from_attributes(
                count,
                tab.attributes
                    .iter()
                    .map(|attribute| (attribute.name.as_str(), attribute.value.as_str())),
            ));
        }
        count += 1;
    });
    let in_model: usize = runs.iter().map(|run| run.text.matches('\t').count()).sum();
    (count == in_model).then_some(entries)
}

/// Gives `properties` the position tabs of a paragraph just written as
/// `children`.
pub(super) fn follow_written_tabs(
    properties: &mut Option<ParagraphProperties>,
    runs: &[Run],
    children: &[XmlNode],
) {
    let had = properties
        .as_ref()
        .and_then(|properties| properties.positional_tabs.as_ref())
        .is_some_and(|tabs| !tabs.is_empty());
    if !had && !children.iter().any(holds_position_tab) {
        return;
    }
    let Some(entries) = model_entries(children, runs) else {
        return;
    };
    properties
        .get_or_insert_with(Default::default)
        .positional_tabs = (!entries.is_empty()).then_some(entries);
}

/// Writes `tabs` as the position tabs of the paragraph `element`; its other
/// tabs become plain ones. Whether each of `tabs` was found.
pub(crate) fn write_position_tabs(element: &mut XmlElement, tabs: &[PositionalTab]) -> bool {
    let mut ordinal = 0;
    let mut found = 0;
    edit_tabs(&mut element.children, false, &mut |tab| {
        let wanted = tabs.iter().find(|wanted| wanted.ordinal == ordinal);
        ordinal += 1;
        let attributes = match wanted {
            Some(wanted) => {
                found += 1;
                wanted
                    .attributes()
                    .into_iter()
                    .map(|(name, value)| XmlAttribute {
                        name: name.to_string(),
                        value,
                    })
                    .collect()
            }
            None if tab.name == "w:ptab" => Vec::new(),
            None => return,
        };
        tab.name = if wanted.is_some() { "w:ptab" } else { "w:tab" }.to_string();
        tab.attributes = attributes;
    });
    found == tabs.len()
}

/// Properties hold tab stops, not tab characters, and a drawing's text is
/// not the paragraph's.
fn is_apart(name: &str) -> bool {
    matches!(
        name,
        "w:pPr" | "w:rPr" | "w:drawing" | "w:pict" | "w:object" | "mc:AlternateContent"
    )
}

fn holds_position_tab(node: &XmlNode) -> bool {
    matches!(node, XmlNode::Element(element)
        if element.name == "w:ptab"
            || !is_apart(&element.name) && element.children.iter().any(holds_position_tab))
}

fn read_children(
    children: &[XmlNode],
    in_run: bool,
    text: &mut String,
    tab: &mut dyn FnMut(&XmlElement),
) {
    for child in children {
        let XmlNode::Element(child) = child else {
            continue;
        };
        match child.name.as_str() {
            "w:tab" | "w:ptab" if in_run => {
                text.push('\t');
                tab(child);
            }
            "w:t" | "w:delText" => {
                for node in &child.children {
                    if let XmlNode::Text(value) | XmlNode::CData(value) = node {
                        // A literal tab in the text is no tab element.
                        text.extend(value.chars().map(|ch| if ch == '\t' { ' ' } else { ch }));
                    }
                }
            }
            name if is_apart(name) => {}
            name => read_children(&child.children, name == "w:r", text, tab),
        }
    }
}

fn edit_tabs(children: &mut [XmlNode], in_run: bool, edit: &mut dyn FnMut(&mut XmlElement)) {
    for child in children {
        let XmlNode::Element(child) = child else {
            continue;
        };
        match child.name.as_str() {
            "w:tab" | "w:ptab" if in_run => edit(child),
            name if is_apart(name) => {}
            name => {
                let in_run = name == "w:r";
                edit_tabs(&mut child.children, in_run, edit);
            }
        }
    }
}
