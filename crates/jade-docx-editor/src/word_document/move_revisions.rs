//! Named move groups in the round-trip WordprocessingML. Range IDs join each
//! start to its end. The range name joins the source to the destination.

use super::{DocxXmlDocument, NoteKind, WordDocument, XmlElement, XmlNode};
use std::collections::{HashMap, HashSet};

#[derive(Default)]
struct MoveRange<'xml> {
    start: Option<(&'xml str, usize)>,
    end: Option<usize>,
    starts: u8,
    duplicate_end: bool,
}

#[derive(Default)]
struct MoveSide<'xml> {
    revisions: Vec<Option<&'xml str>>,
    ranges: HashMap<&'xml str, MoveRange<'xml>>,
    ambiguous_names: HashSet<&'xml str>,
}

#[derive(Default)]
struct MoveIndex<'xml> {
    groups: Vec<Vec<&'xml str>>,
    /// Tracks occurrence counts for all revision IDs, including other kinds
    /// and stories. A reused ID cannot safely select a whole move.
    revision_ids: HashMap<&'xml str, u8>,
}

fn local_name(name: &str) -> &str {
    name.rsplit(':').next().unwrap_or(name)
}

fn attribute<'a>(element: &'a XmlElement, name: &str) -> Option<&'a str> {
    element.attributes.iter().find_map(|attribute| {
        (local_name(&attribute.name) == name && !attribute.value.is_empty())
            .then_some(attribute.value.as_str())
    })
}

fn story_boundary(local: &str) -> bool {
    matches!(
        local,
        "footnote" | "endnote" | "txbxContent" | "hdr" | "ftr" | "comment"
    )
}

fn trailing_range_marker(node: &XmlNode) -> bool {
    match node {
        XmlNode::Element(element) => matches!(
            local_name(&element.name),
            "moveFromRangeEnd"
                | "moveToRangeEnd"
                | "bookmarkEnd"
                | "commentRangeEnd"
                | "permEnd"
                | "proofErr"
        ),
        XmlNode::Text(text) => text.trim().is_empty(),
        _ => false,
    }
}

impl<'xml> MoveIndex<'xml> {
    fn read_story(&mut self, root: &'xml XmlElement) {
        let mut sides = [MoveSide::default(), MoveSide::default()];
        self.visit(root, &mut sides, true);
        let mut by_name = HashMap::<_, [Option<&[Option<&str>]>; 2]>::new();
        let mut ambiguous = HashSet::new();
        for (direction, side) in sides.iter().enumerate() {
            ambiguous.extend(&side.ambiguous_names);
            let mut ranges: Vec<_> = side
                .ranges
                .values()
                .filter_map(|range| {
                    let (name, start) = range.start?;
                    if range.starts != 1
                        || range.duplicate_end
                        || range.end.is_none_or(|end| end < start)
                    {
                        ambiguous.insert(name);
                        return None;
                    }
                    Some((start, range.end?, name))
                })
                .collect();
            ranges.sort_unstable();
            let mut farthest: Option<(usize, &str)> = None;
            for (start, end, name) in ranges {
                if let Some((previous_end, previous_name)) = farthest {
                    if start < previous_end && start < end {
                        ambiguous.extend([previous_name, name]);
                    }
                }
                if farthest.is_none_or(|(previous_end, _)| end > previous_end) {
                    farthest = Some((end, name));
                }
                let slot = &mut by_name.entry(name).or_default()[direction];
                if slot.replace(&side.revisions[start..end]).is_some() {
                    ambiguous.insert(name);
                }
            }
        }
        for (name, sides) in by_name {
            let [Some(source), Some(destination)] = sides else {
                continue;
            };
            if ambiguous.contains(name) || source.is_empty() || destination.is_empty() {
                continue;
            }
            if let Some(ids) = source
                .iter()
                .chain(destination)
                .copied()
                .collect::<Option<Vec<_>>>()
            {
                self.groups.push(ids);
            }
        }
    }

