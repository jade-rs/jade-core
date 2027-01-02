//! Earlier states of a document, kept for the undo history.
//!
//! Every step of the history needs the document as it was before the step. A
//! copy for each took megabytes per step on a long contract, nearly all of it
//! the same as in the step before. A kept state is built from the pieces of
//! the state kept last: it shares each paragraph and table row that is the
//! same there, so a step holds what it changed and a pointer for the rest.

use crate::document::{Body, BodyElement, Document, Paragraph, Table, TableRow};
use crate::docx_xml::XmlNodeId;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

/// What is new in a kept state.
#[derive(Debug, Default)]
pub struct Fresh {
    /// What the state takes beyond the pieces it shares with an earlier one.
    pub bytes: usize,
    /// The elements that are not as they were. The model of one is new too:
    /// what it keeps of the XML it was read from is not compared.
    pub elements: HashSet<XmlNodeId>,
}

impl Fresh {
    fn has(&self, id: Option<XmlNodeId>) -> bool {
        id.is_some_and(|id| self.elements.contains(&id))
    }
}

/// Keeps `value`, sharing `last` when it is the same.
pub fn keep_value<T: Clone + PartialEq>(
    value: &T,
    last: Option<&Rc<T>>,
    size: impl FnOnce(&T) -> usize,
    fresh: &mut Fresh,
) -> Rc<T> {
    match last {
        Some(last) if **last == *value => Rc::clone(last),
        _ => {
            fresh.bytes += size(value);
            Rc::new(value.clone())
        }
    }
}

/// Finds, for the items of a sequence in order, the item of an earlier one
/// with the same key. Items mostly stand where they stood, so the next one is
/// tried before the keys are looked up.
pub(crate) struct Alongside<'a, T, K> {
    earlier: &'a [T],
    next: usize,
    key: fn(&T) -> Option<K>,
    by_key: Option<HashMap<K, usize>>,
}

impl<'a, T, K: std::hash::Hash + Eq + Copy> Alongside<'a, T, K> {
    pub(crate) fn new(earlier: &'a [T], key: fn(&T) -> Option<K>) -> Self {
        Self {
            earlier,
            next: 0,
            key,
            by_key: None,
        }
    }

    pub(crate) fn find(&mut self, key: Option<K>) -> Option<usize> {
        let index = if self.earlier.get(self.next).map(self.key) == Some(key) {
            self.next
        } else {
            let key_of = self.key;
            let earlier = self.earlier;
            let by_key = self.by_key.get_or_insert_with(|| {
                earlier
                    .iter()
                    .enumerate()
                    .filter_map(|(index, item)| Some((key_of(item)?, index)))
                    .collect()
            });
            *by_key.get(&key?)?
        };
        self.next = index + 1;
        Some(index)
    }
}

#[derive(Clone, Debug)]
enum KeptBlock {
    Whole(Rc<BodyElement>),
    /// A table without its rows, and the rows.
    Table(Rc<(Table, Vec<Rc<TableRow>>)>),
}

impl KeptBlock {
    fn key(&self) -> Option<XmlNodeId> {
        match self {
            Self::Whole(block) => block_key(block),
            Self::Table(table) => table.0.node_id,
        }
    }

    fn keep(block: &BodyElement, last: Option<&Self>, fresh: &mut Fresh) -> Self {
        let BodyElement::Table(table) = block else {
            let last = match last {
                Some(Self::Whole(last)) => Some(last),
                _ => None,
            };
            let last = last.filter(|_| !fresh.has(block_key(block)));
            return Self::Whole(keep_value(block, last, block_bytes, fresh));
        };
        let last = match last {
            Some(Self::Table(last)) => Some(last),
            _ => None,
        };
        let mut rows = Alongside::new(last.map_or(&[][..], |last| &last.1), |row| row.node_id);
        let kept: Vec<Rc<TableRow>> = table
            .rows
            .iter()
            .map(|row| {
                let last = rows
                    .find(row.node_id)
                    .and_then(|at| Some(&last?.1[at]))
                    .filter(|_| !fresh.has(row.node_id));
                keep_value(row, last, row_bytes, fresh)
            })
            .collect();
        let shell = table.clone_without_rows();
        if let Some(last) = last {
            let same_rows = last.1.len() == kept.len()
                && last.1.iter().zip(&kept).all(|(a, b)| Rc::ptr_eq(a, b));
            if same_rows && last.0 == shell {
                return Self::Table(Rc::clone(last));
            }
        }
        Self::Table(Rc::new((shell, kept)))
    }

    fn is(&self, block: &BodyElement, replaced: &Fresh) -> bool {
        if replaced.has(self.key()) {
            return false;
        }
        match (self, block) {
            (Self::Whole(kept), block) => **kept == *block,
            (Self::Table(kept), BodyElement::Table(table)) => {
                kept.1.len() == table.rows.len()
                    && kept
                        .1
                        .iter()
                        .zip(&table.rows)
                        .all(|(kept, row)| !replaced.has(row.node_id) && **kept == *row)
                    && kept.0 == table.clone_without_rows()
            }
            _ => false,
        }
    }

    fn block(&self) -> BodyElement {
        match self {
            Self::Whole(block) => (**block).clone(),
            Self::Table(kept) => {
                let mut table = kept.0.clone();
                table.rows = kept.1.iter().map(|row| (**row).clone()).collect();
                BodyElement::from_table(table)
            }
        }
    }
}

