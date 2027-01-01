//! Paragraph numbers as REF and STYLEREF show them (ECMA-376 Part 1
//! §17.16.5.50 and §17.16.5.59): `\n` the paragraph's own number, `\r` the
//! number as seen from the field's place in the list, `\w` the number with
//! every level above it, and `\t` (or a caption's `STYLEREF n \s`) without
//! the text around the digits.

use std::collections::{HashMap, HashSet};

use jade_docx_reader::numbering::{NumberingCounter, NumberingPart};

use crate::docx_xml::{XmlElement, XmlNode, XmlNodeId};
use crate::word_document::WordDocument;

pub(crate) fn attribute<'a>(element: &'a XmlElement, name: &str) -> Option<&'a str> {
    element
        .attributes
        .iter()
        .find(|attribute| attribute.name == name)
        .map(|attribute| attribute.value.as_str())
}

pub(crate) fn child_element<'a>(element: &'a XmlElement, name: &str) -> Option<&'a XmlElement> {
    element.children.iter().find_map(|child| match child {
        XmlNode::Element(child) if child.name == name => Some(child),
        _ => None,
    })
}

/// A paragraph's own `w:numPr`: the list and level.
pub(crate) fn direct_numbering(paragraph: &XmlElement) -> Option<(String, u32)> {
    let num = child_element(child_element(paragraph, "w:pPr")?, "w:numPr")?;
    let id = child_element(num, "w:numId").and_then(|id| attribute(id, "w:val"))?;
    let level = child_element(num, "w:ilvl")
        .and_then(|level| attribute(level, "w:val"))
        .and_then(|value| value.parse().ok())
        .unwrap_or(0);
    Some((id.to_string(), level))
}

/// What Word shows for a paragraph that has no number.
pub(crate) const UNNUMBERED: &str = "0";

#[derive(Clone, Debug, PartialEq, Eq)]
struct Level {
    level: u32,
    label: String,
    /// The label without the text before, between and after its numbers.
    digits: String,
    /// Whether the label already names the levels above it (`%1.%2`).
    names_ancestors: bool,
}

/// One numbered paragraph's number: its level last, those above it first.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ParagraphNumber {
    list: String,
    levels: Vec<Level>,
}

/// Which of a paragraph's levels a field shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum NumberContext<'a> {
    Own,
    Relative(Option<&'a ParagraphNumber>),
    Full,
}

impl ParagraphNumber {
    /// The paragraph's number as the page shows it.
    pub(crate) fn label(&self) -> &str {
        self.levels.last().map_or("", |level| level.label.trim())
    }

    pub(crate) fn text(&self, context: NumberContext, digits_only: bool) -> String {
        let last = self.levels.len() - 1;
        let first = match context {
            NumberContext::Own => last,
            NumberContext::Full => 0,
            NumberContext::Relative(from) => {
                from.filter(|from| from.list == self.list)
                    .map_or(0, |from| {
                        self.levels
                            .iter()
                            .zip(&from.levels)
                            .take_while(|(own, other)| own == other)
                            .count()
                            .min(last)
                    })
            }
        };
        // A label that names the levels above it already says them.
        let first = self.levels[first..]
            .iter()
            .rposition(|level| level.names_ancestors)
            .map_or(first, |index| first + index);
        self.levels[first..]
            .iter()
            .map(|level| {
                let text = if digits_only {
                    &level.digits
                } else {
                    &level.label
                };
                // The period that ends a number is left out.
                text.trim().trim_end_matches(['.', '．'])
            })
            .collect()
    }
}

/// `label` without what its level text puts before the first and after the
/// last number, and without any words between them.
fn digits_of(template: &str, label: &str) -> String {
    let mut literals = vec![String::new()];
    let mut rest = template.chars().peekable();
    while let Some(character) = rest.next() {
        if character == '%' && rest.peek().is_some_and(char::is_ascii_digit) {
            while rest.next_if(char::is_ascii_digit).is_some() {}
            literals.push(String::new());
        } else if let Some(literal) = literals.last_mut() {
            literal.push(character);
        }
    }
    let Some(mut text) = label.strip_prefix(literals[0].as_str()) else {
        return label.to_string();
    };
    let mut digits = String::new();
    for (index, literal) in literals.iter().enumerate().skip(1) {
        let last = index + 1 == literals.len();
        let end = if last {
            text.trim_end()
                .len()
                .checked_sub(literal.trim_end().len())
                .filter(|&end| text[end..].starts_with(literal.trim_end()))
        } else if literal.is_empty() {
            text.char_indices().nth(1).map(|(end, _)| end)
        } else {
            text.find(literal.as_str())
        };
        let Some(end) = end else {
            return label.to_string();
        };
        digits.push_str(&text[..end]);
        if !last {
            digits.extend(literal.chars().filter(|c| !c.is_alphanumeric()));
            text = &text[end + literal.len()..];
        }
    }
    digits
}

