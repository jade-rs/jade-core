//! Earlier states of an XML tree that share the elements they have in common;
//! see [`crate::kept`].

use super::{
    DocxXmlDocument, JournalSlot, NodeIndex, XmlDeclaration, XmlElement, XmlNode, XmlNodeId,
};
use crate::kept::{keep_value, Alongside, Fresh};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

/// A [`DocxXmlDocument`] kept for the undo history.
#[derive(Clone, Debug)]
pub struct KeptXml {
    root: KeptNode,
    next_id: u32,
    next_drawing_object_id: Option<u32>,
    declaration: XmlDeclaration,
    self_closing_elements: Rc<HashSet<XmlNodeId>>,
    explicit_empty_elements: Rc<HashSet<XmlNodeId>>,
    changes: Option<Rc<HashSet<XmlNodeId>>>,
    source_len: usize,
}

#[derive(Clone, Debug)]
enum KeptNode {
    Whole(Rc<XmlNode>),
    /// An element around paragraphs or rows: itself without its children, and
    /// they.
    Around(Rc<(XmlElement, Vec<KeptNode>)>),
}

/// Whether the children of `element` are kept one by one.
fn holds_blocks(element: &XmlElement) -> bool {
    matches!(
        element.name.as_str(),
        "w:document" | "w:body" | "w:tbl" | "w:sdt" | "w:sdtContent"
    )
}

fn without_children(element: &XmlElement) -> XmlElement {
    XmlElement {
        id: element.id,
        name: element.name.clone(),
        attributes: element.attributes.clone(),
        children: Vec::new(),
    }
}

fn is_same_shell(a: &XmlElement, b: &XmlElement) -> bool {
    a.id == b.id && a.name == b.name && a.attributes == b.attributes
}

fn node_id(node: &XmlNode) -> Option<XmlNodeId> {
    match node {
        XmlNode::Element(element) => Some(element.id),
        _ => None,
    }
}

fn node_bytes(node: &XmlNode) -> usize {
    match node {
        XmlNode::Element(element) => {
            let attributes: usize = element
                .attributes
                .iter()
                .map(|attribute| 48 + attribute.name.len() + attribute.value.len())
                .sum();
            64 + element.name.len()
                + attributes
                + element.children.iter().map(node_bytes).sum::<usize>()
        }
        XmlNode::Text(text) | XmlNode::CData(text) | XmlNode::Comment(text) => 64 + text.len(),
    }
}

impl KeptNode {
    fn key(&self) -> Option<XmlNodeId> {
        match self {
            Self::Whole(node) => node_id(node),
            Self::Around(kept) => Some(kept.0.id),
        }
    }

    fn keep(node: &XmlNode, last: Option<&Self>, fresh: &mut Fresh) -> Self {
        match node {
            XmlNode::Element(element) if holds_blocks(element) => {
                Self::keep_around(element, last, fresh)
            }
            node => {
                let last = match last {
                    Some(Self::Whole(last)) => Some(last),
                    _ => None,
                };
                let kept = keep_value(node, last, node_bytes, fresh);
                if !last.is_some_and(|last| Rc::ptr_eq(last, &kept)) {
                    fresh.elements.extend(node_id(node));
                }
                Self::Whole(kept)
            }
        }
    }

    fn keep_around(element: &XmlElement, last: Option<&Self>, fresh: &mut Fresh) -> Self {
        let last = match last {
            Some(Self::Around(last)) => Some(last),
            _ => None,
        };
        let last_children = last.map_or(&[][..], |last| &last.1);
        let mut earlier = Alongside::new(last_children, Self::key);
        let children: Vec<Self> = element
            .children
            .iter()
            .map(|child| {
                let last = earlier.find(node_id(child)).map(|at| &last_children[at]);
                Self::keep(child, last, fresh)
            })
            .collect();
        if let Some(last) = last {
            let same = is_same_shell(&last.0, element)
                && last.1.len() == children.len()
                && last
                    .1
                    .iter()
                    .zip(&children)
                    .all(|(a, b)| a.is_shared_with(b));
            if same {
                return Self::Around(Rc::clone(last));
            }
        }
        fresh.elements.insert(element.id);
        Self::Around(Rc::new((without_children(element), children)))
    }

    fn is_shared_with(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Whole(a), Self::Whole(b)) => Rc::ptr_eq(a, b),
            (Self::Around(a), Self::Around(b)) => Rc::ptr_eq(a, b),
            _ => false,
        }
    }

    /// The kept node, made of `current` as far as that is the same.
    fn node(&self, current: Option<XmlNode>, replaced: &mut Fresh) -> XmlNode {
        match (self, current) {
            (Self::Whole(kept), Some(current)) if **kept == current => current,
            (Self::Whole(kept), _) => {
                replaced.elements.extend(node_id(kept));
                (**kept).clone()
            }
            (Self::Around(kept), current) => {
                let children = match current {
                    Some(XmlNode::Element(current)) => current.children,
                    _ => Vec::new(),
                };
                XmlNode::Element(kept_element(kept, children, replaced))
            }
        }
    }
}