fn block_bytes(block: &BodyElement) -> usize {
    match block {
        BodyElement::Paragraph(paragraph) => {
            std::mem::size_of::<Paragraph>()
                + std::mem::size_of_val(paragraph.runs.as_slice())
                + paragraph
                    .runs
                    .iter()
                    .map(|run| {
                        let boxed = run.text_box.iter().flat_map(|text_box| &text_box.blocks);
                        run.text.len() + boxed.map(block_bytes).sum::<usize>()
                    })
                    .sum::<usize>()
        }
        BodyElement::Table(table) => {
            std::mem::size_of::<Table>() + table.rows.iter().map(row_bytes).sum::<usize>()
        }
        BodyElement::Math(_) => std::mem::size_of::<BodyElement>(),
    }
}

fn row_bytes(row: &TableRow) -> usize {
    std::mem::size_of::<TableRow>()
        + row
            .cells
            .iter()
            .map(|cell| {
                std::mem::size_of_val(cell) + cell.blocks.iter().map(block_bytes).sum::<usize>()
            })
            .sum::<usize>()
}

fn block_key(block: &BodyElement) -> Option<XmlNodeId> {
    match block {
        BodyElement::Paragraph(paragraph) => paragraph.node_id,
        BodyElement::Table(table) => table.node_id,
        BodyElement::Math(_) => None,
    }
}

/// A document model that shares its unchanged blocks with other kept ones.
#[derive(Clone, Debug)]
pub struct KeptDocument {
    /// `None` for a document without a body.
    blocks: Option<Vec<KeptBlock>>,
    /// The document without its body's blocks.
    rest: Rc<Document>,
}

impl KeptDocument {
    pub fn keep(document: &Document, last: Option<&Self>, fresh: &mut Fresh) -> Self {
        let last_blocks = last.and_then(|last| last.blocks.as_deref()).unwrap_or(&[]);
        let mut earlier = Alongside::new(last_blocks, KeptBlock::key);
        let blocks = document.body.as_ref().map(|body| {
            body.elements
                .iter()
                .map(|block| {
                    let last = earlier.find(block_key(block)).map(|at| &last_blocks[at]);
                    KeptBlock::keep(block, last, fresh)
                })
                .collect()
        });
        let rest = document.clone_without_body();
        let rest = match last {
            Some(last) if *last.rest == rest => Rc::clone(&last.rest),
            _ => Rc::new(rest),
        };
        Self { blocks, rest }
    }

    /// Makes `document` the kept one, leaving the blocks that are the same.
    /// `replaced` names the elements that putting back the XML has replaced.
    pub fn put_back(&self, document: &mut Document, replaced: &Fresh) {
        let body = document.body.take();
        *document = (*self.rest).clone();
        let mut current: Vec<Option<BodyElement>> = body
            .map_or(Vec::new(), |body| body.elements)
            .into_iter()
            .map(Some)
            .collect();
        let keys: Vec<Option<XmlNodeId>> = current
            .iter()
            .map(|block| block.as_ref().and_then(block_key))
            .collect();
        let mut alongside = Alongside::new(&keys, |key| *key);
        document.body = self.blocks.as_ref().map(|blocks| Body {
            elements: blocks
                .iter()
                .map(|kept| {
                    alongside
                        .find(kept.key())
                        .and_then(|at| {
                            let same = current[at]
                                .as_ref()
                                .is_some_and(|block| kept.is(block, replaced));
                            if same {
                                current[at].take()
                            } else {
                                None
                            }
                        })
                        .unwrap_or_else(|| kept.block())
                })
                .collect(),
        });
    }

    /// The first block that `document` lays out otherwise than the kept one,
    /// `None` when there is none.
    pub fn first_change(&self, document: &Document) -> Option<usize> {
        let current = document
            .body
            .as_ref()
            .map_or(&[][..], |body| body.elements.as_slice());
        let kept = self.blocks.as_deref().unwrap_or(&[]);
        let same = kept
            .iter()
            .zip(current)
            .take_while(|(kept, current)| kept.is(current, &Fresh::default()))
            .count();
        let blocks = (same < kept.len().max(current.len())).then_some(same);
        let rest = first_block_laid_out_anew((*self.rest).clone(), &document.clone_without_body());
        blocks.into_iter().chain(rest).min()
    }

    pub fn document(&self) -> Document {
        let mut document = Document::default();
        self.put_back(&mut document, &Fresh::default());
        document
    }
}

/// The first block that `new` lays out otherwise than `old` although the block
/// itself is the same. Both come without a body.
fn first_block_laid_out_anew(mut old: Document, new: &Document) -> Option<usize> {
    let same_section = |index: usize| {
        let (old, new) = (old.sections.get(index), new.sections.get(index));
        // Where the last one ends follows from the blocks.
        old.zip(new)
            .is_some_and(|(old, new)| old.start == new.start && old.properties == new.properties)
    };
    let changed = (0..old.sections.len().max(new.sections.len()))
        .find(|&index| !same_section(index))
        .map(|index| {
            let start = |document: &Document| document.sections.get(index).map(|at| at.start);
            start(&old).into_iter().chain(start(new)).min().unwrap_or(0)
        });
    let last_section = (old.default_section != new.default_section)
        .then(|| new.sections.last().map_or(0, |section| section.start));
    old.sections.clone_from(&new.sections);
    old.default_section.clone_from(&new.default_section);
    // These say where something stands in the blocks.
    old.bookmarks.clone_from(&new.bookmarks);
    old.toc_fields.clone_from(&new.toc_fields);
    old.toc_entry_fields.clone_from(&new.toc_entry_fields);
    let whole = (old != *new).then_some(0);
    changed.into_iter().chain(last_section).chain(whole).min()
}