fn level_of(
    numbering: &NumberingPart,
    list: &str,
    level: u32,
    counters: &NumberingCounter,
) -> Option<Level> {
    let info = numbering.get_level_info(list, level)?;
    if info.num_fmt.as_deref() == Some("bullet") {
        return None;
    }
    let label = numbering.format_number(list, level, counters);
    let template = info.lvl_text.as_deref().unwrap_or("%1.");
    let names_ancestors = (1..=level).any(|above| template.contains(&format!("%{above}")));
    (!label.is_empty()).then(|| Level {
        level,
        digits: digits_of(template, &label),
        names_ancestors,
        label,
    })
}

type NumberedParagraph = (Option<XmlNodeId>, String, u32);

/// The numbered paragraphs that hold a display equation alone, by the
/// paragraph they come before (`None`: the end). They are not among the
/// document's paragraphs to edit, but they count in their list and a
/// cross-reference can name one.
fn display_equations(
    document: &WordDocument,
) -> HashMap<Option<XmlNodeId>, Vec<NumberedParagraph>> {
    fn walk(
        element: &XmlElement,
        editable: &HashSet<XmlNodeId>,
        waiting: &mut Vec<NumberedParagraph>,
        before: &mut HashMap<Option<XmlNodeId>, Vec<NumberedParagraph>>,
    ) {
        for child in &element.children {
            let XmlNode::Element(child) = child else {
                continue;
            };
            if child.name != "w:p" {
                walk(child, editable, waiting, before);
            } else if editable.contains(&child.id) {
                if !waiting.is_empty() {
                    before.insert(Some(child.id), std::mem::take(waiting));
                }
            } else if child_element(child, "m:oMathPara").is_some() {
                if let Some((list, level)) = direct_numbering(child) {
                    waiting.push((Some(child.id), list, level));
                }
            }
        }
    }
    let mut before = HashMap::new();
    let Some(raw) = document.raw_document.as_ref() else {
        return before;
    };
    let editable = (0..document.paragraph_count())
        .filter_map(|index| document.paragraph(index)?.node_id)
        .collect();
    let mut waiting = Vec::new();
    walk(raw.root(), &editable, &mut waiting, &mut before);
    if !waiting.is_empty() {
        before.insert(None, waiting);
    }
    before
}

/// Every numbered paragraph's number, by its XML node.
pub(crate) fn paragraph_numbers(document: &WordDocument) -> HashMap<XmlNodeId, ParagraphNumber> {
    let mut numbers = HashMap::new();
    let Some(numbering) = document.numbering_part.as_ref() else {
        return numbers;
    };
    let mut counters = NumberingCounter::new();
    let mut equations = display_equations(document);
    let mut numbered = Vec::new();
    for index in 0..document.paragraph_count() {
        let Some(paragraph) = document.paragraph(index) else {
            continue;
        };
        if let Some(before) = equations.remove(&paragraph.node_id) {
            numbered.extend(before);
        }
        let own = paragraph
            .properties
            .as_ref()
            .and_then(|properties| properties.numbering.as_ref())
            .and_then(|numbering| Some((numbering.list_id()?.to_string(), numbering.level?)));
        if let Some((list, level)) = own {
            numbered.push((paragraph.node_id, list, level));
        }
    }
    numbered.extend(equations.remove(&None).unwrap_or_default());
    for (node, list, level) in &numbered {
        let (list, level) = (list.as_str(), *level);
        if !numbering.has_instance(list) {
            continue;
        }
        counters.initialize_ancestor_levels(Some(numbering), list, level);
        counters.increment_with(
            Some(numbering),
            list,
            numbering.abstract_num_id(list).unwrap_or_default(),
            level,
            numbering.start_value(list, level),
            numbering.has_start_override(list, level),
        );
        let Some(own) = level_of(numbering, list, level, &counters) else {
            continue;
        };
        let Some(node) = *node else {
            continue;
        };
        let mut levels: Vec<Level> = (0..level)
            .filter_map(|above| level_of(numbering, list, above, &counters))
            .collect();
        levels.push(own);
        numbers.insert(
            node,
            ParagraphNumber {
                list: list.to_string(),
                levels,
            },
        );
    }
    numbers
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn digits_leave_the_words_of_a_label_out() {
        for (template, label, digits) in [
            ("第%1章", "第3章", "3"),
            ("第%1章　", "第十二章　", "十二"),
            ("%1.%2", "2.10", "2.10"),
            ("Section %1.%2.", "Section 1.01.", "1.01"),
            ("%1.", "7.", "7"),
        ] {
            assert_eq!(digits_of(template, label), digits, "{template} {label}");
        }
    }
}