fn kept_element(
    kept: &(XmlElement, Vec<KeptNode>),
    current: Vec<XmlNode>,
    replaced: &mut Fresh,
) -> XmlElement {
    let keys: Vec<Option<XmlNodeId>> = current.iter().map(node_id).collect();
    let mut alongside = Alongside::new(&keys, |key| *key);
    let mut current: Vec<Option<XmlNode>> = current.into_iter().map(Some).collect();
    let mut element = kept.0.clone();
    element.children = kept
        .1
        .iter()
        .map(|kept| {
            let current = alongside.find(kept.key()).and_then(|at| current[at].take());
            kept.node(current, replaced)
        })
        .collect();
    element
}

fn keep_ids(
    ids: &HashSet<XmlNodeId>,
    last: Option<&Rc<HashSet<XmlNodeId>>>,
) -> Rc<HashSet<XmlNodeId>> {
    keep_value(ids, last, |_| 0, &mut Fresh::default())
}

impl DocxXmlDocument {
    /// Keeps the tree, sharing the elements that are as in `last`.
    pub fn keep(&self, last: Option<&KeptXml>, fresh: &mut Fresh) -> KeptXml {
        KeptXml {
            root: KeptNode::keep_around(&self.root, last.map(|last| &last.root), fresh),
            next_id: self.next_id,
            next_drawing_object_id: self.next_drawing_object_id,
            declaration: self.declaration.clone(),
            self_closing_elements: keep_ids(
                &self.self_closing_elements,
                last.map(|last| &last.self_closing_elements),
            ),
            explicit_empty_elements: keep_ids(
                &self.explicit_empty_elements,
                last.map(|last| &last.explicit_empty_elements),
            ),
            changes: self
                .changes
                .as_ref()
                .map(|changes| Rc::new(changes.clone())),
            source_len: self.source_len,
        }
    }

    /// Makes this tree the kept one, leaving the elements that are the same.
    /// Returns which were not.
    pub fn put_back(&mut self, kept: &KeptXml) -> Fresh {
        let mut replaced = Fresh::default();
        let current = std::mem::take(&mut self.root.children);
        if let KeptNode::Around(root) = &kept.root {
            self.root = kept_element(root, current, &mut replaced);
        }
        self.next_id = kept.next_id;
        self.next_drawing_object_id = kept.next_drawing_object_id;
        self.declaration = kept.declaration.clone();
        self.self_closing_elements = (*kept.self_closing_elements).clone();
        self.explicit_empty_elements = (*kept.explicit_empty_elements).clone();
        self.changes = kept.changes.as_deref().cloned();
        self.source_len = kept.source_len;
        self.journal = JournalSlot::default();
        self.rebuild_index();
        replaced
    }
}

impl DocxXmlDocument {
    /// Gives the elements the ids they have in `written`, the tree this one
    /// was read back from. An element without one there gets a new id.
    ///
    /// Read back, a tree numbers its elements from one again, and everything
    /// kept of the document before would look changed.
    pub fn take_ids_from(&mut self, written: &Self) {
        let mut ids = TakenIds {
            next: written.next_id.max(1),
            taken: HashSet::new(),
            by_read: HashMap::new(),
        };
        ids.take(&mut self.root, Some(&written.root));
        let renamed = |elements: &HashSet<XmlNodeId>| {
            elements
                .iter()
                .filter_map(|id| ids.by_read.get(id).copied())
                .collect()
        };
        self.self_closing_elements = renamed(&self.self_closing_elements);
        self.explicit_empty_elements = renamed(&self.explicit_empty_elements);
        self.next_id = ids.next;
        self.rebuild_index();
    }
}

struct TakenIds {
    next: u32,
    taken: HashSet<XmlNodeId>,
    by_read: HashMap<XmlNodeId, XmlNodeId>,
}

impl TakenIds {
    fn take(&mut self, element: &mut XmlElement, written: Option<&XmlElement>) {
        let id = written
            .map(|written| written.id)
            .filter(|id| id.raw() != 0 && self.taken.insert(*id))
            .unwrap_or_else(|| {
                self.next += 1;
                XmlNodeId::new(self.next - 1)
            });
        self.by_read.insert(element.id, id);
        element.id = id;
        // Writing puts some children in another order, but not those of one
        // name among themselves.
        let mut left: Vec<Option<&XmlElement>> = written
            .iter()
            .flat_map(|written| &written.children)
            .filter_map(|child| match child {
                XmlNode::Element(child) => Some(Some(child)),
                _ => None,
            })
            .collect();
        let mut first = 0;
        for child in &mut element.children {
            let XmlNode::Element(child) = child else {
                continue;
            };
            while left.get(first).is_some_and(Option::is_none) {
                first += 1;
            }
            let written = left
                .iter_mut()
                .skip(first)
                .find(|written| written.is_some_and(|written| written.name == child.name))
                .and_then(Option::take);
            self.take(child, written);
        }
    }
}

impl KeptXml {
    pub fn document(&self) -> DocxXmlDocument {
        let mut document = DocxXmlDocument {
            root: XmlElement {
                id: XmlNodeId::new(0),
                name: String::new(),
                attributes: Vec::new(),
                children: Vec::new(),
            },
            index: NodeIndex::default(),
            next_id: 0,
            declaration: XmlDeclaration::default(),
            next_drawing_object_id: None,
            self_closing_elements: HashSet::new(),
            explicit_empty_elements: HashSet::new(),
            journal: JournalSlot::default(),
            changes: None,
            source_len: 0,
        };
        document.put_back(self);
        document
    }
}