    fn visit(
        &mut self,
        element: &'xml XmlElement,
        sides: &mut [MoveSide<'xml>; 2],
        story_root: bool,
    ) {
        let local = local_name(&element.name);
        if !story_root && story_boundary(local) {
            self.read_story(element);
            return;
        }
        let id = attribute(element, "id");
        if matches!(
            local,
            "ins"
                | "del"
                | "moveFrom"
                | "moveTo"
                | "cellIns"
                | "cellDel"
                | "cellMerge"
                | "tblGridChange"
        ) || local.ends_with("PrChange")
        {
            if let Some(id) = id {
                let count = self.revision_ids.entry(id).or_default();
                *count = count.saturating_add(1);
            }
        }
        let direction = usize::from(local.starts_with("moveTo"));
        match local {
            "moveFromRangeStart" | "moveToRangeStart" | "moveFromRangeEnd" | "moveToRangeEnd" => {
                let side = &mut sides[direction];
                let position = side.revisions.len();
                if local.ends_with("Start") {
                    let name = attribute(element, "name");
                    if let Some(id) = id {
                        let range = side.ranges.entry(id).or_default();
                        range.starts = range.starts.saturating_add(1);
                        if range.starts == 1 {
                            range.start = name.map(|name| (name, position));
                        } else if let Some(name) = name {
                            side.ambiguous_names.insert(name);
                        }
                    } else if let Some(name) = name {
                        side.ambiguous_names.insert(name);
                    }
                } else if let Some(id) = id {
                    let range = side.ranges.entry(id).or_default();
                    range.duplicate_end |= range.end.replace(position).is_some();
                }
                return;
            }
            "moveFrom" | "moveTo" => sides[direction].revisions.push(id),
            // The content under a property change is the previous value,
            // whose move marks do not participate in a current decision.
            _ if local.ends_with("PrChange") => return,
            _ => {}
        }
        let visit_children = |this: &mut Self,
                              nodes: &'xml [XmlNode],
                              properties: Option<bool>,
                              sides: &mut [MoveSide<'xml>; 2]| {
            for node in nodes {
                if let XmlNode::Element(child) = node {
                    let is_properties = local_name(&child.name) == "pPr";
                    if properties.is_none_or(|wanted| wanted == is_properties) {
                        this.visit(child, sides, false);
                    }
                }
            }
        };
        if local == "p" {
            // A paragraph's properties carry its final mark although they
            // precede its text in XML. A range end at the very end of a moved
            // paragraph can be stored inline after the paragraph's last run.
            let trailing = element
                .children
                .iter()
                .rposition(|node| !trailing_range_marker(node))
                .map_or(0, |index| index + 1);
            let (content, end_markers) = element.children.split_at(trailing);
            visit_children(self, content, Some(false), sides);
            visit_children(self, content, Some(true), sides);
            visit_children(self, end_markers, None, sides);
        } else {
            visit_children(self, &element.children, None, sides);
        }
    }
}

impl WordDocument {
    /// Complete named groups in the main part touched by these revision IDs.
    /// Malformed ranges and conflicting IDs cannot expand a decision.
    /// Neither can IDs the notes use too if the decision is `by_id` alone:
    /// it would reach them.
    pub(crate) fn named_move_groups(
        &self,
        selected: &HashSet<&str>,
        by_id: bool,
    ) -> Vec<Vec<&str>> {
        let Some(raw) = self.raw_document.as_ref().filter(|_| !selected.is_empty()) else {
            return Vec::new();
        };
        let mut index = MoveIndex::default();
        index.read_story(raw.root());
        let mut groups: Vec<_> = index
            .groups
            .into_iter()
            .filter(|group| {
                group.iter().any(|id| selected.contains(id))
                    && group
                        .iter()
                        .all(|id| index.revision_ids.get(id) == Some(&1))
            })
            .collect();
        for kind in [NoteKind::Footnote, NoteKind::Endnote] {
            if groups.is_empty() || !by_id {
                break;
            }
            let Ok(part) = self.resolve_existing_notes_part_path(kind) else {
                continue;
            };
            let Some(content) = self.read_xml_part_content(&part) else {
                continue;
            };
            let Ok(notes) = DocxXmlDocument::parse(&content) else {
                return Vec::new();
            };
            let mut note_revisions = MoveIndex::default();
            note_revisions.read_story(notes.root());
            groups.retain(|group| {
                group
                    .iter()
                    .all(|id| !note_revisions.revision_ids.contains_key(id))
            });
        }
        groups
    }
}
