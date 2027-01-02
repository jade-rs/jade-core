//! 旧と新の docx を、変更履歴付きの 1 つの docx に合成する。
//!
//! 「変更後のみ」では消えた条項が見えない。かといって画面に赤い枠で挟み込むと、
//! 実際の紙面とは違う見え方になる。Word が昔から持っている変更履歴
//! (`w:ins` / `w:del`) に落とし込めば、**本物の組版のまま**入った文字と消えた
//! 文字を並べられる。描く側も既存の変更履歴表示に乗せるだけで済む。
//!
//! 中身は新しい側の docx を土台にして `word/document.xml` だけ差し替える。
//! スタイルや画像は新しい側のものをそのまま使う。
//!
//! # 限り
//!
//! 消えた段落は旧の側から XML ごと持ってくる。旧にしかないスタイルを参照して
//! いると、新の側の定義で描かれる。旧にしかない画像・リンク・脚注は、参照先が
//! 新の側に無いので落とす (`revision::Carried`)。
//!
//! 動いただけのものには印を付けない。印が要るなら先に `docx_diff::split_moves`
//! で分ける。古いアプリ向けの写し (`mc:Fallback`) の中は新の側のまま出す。

mod fragment;
mod markup;
mod package;
mod paragraph;
mod revision;
mod story;

use std::borrow::Cow;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::{Cursor, Read, Seek, Write};
use std::ops::Range;
use std::rc::Rc;

use anyhow::{Context, Result};
use docx_diff::{BlockChange, ChangeKind, DocumentDiff, RowChange, TableChange};
pub use story::{diff_stories, Story};
use story::{part_path, NoteKey, NoteKind, Parts, Place};
use zip::write::SimpleFileOptions;
use zip::{ZipArchive, ZipWriter};

use fragment::{BlockId, Body};
use markup::{attribute, children, content_of, open_and_close, tags};
use revision::{cells_of, mark_block, mark_row, mark_table, rows_of, Carried, Mode, RevisionIds};

const DOCUMENT_PART: &str = "word/document.xml";
const RELATIONSHIPS_PART: &str = "word/_rels/document.xml.rels";
const CONTENT_TYPES_PART: &str = "[Content_Types].xml";

/// 旧と新から、変更履歴付きの docx を組み立てる。
pub fn merge(old_docx: &[u8], new_docx: &[u8], diff: &DocumentDiff) -> Result<Vec<u8>> {
    merge_with(old_docx, new_docx, diff, RevisionIds::default())
}

/// [`merge`] with the changes put down to `author` at `date` (an ISO 8601
/// time), as Word's 文書の比較 labels them with the name it is given.
pub fn merge_labelled(
    old_docx: &[u8],
    new_docx: &[u8],
    diff: &DocumentDiff,
    author: &str,
    date: &str,
) -> Result<Vec<u8>> {
    merge_with(
        old_docx,
        new_docx,
        diff,
        RevisionIds::labelled(author, date),
    )
}

/// [`merge_labelled`] with the changes of the notes, headers and footers
/// that [`diff_stories`] found marked too.
pub fn merge_with_stories(
    old_docx: &[u8],
    new_docx: &[u8],
    diff: &DocumentDiff,
    stories: &[Story],
    author: &str,
    date: &str,
) -> Result<Vec<u8>> {
    merge_parts(
        old_docx,
        new_docx,
        diff,
        stories,
        RevisionIds::labelled(author, date),
    )
}

fn merge_with(
    old_docx: &[u8],
    new_docx: &[u8],
    diff: &DocumentDiff,
    ids: RevisionIds,
) -> Result<Vec<u8>> {
    merge_parts(old_docx, new_docx, diff, &[], ids)
}

fn merge_parts(
    old_docx: &[u8],
    new_docx: &[u8],
    diff: &DocumentDiff,
    stories: &[Story],
    mut ids: RevisionIds,
) -> Result<Vec<u8>> {
    let mut old_parts = Parts::open(old_docx)?;
    let mut new_parts = Parts::open(new_docx)?;
    // The diff numbers blocks as extraction reads them, under `w:` names.
    let old_xml = old_parts.read(DOCUMENT_PART).context("旧の document.xml")?;
    let new_xml = new_parts.read(DOCUMENT_PART).context("新の document.xml")?;
    let old_body = Body::parse(&old_xml).context("旧の本文")?;
    let new_body = Body::parse(&new_xml).context("新の本文")?;
    let mut carried = carried(
        &mut old_parts.archive,
        DOCUMENT_PART,
        &mut new_parts.archive,
        DOCUMENT_PART,
    );

    let note = |place: &Option<Place>| place.as_ref().and_then(|place| place.note.clone());
    let mut kept_notes: HashMap<NoteKey, NoteKey> = stories
        .iter()
        .filter_map(|story| Some((note(&story.new)?, note(&story.old)?)))
        .collect();
    let moved = story::moved_notes(&old_body, &new_body, diff, &kept_notes);
    kept_notes.retain(|key, _| !moved.contains(key));

    // パーツごとの書き換え。新の側の範囲と、そこへ置く XML。
    let mut edits: HashMap<String, Vec<(Range<usize>, String)>> = HashMap::new();
    // 組ませた旧の側のパーツ。持ってきた XML の名前空間はここにある。
    let mut sources: HashMap<String, Rc<str>> = HashMap::new();
    let mut merged: HashMap<String, String> = HashMap::new();
    // 新旧のパーツの組ごとの、持ってこられる参照。
    let mut insides: HashMap<(String, String), Rc<Carried>> = HashMap::new();
    let (mut added_notes, mut gone_notes) = (HashSet::new(), HashSet::new());
    let mut inside = |from: &mut Parts<'_>, old: &str, to: &mut Parts<'_>, new: &str| {
        let key = (old.to_string(), new.to_string());
        let made = insides.entry(key).or_insert_with(|| {
            Rc::new(self::carried(&mut from.archive, old, &mut to.archive, new))
        });
        Rc::clone(made)
    };
    let mut next_ids: HashMap<NoteKind, i64> = HashMap::new();
    for story in stories {
        let moved = note(&story.new).is_some_and(|key| moved.contains(&key));
        let gone = story.old.as_ref().filter(|_| moved || story.new.is_none());
        if let Some((place, key)) = gone.and_then(|place| Some((place, place.note.as_ref()?))) {
            // 消えた脚注は新の側へ写し、消した参照から指す。同じ番号の脚注が
            // 新の側にもあっても、そちらは足されたものかもしれない。
            let inside = inside(&mut old_parts, &place.part, &mut new_parts, &place.part);
            let old = old_parts.read(&place.part)?;
            let new = match new_parts.read(&place.part) {
                Ok(new) => new,
                Err(_) => match adopt_notes(&old, key.0, &mut new_parts, &mut merged) {
                    Some(new) => new,
                    None => continue,
                },
            };
            let (Some(range), Some(end)) = (old_parts.content(place), new.rfind("</")) else {
                continue;
            };
            let part = edits.entry(place.part.clone()).or_default();
            let next = next_ids
                .entry(key.0)
                .or_insert_with(|| next_note_id(&new, key.0));
            let id = *next;
            *next += 1;
            let content = mark_block(&old[range], Mode::Delete, &mut ids, &inside);
            let element = key.0.element();
            part.push((
                end..end,
                format!(r#"<{element} w:id="{id}">{content}</{element}>"#),
            ));
            carried.note_ids.insert(key.clone(), id.to_string());
            sources.entry(place.part.clone()).or_insert(old);
            gone_notes.insert(key.clone());
        }
        let Some(place) = &story.new else { continue };
        let new = new_parts.read(&place.part)?;
        let Some(range) = new_parts.content(place) else {
            continue;
        };
        if let Some(key) = place.note.as_ref().filter(|_| moved || story.old.is_none()) {
            added_notes.insert(key.clone());
            let content = mark_block(
                &new[range.clone()],
                Mode::Insert,
                &mut ids,
                &Carried::default(),
            );
            edits
                .entry(place.part.clone())
                .or_default()
                .push((range, content));
            continue;
        }
        if story
            .blocks
            .iter()
            .all(|block| block.kind() == ChangeKind::Unchanged)
        {
            continue;
        }
        let old_part = story.old.as_ref().map_or("", |place| place.part.as_str());
        let inside = inside(&mut old_parts, old_part, &mut new_parts, &place.part);
        let mut old = story::wrap("", &(0..0));
        if let Some(from) = &story.old {
            let xml = old_parts.read(&from.part)?;
            if let Some(range) = old_parts.content(from) {
                old = story::wrap(&xml, &range);
                sources.entry(place.part.clone()).or_insert(xml);
            }
        }
        let new = story::wrap(&new, &range);
        let mut merger = Merger {
            old: Body::parse(&old)?,
            new: Body::parse(&new)?,
            carried: &inside,
            ids,
            added_notes: HashSet::new(),
            gone_notes: HashSet::new(),
            kept_notes: HashMap::new(),
        };
        let merged = merger.story(&story.blocks);
        ids = merger.ids;
        let part = edits.entry(place.part.clone()).or_default();
        part.push((range, merged));
    }

    let mut merger = Merger {
        old: old_body,
        new: new_body,
        carried: &carried,
        ids,
        added_notes,
        gone_notes,
        kept_notes,
    };
    let document = package::with_namespaces(merger.document(&diff.blocks), &old_xml);
    merged.insert(DOCUMENT_PART.to_string(), document);
    for (part, mut edits) in edits {
        let xml = new_parts.read(&part)?;
        edits.sort_by_key(|(range, _)| (range.start, range.end));
        let mut out = String::with_capacity(xml.len() + 256);
        let mut at = 0usize;
        for (range, text) in edits {
            out.push_str(&xml[at..range.start]);
            out.push_str(&text);
            at = range.end;
        }
        out.push_str(&xml[at..]);
        let source = sources.get(&part).map_or("", |xml| &**xml);
        let out = package::with_namespaces(out, source);
        merged.insert(part, out);
    }
    repack(new_docx, &merged)
}

/// 脚注のパーツが無い新の側に、空のものを足す。
fn adopt_notes(
    old: &str,
    kind: NoteKind,
    new: &mut Parts<'_>,
    merged: &mut HashMap<String, String>,
) -> Option<Rc<str>> {
    let mut current = |part: &str| match merged.get(part) {
        Some(xml) => Some(xml.clone()),
        None => read_part(&mut new.archive, part).ok(),
    };
    let types = package::declare_part(&current(CONTENT_TYPES_PART)?, kind)?;
    let relationships = current(RELATIONSHIPS_PART).unwrap_or_else(|| {
        r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"/>"#
            .to_string()
    });
    let relationships = package::relate_part(&relationships, kind)?;
    let notes: Rc<str> = package::empty_notes(old, kind)?.into();
    merged.insert(CONTENT_TYPES_PART.to_string(), types);
    merged.insert(RELATIONSHIPS_PART.to_string(), relationships);
    new.read.insert(kind.part().to_string(), Rc::clone(&notes));
    Some(notes)
}

/// まだ使われていない脚注の番号。
fn next_note_id(xml: &str, kind: NoteKind) -> i64 {
    let used = tags(xml)
        .filter(|tag| tag.name == kind.element())
        .filter_map(|tag| attribute(xml, &tag, "w:id")?.parse::<i64>().ok())
        .max()
        .unwrap_or(0);
    used.max(0) + 1
}

/// 差分を、新旧それぞれの番号から引けるようにしたもの。
struct Changes<'c> {
    by_old: HashMap<BlockId, &'c BlockChange>,
    by_new: HashMap<BlockId, &'c BlockChange>,
}

impl<'c> Changes<'c> {
    fn new(changes: &'c [BlockChange]) -> Self {
        let mut by_old = HashMap::new();
        let mut by_new = HashMap::new();
        for change in changes {
            let (old, new) = ids_of(change);
            if let Some(id) = old {
                by_old.insert(id, change);
            }
            if let Some(id) = new {
                by_new.insert(id, change);
            }
        }
        Self { by_old, by_new }
    }
}

struct Merger<'a> {
    old: Body<'a>,
    new: Body<'a>,
    carried: &'a Carried,
    ids: RevisionIds,
    /// 新の側で足された脚注と、旧の側から消えた脚注。
    added_notes: HashSet<NoteKey>,
    gone_notes: HashSet<NoteKey>,
    /// 参照が元の所に残る脚注。新の側から旧の側を引く。
    kept_notes: HashMap<NoteKey, NoteKey>,
}

impl<'a> Merger<'a> {
    fn document(&mut self, blocks: &[BlockChange]) -> String {
        let (old, new) = (self.old.inner.clone(), self.new.inner.clone());
        let xml = self.new.xml;
        let mut out = String::with_capacity(xml.len() + xml.len() / 4);
        out.push_str(&xml[..new.start]);
        self.blocks(old, new.clone(), &Changes::new(blocks), &mut out);
        out.push_str(&xml[new.end..]);
        out
    }

    /// 本文の形に包んだ文章 1 つの中身を合成する。
    fn story(&mut self, blocks: &[BlockChange]) -> String {
        let (old, new) = (self.old.inner.clone(), self.new.inner.clone());
        let mut out = String::new();
        if self.blocks(old, new, &Changes::new(blocks), &mut out) {
            out.push_str("<w:p/>");
        }
        out
    }

    /// 両側に残った段落の中で、足された参照と消えた参照。
    fn note_changes(&self, new: &str, old: Option<&str>) -> paragraph::NoteChanges {
        let mut changes = paragraph::NoteChanges::default();
        if !self.added_notes.is_empty() {
            let keys = paragraph::note_references(new).into_iter();
            changes.added = keys
                .map(|(.., key)| key)
                .filter(|key| self.added_notes.contains(key))
                .collect();
        }
        let Some(old) = old else { return changes };
        if self.gone_notes.is_empty() && self.kept_notes.is_empty() {
            return changes;
        }
        let mut from = HashMap::new();
        for (at, props, tag, key) in paragraph::note_references(old) {
            if self.gone_notes.contains(&key) {
                if let Some(reference) = self.carried.note_reference(old, &tag) {
                    let run = format!("<w:r>{props}{reference}</w:r>");
                    changes.removed.push((at, run));
                }
            } else {
                from.insert(key, at);
            }
        }
        if !from.is_empty() {
            for (.., key) in paragraph::note_references(new) {
                if let Some(at) = self.kept_notes.get(&key).and_then(|old| from.get(old)) {
                    changes.kept.insert(key, *at);
                }
            }
        }
        changes
    }

    /// 本文、セル 1 つ、またはテキストボックス 1 つの中身を合成する。
    ///
    /// 並べる順は**新の文書の並び**を軸にする。消えたものは、旧の文書で直前に
    /// あった「新にも残っているもの」の後ろへ差し込む。最後に書いたものが
    /// 消えた表なら `true` (セルは段落で終わらなければならない)。
    fn blocks(
        &mut self,
        old_range: Range<usize>,
        new_range: Range<usize>,
        changes: &Changes<'_>,
        out: &mut String,
    ) -> bool {
        // 旧の並びを辿り、消えたものを「直前の残っているもの」に紐づける。
        let new_blocks = self.new.outer_blocks(new_range.clone());
        let placed: HashSet<BlockId> = new_blocks.iter().map(|(id, _)| *id).collect();
        let mut removed: HashMap<Option<BlockId>, Vec<(BlockId, Range<usize>)>> = HashMap::new();
        let mut anchor: Option<BlockId> = None;
        let old_blocks = self.old.outer_blocks(old_range);
        let sources: HashSet<BlockId> = old_blocks.iter().map(|(id, _)| *id).collect();
        for (id, range) in old_blocks {
            let Some(change) = changes.by_old.get(&id) else {
                continue;
            };
            match ids_of(change).1 {
                Some(new) if placed.contains(&new) => anchor = Some(new),
                // 相手がテキストボックスの内と外に分かれたものも、ここからは消えた。
                _ => removed.entry(anchor).or_default().push((id, range)),
            }
        }

        let xml = self.new.xml;
        let mut at = new_range.start;
        let mut ends_with_removed_table = false;
        if new_blocks.is_empty() {
            out.push_str(&xml[at..new_range.end]);
            at = new_range.end;
        }
        if let Some(first) = new_blocks.first() {
            out.push_str(&xml[at..first.1.start]);
            at = first.1.start;
        }
        if let Some(leading) = removed.remove(&None) {
            ends_with_removed_table = self.push_removed(&leading, out);
        }
        for (id, range) in new_blocks {
            out.push_str(&xml[at..range.start]);
            at = range.end;
            let change = changes.by_new.get(&id).copied();
            let source = change.and_then(|change| ids_of(change).0);
            if source.is_some_and(|source| !sources.contains(&source)) {
                self.added(id, range, out);
            } else {
                self.block(range, change, changes, out);
            }
            ends_with_removed_table = match removed.remove(&Some(id)) {
                Some(following) => self.push_removed(&following, out),
                None => false,
            };
        }
        out.push_str(&xml[at..new_range.end]);
        ends_with_removed_table
    }

    /// 消えたものを書く。最後が表なら `true`。
    fn push_removed(&mut self, removed: &[(BlockId, Range<usize>)], out: &mut String) -> bool {
        for (id, range) in removed {
            let xml = &self.old.xml[range.clone()];
            out.push_str(&match id {
                BlockId::Paragraph(_) => mark_block(xml, Mode::Delete, &mut self.ids, self.carried),
                BlockId::Table(_) => mark_table(xml, Mode::Delete, &mut self.ids, self.carried),
            });
        }
        matches!(removed.last(), Some((BlockId::Table(_), _)))
    }

    /// 新の側で入ったものを書く。
    fn added(&mut self, id: BlockId, range: Range<usize>, out: &mut String) {
        let xml = &self.new.xml[range];
        out.push_str(&match id {
            BlockId::Paragraph(_) => mark_block(xml, Mode::Insert, &mut self.ids, self.carried),
            BlockId::Table(_) => mark_table(xml, Mode::Insert, &mut self.ids, self.carried),
        });
    }

    /// 段落の中のテキストボックスを、1 つずつ本文と同じように合成する。
    ///
    /// 返すのは段落の XML と、段落から消えたテキストボックスの run。
    fn text_boxes(
        &mut self,
        new_range: Range<usize>,
        old_range: Range<usize>,
        changes: &Changes<'_>,
    ) -> (Cow<'a, str>, String) {
        let xml = self.new.xml;
        let new_boxes = self.new.text_boxes(&new_range);
        let old_boxes = self.old.text_boxes(&old_range);
        if new_boxes.is_empty() && old_boxes.is_empty() {
            return (Cow::Borrowed(&xml[new_range]), String::new());
        }
        let pairs = self.pair_text_boxes(&new_boxes, &old_boxes, changes);
        let gone: Vec<usize> = (0..old_boxes.len())
            .filter(|at| !pairs.contains(&Some(*at)))
            .map(|at| old_boxes[at].start - old_range.start)
            .collect();
        let removed = revision::removed_text_boxes(
            &self.old.xml[old_range],
            &gone,
            &mut self.ids,
            self.carried,
        );

        // 入ったテキストボックスだけの run は、run ごと挿入にする。
        let new_runs: Vec<Range<usize>> = children(&xml[new_range.clone()])
            .filter(|(tag, run)| tag.name == "w:r" && run.contains("<w:txbxContent"))
            .filter(|(_, run)| children(run).all(|(_, xml)| paragraph::child_text(xml).is_empty()))
            .map(|(tag, run)| {
                let start = new_range.start + tag.start;
                start..start + run.len()
            })
            .filter(|run| {
                let inside = |content: &Range<usize>| run.contains(&content.start);
                let mut boxes = new_boxes.iter().zip(&pairs);
                boxes.all(|(content, pair)| !inside(content) || pair.is_none())
            })
            .collect();

        let mut out = String::with_capacity(new_range.len() + 256);
        let mut at = new_range.start;
        for (content, old) in new_boxes.into_iter().zip(pairs) {
            if content.start < at {
                continue;
            }
            if let Some(run) = new_runs.iter().find(|run| run.contains(&content.start)) {
                out.push_str(&xml[at..run.start]);
                out.push_str(&self.ids.wrap(Mode::Insert, &xml[run.clone()]));
                at = run.end;
                continue;
            }
            out.push_str(&xml[at..content.start]);
            at = content.end;
            let old = old.map_or(0..0, |old| old_boxes[old].clone());
            if self.blocks(old, content, changes, &mut out) {
                // テキストボックスもセルと同じく段落で終わる。
                out.push_str("<w:p/>");
            }
        }
        out.push_str(&xml[at..new_range.end]);
        (Cow::Owned(out), removed)
    }

    /// 新のテキストボックスごとに、中身がいちばん多く対応する旧のものを選ぶ。
    /// 手掛かりの無いものは、残ったものと並び順で組ませる。
    fn pair_text_boxes(
        &self,
        new: &[Range<usize>],
        old: &[Range<usize>],
        changes: &Changes<'_>,
    ) -> Vec<Option<usize>> {
        let mut free = vec![true; old.len()];
        let mut pairs: Vec<Option<usize>> = Vec::with_capacity(new.len());
        for content in new {
            let mut shared = vec![0usize; old.len()];
            for (id, _) in self.new.outer_blocks(content.clone()) {
                let source = changes.by_new.get(&id).and_then(|change| ids_of(change).0);
                let source = source.and_then(|id| self.old.range(id));
                let Some(source) = source else { continue };
                if let Some(at) = old.iter().position(|old| old.contains(&source.start)) {
                    shared[at] += 1;
                }
            }
            let best = (0..old.len())
                .filter(|&at| free[at] && shared[at] > 0)
                .max_by_key(|&at| (shared[at], std::cmp::Reverse(at)));
            if let Some(best) = best {
                free[best] = false;
            }
            pairs.push(best);
        }
        for pair in pairs.iter_mut().filter(|pair| pair.is_none()) {
            *pair = free.iter().position(|free| *free);
            if let Some(at) = *pair {
                free[at] = false;
            }
        }
        pairs
    }

    fn block(
        &mut self,
        range: Range<usize>,
        change: Option<&BlockChange>,
        changes: &Changes<'_>,
        out: &mut String,
    ) {
        let xml = &self.new.xml[range.clone()];
        match change {
            Some(BlockChange::Paragraph(change)) if change.kind == ChangeKind::Added => {
                self.added(BlockId::Paragraph(0), range, out)
            }
            Some(BlockChange::Paragraph(change)) => {
                let old = change
                    .old_index
                    .and_then(|index| self.old.range(BlockId::Paragraph(index)));
                let (mut xml, removed) =
                    self.text_boxes(range, old.clone().unwrap_or_default(), changes);
                // 移動と無変更はそのまま。移動そのものは一覧と左右の枠で見える。
                let old = old.map(|range| &self.old.xml[range]);
                let notes = self.note_changes(&xml, old);
                let segments = match change.kind {
                    ChangeKind::Changed => change.body_segments(),
                    _ => paragraph::unchanged(&xml),
                };
                xml = Cow::Owned(paragraph::rebuild_changed(
                    &xml,
                    old,
                    &segments,
                    &notes,
                    &mut self.ids,
                ));
                if removed.is_empty() {
                    return out.push_str(&xml);
                }
                let (open, close) = open_and_close(&xml);
                match xml.strip_suffix(&close) {
                    Some(head) => out.push_str(head),
                    None => out.push_str(&open),
                }
                out.push_str(&removed);
                out.push_str(&close);
            }
            Some(BlockChange::Table(change)) => self.table(range, change, out),
            // 差分に出てこないものはそのまま。
            None => out.push_str(xml),
        }
    }

    /// 表の中を行単位で合成する。
    fn table(&mut self, new_range: Range<usize>, change: &TableChange, out: &mut String) {
        let new_table = &self.new.xml[new_range.clone()];
        match change.kind {
            ChangeKind::Added => {
                let marked = mark_table(new_table, Mode::Insert, &mut self.ids, self.carried);
                return out.push_str(&marked);
            }
            ChangeKind::Unchanged | ChangeKind::Moved => return out.push_str(new_table),
            _ => {}
        }
        let old_range = change
            .old_index
            .and_then(|index| self.old.range(BlockId::Table(index)))
            .unwrap_or_default();
        let old_rows = rows_of(self.old.xml, old_range);
        let row = |index: Option<usize>| index.and_then(|index| index.checked_sub(1));

        let mut by_new: HashMap<usize, &RowChange> = HashMap::new();
        // 消えた行を、旧の表で直前にあった「残っている行」の後ろへ置く。
        let mut survivors: Vec<(usize, usize)> = Vec::new();
        let mut gone: Vec<usize> = Vec::new();
        for change in &change.rows {
            match (row(change.old_index), row(change.new_index)) {
                (old, Some(new)) => {
                    by_new.insert(new, change);
                    survivors.extend(old.map(|old| (old, new)));
                }
                (Some(old), None) => gone.push(old),
                (None, None) => {}
            }
        }
        survivors.sort_unstable();
        gone.sort_unstable();
        let mut removed: HashMap<Option<usize>, Vec<usize>> = HashMap::new();
        for old in gone {
            let before = survivors.partition_point(|(survivor, _)| *survivor < old);
            let anchor = before.checked_sub(1).map(|at| survivors[at].1);
            removed.entry(anchor).or_default().push(old);
        }

        let mut at = new_range.start;
        for (index, range) in rows_of(self.new.xml, new_range.clone())
            .into_iter()
            .enumerate()
        {
            out.push_str(&self.new.xml[at..range.start]);
            at = range.end;
            if index == 0 {
                self.push_removed_rows(removed.remove(&None), &old_rows, out);
            }
            let xml = &self.new.xml[range.clone()];
            match by_new.get(&index).copied() {
                Some(change) if change.kind == ChangeKind::Added => {
                    out.push_str(&mark_row(xml, Mode::Insert, &mut self.ids, self.carried))
                }
                // Word の変更履歴にはセル 1 つの増減が無いので、行ごと入れ替える。
                Some(change) if change.cells_differ() => {
                    let old = row(change.old_index).and_then(|old| old_rows.get(old));
                    if let Some(old) = old {
                        let xml = &self.old.xml[old.clone()];
                        out.push_str(&mark_row(xml, Mode::Delete, &mut self.ids, self.carried));
                    }
                    out.push_str(&mark_row(xml, Mode::Insert, &mut self.ids, self.carried))
                }
                Some(change) if change.kind == ChangeKind::Changed => {
                    let old = row(change.old_index).and_then(|old| old_rows.get(old).cloned());
                    self.row(range, old.unwrap_or_default(), change, out);
                }
                _ => out.push_str(xml),
            }
            self.push_removed_rows(removed.remove(&Some(index)), &old_rows, out);
        }
        out.push_str(&self.new.xml[at..new_range.end]);
    }

    fn push_removed_rows(
        &mut self,
        removed: Option<Vec<usize>>,
        old_rows: &[Range<usize>],
        out: &mut String,
    ) {
        for range in removed
            .iter()
            .flatten()
            .filter_map(|old| old_rows.get(*old))
        {
            let xml = &self.old.xml[range.clone()];
            out.push_str(&mark_row(xml, Mode::Delete, &mut self.ids, self.carried));
        }
    }

    /// 行の中のセルを合成する。セルは位置で対応する。
    fn row(
        &mut self,
        new_range: Range<usize>,
        old_range: Range<usize>,
        change: &RowChange,
        out: &mut String,
    ) {
        let xml = self.new.xml;
        let old_cells = cells_of(self.old.xml, old_range);
        let mut at = new_range.start;
        for (index, cell) in cells_of(xml, new_range.clone()).into_iter().enumerate() {
            let changes = change
                .cells
                .get(index)
                .filter(|change| change.kind != ChangeKind::Unchanged);
            let Some(changes) = changes else {
                continue;
            };
            let old_cell = old_cells
                .get(index)
                .map(|cell| content_of(self.old.xml, cell))
                .unwrap_or_default();
            let content = content_of(xml, &cell);
            out.push_str(&xml[at..content.start]);
            at = content.end;
            if self.blocks(old_cell, content, &Changes::new(&changes.blocks), out) {
                // セルは段落で終わらなければならない。
                out.push_str("<w:p/>");
            }
        }
        out.push_str(&xml[at..new_range.end]);
    }
}

fn ids_of(change: &BlockChange) -> (Option<BlockId>, Option<BlockId>) {
    match change {
        BlockChange::Paragraph(change) => (
            change.old_index.map(BlockId::Paragraph),
            change.new_index.map(BlockId::Paragraph),
        ),
        BlockChange::Table(change) => (
            change.old_index.map(BlockId::Table),
            change.new_index.map(BlockId::Table),
        ),
    }
}

/// `part` の関係。種類、指す先、外部かどうか。
fn relationships<R: Read + Seek>(
    parts: &mut ZipArchive<R>,
    part: &str,
) -> HashMap<String, (String, String, bool)> {
    let (folder, name) = part.rsplit_once('/').unwrap_or(("", part));
    let xml = read_part(parts, &format!("{folder}/_rels/{name}.rels")).unwrap_or_default();
    tags(&xml)
        .filter(|tag| tag.name.rsplit(':').next() == Some("Relationship"))
        .filter_map(|tag| {
            let value = |name| attribute(&xml, &tag, name).unwrap_or_default().to_string();
            let id = value("Id");
            let external = value("TargetMode") == "External";
            (!id.is_empty()).then(|| (id, (value("Type"), value("Target"), external)))
        })
        .collect()
}

/// 旧の側から持ってきても、新の側で同じものを指す参照。
fn carried<O: Read + Seek, N: Read + Seek>(
    old: &mut ZipArchive<O>,
    old_part: &str,
    new: &mut ZipArchive<N>,
    new_part: &str,
) -> Carried {
    let (old_relationships, new_relationships) =
        (relationships(old, old_part), relationships(new, new_part));
    let mut same_part = |target: &str| {
        let path = part_path(target);
        match (read_bytes(old, &path), read_bytes(new, &path)) {
            (Some(old), Some(new)) => old == new,
            _ => false,
        }
    };
    let ids = old_relationships
        .into_iter()
        .filter(|(id, old)| new_relationships.get(id) == Some(old) && (old.2 || same_part(&old.1)))
        .map(|(id, _)| id)
        .collect();
    let same_notes = NoteKind::ALL
        .iter()
        .all(|kind| read_bytes(old, kind.part()) == read_bytes(new, kind.part()));
    Carried {
        relationships: ids,
        same_notes,
        ..Carried::default()
    }
}

fn read_bytes<R: Read + Seek>(archive: &mut ZipArchive<R>, name: &str) -> Option<Vec<u8>> {
    let mut bytes = Vec::new();
    archive.by_name(name).ok()?.read_to_end(&mut bytes).ok()?;
    Some(bytes)
}

fn read_part<R: Read + Seek>(archive: &mut ZipArchive<R>, name: &str) -> Result<String> {
    let mut file = archive
        .by_name(name)
        .with_context(|| format!("{name} が見つかりません"))?;
    let mut out = String::new();
    file.read_to_string(&mut out)?;
    Ok(out)
}

/// 新の docx をそのまま写しつつ、`changed` のパーツだけ差し替え、無いものは足す。
fn repack(new_docx: &[u8], changed: &HashMap<String, String>) -> Result<Vec<u8>> {
    let mut archive = ZipArchive::new(Cursor::new(new_docx))?;
    let mut writer = ZipWriter::new(Cursor::new(Vec::with_capacity(new_docx.len())));
    let options = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
    let mut added: BTreeMap<&String, &String> = changed.iter().collect();

    for index in 0..archive.len() {
        let entry = archive.by_index_raw(index)?;
        if entry.is_dir() {
            continue;
        }
        let name = entry.name()?.to_string();
        if let Some(xml) = added.remove(&name) {
            writer.start_file(name, options)?;
            writer.write_all(xml.as_bytes())?;
        } else {
            // 変えないパーツは圧縮されたまま写す。
            writer.raw_copy_file(entry)?;
        }
    }
    for (name, xml) in added {
        writer.start_file(name.as_str(), options)?;
        writer.write_all(xml.as_bytes())?;
    }
    Ok(writer.finish()?.into_inner())
}

#[cfg(test)]
#[allow(non_snake_case)]
mod tests {
    use super::*;
    use docx_diff::{diff_documents, load_document_bytes, DiffOptions, Limits};
    use markup::{element_end, tags_from, Tag, TagKind};

    const HEAD: &str = concat!(
        r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" "#,
        r#"xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><w:body>"#
    );
    const TAIL: &str = "<w:sectPr/></w:body></w:document>";

    fn docx(body: &str) -> Vec<u8> {
        let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
        let options = SimpleFileOptions::default();
        writer.start_file(DOCUMENT_PART, options).unwrap();
        writer
            .write_all(format!("{HEAD}{body}{TAIL}").as_bytes())
            .unwrap();
        writer.finish().unwrap().into_inner()
    }

    fn merged(old: &str, new: &str) -> String {
        let (old, new) = (docx(old), docx(new));
        let load = |bytes: &[u8]| load_document_bytes(bytes, &Limits::default()).unwrap();
        let options = DiffOptions::default();
        let mut diff = diff_documents("old", "new", &load(&old), &load(&new), &options);
        docx_diff::split_moves(&mut diff.blocks);
        let merged = merge(&old, &new, &diff).unwrap();
        load(&merged);
        let xml = read_part(
            &mut ZipArchive::new(Cursor::new(&merged[..])).unwrap(),
            DOCUMENT_PART,
        )
        .unwrap();
        let body = xml
            .strip_prefix(HEAD)
            .and_then(|xml| xml.strip_suffix(TAIL));
        body.expect("本文の外側は変わらない").to_string()
    }

    /// 変更をすべて承諾 (`w:ins` を残す) または却下 (`w:del` を残す) した本文。
    fn decide(xml: &str, keep: &str) -> String {
        let gone = if keep == "w:ins" { "w:del" } else { "w:ins" };
        let marked = |tag: &Tag<'_>, element: &str| {
            let props = match tag.name {
                "w:p" => "w:pPr",
                "w:tr" => "w:trPr",
                _ => return false,
            };
            children(element)
                .filter(|(tag, _)| tag.name == props)
                .flat_map(|(_, xml)| tags(xml))
                .any(|tag| tag.name == gone)
        };
        let mut out = String::new();
        let mut at = 0;
        while let Some(tag) = tags_from(xml, at).next() {
            out.push_str(&xml[at..tag.start]);
            at = tag.end;
            let end = element_end(xml, &tag);
            let element = &xml[tag.start..end];
            let without_rows = tag.name == "w:tbl"
                && tag.kind == TagKind::Open
                && rows_of(xml, tag.start..end).iter().all(|row| {
                    let tag = tags_from(xml, row.start).next().unwrap();
                    marked(&tag, &xml[row.clone()])
                });
            if tag.kind != TagKind::Close
                && (tag.name == gone || without_rows || marked(&tag, element))
            {
                at = end;
            } else if tag.name != keep {
                out.push_str(&xml[tag.start..tag.end]);
            }
        }
        out.push_str(&xml[at..]);
        out.replace("w:delText", "w:t")
    }

    /// 段落の文字と、表の中での位置。
    fn texts(body: &str) -> Vec<String> {
        load_document_bytes(&docx(body), &Limits::default())
            .unwrap()
            .blocks
            .iter()
            .map(outline)
            .collect()
    }

    fn outline(block: &docx_diff::BlockIr) -> String {
        match block {
            docx_diff::BlockIr::Paragraph(paragraph) => paragraph.text.clone(),
            docx_diff::BlockIr::Table(table) => {
                let mut out = String::new();
                for row in &table.rows {
                    let cell = |cell: &docx_diff::CellIr| {
                        let blocks: Vec<_> = cell.blocks.iter().map(outline).collect();
                        blocks.join("/")
                    };
                    let cells: Vec<_> = row.cells.iter().map(cell).collect();
                    out.push_str(&format!("[{}]", cells.join("|")));
                }
                out
            }
        }
    }

    #[track_caller]
    fn assert_both_sides(old: &str, new: &str) -> String {
        let merged = merged(old, new);
        assert_eq!(
            texts(&decide(&merged, "w:ins")),
            texts(new),
            "承諾: {merged}"
        );
        assert_eq!(
            texts(&decide(&merged, "w:del")),
            texts(old),
            "却下: {merged}"
        );
        merged
    }

    fn p(text: &str) -> String {
        match text {
            "" => "<w:p/>".to_string(),
            _ => format!("<w:p><w:r><w:t>{text}</w:t></w:r></w:p>"),
        }
    }

    fn table(rows: &[&[&str]]) -> String {
        let rows: String = rows
            .iter()
            .map(|cells| {
                let cells: String = cells
                    .iter()
                    .map(|cell| format!("<w:tc>{cell}</w:tc>"))
                    .collect();
                format!("<w:tr>{cells}</w:tr>")
            })
            .collect();
        format!("<w:tbl><w:tblPr/>{rows}</w:tbl>")
    }

    /// 語を使う名前空間の接頭辞は `w` とは限らない。
    #[test]
    fn 接頭辞がwでない文書も合成する() {
        let (old, new) = (p("甲") + &p("乙"), p("甲") + &p("丙"));
        let expected = merged(&old, &new);
        let aliased = |body: &str| {
            let xml = format!("{HEAD}{body}{TAIL}")
                .replace("<w:", "<ns0:")
                .replace("</w:", "</ns0:")
                .replace("xmlns:w=", "xmlns:ns0=");
            let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
            writer
                .start_file(DOCUMENT_PART, SimpleFileOptions::default())
                .unwrap();
            writer.write_all(xml.as_bytes()).unwrap();
            writer.finish().unwrap().into_inner()
        };
        let load = |bytes: &[u8]| load_document_bytes(bytes, &Limits::default()).unwrap();
        for (old, new) in [
            (aliased(&old), aliased(&new)),
            (docx(&old), aliased(&new)),
            (aliased(&old), docx(&new)),
        ] {
            let diff = diff_documents(
                "old",
                "new",
                &load(&old),
                &load(&new),
                &DiffOptions::default(),
            );
            let bytes = merge(&old, &new, &diff).unwrap();
            let mut archive = ZipArchive::new(Cursor::new(&bytes[..])).unwrap();
            let xml = read_part(&mut archive, DOCUMENT_PART).unwrap();
            assert!(xml.contains("xmlns:w="), "{xml}");
            assert!(xml.contains(&expected), "{xml}");
        }
    }

    #[test]
    fn 段落の本文を消しても読める文書になる() {
        assert_both_sides(
            &[p("第1条"), p("秘密を保持する"), p("第2条")].concat(),
            &[p("第1条"), p(""), p("第2条")].concat(),
        );
    }

    #[test]
    fn 消えた行は_元の位置にその行の中身で出る() {
        let row = |name: &str| [p(name), p(&format!("{name}の説明"))];
        let [a, b, c] = ["あああ", "いいい", "ううう"].map(row);
        let cells = |row: &[String; 2]| [row[0].clone(), row[1].clone()];
        let (a, b, c) = (cells(&a), cells(&b), cells(&c));
        let merged = assert_both_sides(
            &table(&[&[&a[0], &a[1]], &[&b[0], &b[1]], &[&c[0], &c[1]]]),
            &table(&[&[&a[0], &a[1]], &[&c[0], &c[1]]]),
        );
        let at = |text: &str| merged.find(text).unwrap();
        assert!(at("あああ") < at("いいい") && at("いいい") < at("ううう"));
        assert!(merged.contains("<w:delText>いいい</w:delText>"), "{merged}");
    }

    #[test]
    fn セルの中の段落と入れ子の表も合成する() {
        let inner = |rows: &[&str]| {
            let rows: Vec<Vec<String>> = rows.iter().map(|text| vec![p(text)]).collect();
            let rows: Vec<Vec<&str>> = rows
                .iter()
                .map(|row| row.iter().map(String::as_str).collect())
                .collect();
            let rows: Vec<&[&str]> = rows.iter().map(Vec::as_slice).collect();
            table(&rows)
        };
        let old = [
            p("消える段落"),
            p("残る段落"),
            inner(&["内側一", "内側二"]),
            p("末尾"),
        ];
        let new = [
            p("残る段落です"),
            inner(&["内側一"]),
            p("足した段落"),
            p("末尾"),
        ];
        assert_both_sides(
            &[p("前"), table(&[&[&old.concat(), &p("右")]]), p("後")].concat(),
            &[p("前"), table(&[&[&new.concat(), &p("右")]]), p("後")].concat(),
        );
    }

    #[test]
    fn 動いた段落と行と表は_元の位置で消えて移った先に入る() {
        let (a, b, c) = (p("第一条の文"), p("第二条の文"), p("第三条の文"));
        let merged = assert_both_sides(&(a.clone() + &b + &c), &(b.clone() + &c + &a));
        assert_eq!(merged.matches("第一条の文").count(), 2, "{merged}");

        let rows: [&[&str]; 3] = [&[&p("甲の行")], &[&p("乙の行")], &[&p("丙の行")]];
        assert_both_sides(&table(&rows), &table(&[rows[2], rows[0], rows[1]]));

        let moved = table(&rows);
        assert_both_sides(&(moved.clone() + &a + &b), &(a.clone() + &b + &moved));
    }

    #[test]
    fn セルの数が変わった行は_行ごと入れ替える() {
        let (a, b, c) = (p("品目"), p("数量"), p("単価"));
        let (two, three): ([&str; 2], [&str; 3]) = ([&a, &b], [&a, &b, &c]);
        let same: [&str; 2] = [&p("合計の欄"), &p("十の値")];
        let (old, new) = (table(&[&two, &same]), table(&[&three, &same]));
        assert_both_sides(&old, &new);
        assert_both_sides(&new, &old);
    }

    #[test]
    fn テキストボックスを抱えた段落の後ろもずれない() {
        let boxed = |text: &str| {
            format!(
                "<w:p><w:r><w:t>{text}</w:t></w:r><w:r><w:pict><w:txbxContent>{}</w:txbxContent></w:pict></w:r></w:p>",
                p("箱の中")
            )
        };
        let merged = assert_both_sides(
            &[boxed("表題の旧"), p("一つ目の条文"), p("二つ目の条文")].concat(),
            &[
                boxed("表題の新"),
                p("一つ目の条文"),
                p("二つ目の改めた条文"),
            ]
            .concat(),
        );
        assert_eq!(merged.matches("<w:pict>").count(), 1, "{merged}");
    }

    /// 無作為に編集した文書どうしでも、承諾と却下がそれぞれ新旧に戻る。
    #[test]
    fn 無作為な編集を承諾しても却下しても元の文書に戻る() {
        let mut seed = 0x9e37_79b9_7f4a_7c15u64;
        let mut random = move |below: u64| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed % below
        };
        for _ in 0..200 {
            let (mut old, mut new) = (String::new(), String::new());
            for index in 0..12 {
                let text = format!(
                    "第{index}条 {}の定め",
                    ["甲", "乙", "丙"][random(3) as usize]
                );
                let cell = |edit: u64| match edit {
                    0 => p(&format!("{text}と追記")),
                    1 => p(""),
                    _ => p(&text),
                };
                let table_block = random(4) == 0;
                let (edit, other) = (random(5), random(4));
                let before = if table_block {
                    table(&[&[&cell(9), &p("右")], &[&p("二行目"), &p("数量")]])
                } else {
                    cell(9)
                };
                let after = if table_block {
                    table(&[&[&cell(edit), &p("右")], &[&p("二行目"), &p("数量")]])
                } else {
                    cell(edit)
                };
                if other != 0 {
                    old.push_str(&before);
                }
                if other != 1 {
                    new.push_str(&after);
                }
            }
            old.push_str(&p("末尾"));
            new.push_str(&p("末尾"));
            let merged = merged(&old, &new);
            assert_eq!(
                texts(&decide(&merged, "w:ins")),
                texts(&new),
                "承諾: {merged}"
            );
            assert_eq!(
                texts(&decide(&merged, "w:del")),
                texts(&old),
                "却下: {merged}"
            );
        }
    }

    /// `texts` を 1 段落ずつ持つテキストボックスと、それを抱える段落。
    fn boxed(host: &str, boxes: &[&[&str]]) -> String {
        let boxes: String = boxes
            .iter()
            .map(|texts| {
                let content: String = texts
                    .iter()
                    .map(|text| format!("<w:p><w:r><w:t>{text}</w:t></w:r></w:p>"))
                    .collect();
                format!("<w:r><w:pict><w:txbxContent>{content}</w:txbxContent></w:pict></w:r>")
            })
            .collect();
        format!("<w:p><w:r><w:t>{host}</w:t></w:r>{boxes}</w:p>")
    }

    fn decides_both_ways(old: &str, new: &str) -> String {
        let out = merged(old, new);
        assert_eq!(texts(&decide(&out, "w:ins")), texts(new), "承諾: {out}");
        assert_eq!(texts(&decide(&out, "w:del")), texts(old), "却下: {out}");
        out
    }

    #[test]
    fn テキストボックスの中の変更にも印を付ける() {
        let old = boxed("本文の段落", &[&["契約の期間は一年とする", "消える段落"]]);
        let new = boxed("本文の段落", &[&["契約の期間は二年とする"]]);
        let out = decides_both_ways(&old, &new);
        assert!(out.contains(">二</w:t></w:r></w:ins>"), "{out}");
        assert!(out.contains("消える段落</w:delText>"), "{out}");
        // 抱える段落の文字が変わっていても同じ。
        let new = boxed(
            "本文の別の段落",
            &[&["契約の期間は二年とする", "足した段落"]],
        );
        decides_both_ways(&old, &new);
    }

    #[test]
    fn テキストボックスは中身の対応で組ませる() {
        let old = boxed("本文", &[&["甲の連絡先はこちら"], &["乙の連絡先はこちら"]]);
        let new = boxed("本文", &[&["乙の連絡先はそちら"], &["甲の連絡先はこちら"]]);
        let out = merged(&old, &new);
        assert_eq!(texts(&decide(&out, "w:ins")), texts(&new), "{out}");
        // 新しいテキストボックスの中身はすべて入った文字。
        let out = merged("<w:p><w:r><w:t>本文</w:t></w:r></w:p>", &new);
        assert_eq!(texts(&decide(&out, "w:del")), ["本文"], "{out}");
    }

    #[test]
    fn テキストボックスの内と外に分かれた文字は消えて入ったもの() {
        let text = "<w:p><w:r><w:t>箱へ移した長い段落</w:t></w:r></w:p>";
        let old = format!("{text}{}", boxed("本文", &[&["元の中身"]]));
        let new = boxed("本文", &[&["箱へ移した長い段落"]]);
        decides_both_ways(&old, &new);
    }

    #[test]
    fn 残った段落のテキストボックスの増減は箱ごと印を付ける() {
        let with = boxed("本文の段落", &[&["箱の中身"]]);
        for host in ["本文の段落", "本文の別の段落"] {
            let without = boxed(host, &[]);
            let out = decides_both_ways(&with, &without);
            assert!(out.contains("<w:del w:id=\"1\""), "{out}");
            assert!(decide(&out, "w:del").contains("<w:pict>"), "{out}");
            assert!(!decide(&out, "w:ins").contains("<w:pict>"), "{out}");
            let out = decides_both_ways(&without, &with);
            assert!(!decide(&out, "w:del").contains("<w:pict>"), "{out}");
        }
        decides_both_ways(&boxed("", &[&["箱の中身"]]), "<w:p/>");
    }

    #[test]
    fn 消えたテキストボックスは無い脚注を指さない() {
        let note = r#"<w:r><w:footnoteReference w:id="4"/></w:r></w:p>"#;
        let old = boxed("本文", &[&["箱"]]).replacen("</w:p>", note, 1);
        let out = merged(&old, &boxed("本文", &[]));
        assert!(out.contains("<w:t>箱</w:t>"), "{out}");
        // このテストの docx には脚注のパーツが無く、新旧で同じとみなされる。
        assert!(out.contains("footnoteReference"), "{out}");
        let carried = Carried::default();
        let out = mark_block(&old, Mode::Delete, &mut RevisionIds::default(), &carried);
        assert!(out.contains("<w:t>箱</w:t>"), "{out}");
        assert!(!out.contains("footnoteReference"), "{out}");
    }

    const NS: &str = r#"xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships""#;

    /// 脚注 (番号と中身) とヘッダーを持つ文書。
    fn with_notes(body: &str, notes: &[(u32, &str)], header: Option<&str>) -> Vec<u8> {
        let notes: String = notes
            .iter()
            .map(|(id, content)| format!(r#"<w:footnote w:id="{id}">{content}</w:footnote>"#))
            .collect();
        let section = header.map_or(
            "",
            |_| r#"<w:headerReference w:type="default" r:id="rId9"/>"#,
        );
        let mut parts = vec![
            (
                DOCUMENT_PART,
                format!("<w:document {NS}><w:body>{body}<w:sectPr>{section}</w:sectPr></w:body></w:document>"),
            ),
            (
                "word/footnotes.xml",
                format!(r#"<w:footnotes {NS}><w:footnote w:type="separator" w:id="0">{}</w:footnote>{notes}</w:footnotes>"#, p("")),
            ),
        ];
        if let Some(header) = header {
            parts.push(("word/header1.xml", format!("<w:hdr {NS}>{header}</w:hdr>")));
            parts.push((
                "word/_rels/document.xml.rels",
                r#"<Relationships><Relationship Id="rId9" Type="header" Target="header1.xml"/></Relationships>"#.to_string(),
            ));
        }
        let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
        for (name, xml) in parts {
            writer
                .start_file(name, SimpleFileOptions::default())
                .unwrap();
            writer.write_all(xml.as_bytes()).unwrap();
        }
        writer.finish().unwrap().into_inner()
    }

    fn part(docx: &[u8], name: &str) -> String {
        read_part(&mut ZipArchive::new(Cursor::new(docx)).unwrap(), name).unwrap_or_default()
    }

    /// 本文を、参照の所に脚注の中身を置いて読んだもの。`keep` は [`decide`] と同じ。
    fn read_through(docx: &[u8], keep: &str) -> String {
        let body = decide(&part(docx, DOCUMENT_PART), keep);
        let notes = decide(&part(docx, "word/footnotes.xml"), keep);
        let mut out = String::new();
        let mut at = 0;
        for tag in tags(&body).filter(|tag| tag.name == "w:footnoteReference") {
            let id = attribute(&body, &tag, "w:id").unwrap();
            let open = format!(r#"<w:footnote w:id="{id}">"#);
            let note = notes.split_once(&open).expect("参照の先がある").1;
            let note = note.split_once("</w:footnote>").unwrap().0;
            out.push_str(&body[at..tag.start]);
            out.push_str(&format!("<w:t>[{}]</w:t>", texts(note).concat()));
            at = tag.end;
        }
        out.push_str(&body[at..]);
        let start = out.find("<w:body>").unwrap() + "<w:body>".len();
        texts(&out[start..out.rfind("<w:sectPr").unwrap()]).concat()
    }

    fn compared(old: &[u8], new: &[u8]) -> Vec<u8> {
        let load = |bytes: &[u8]| load_document_bytes(bytes, &Limits::default()).unwrap();
        let options = DiffOptions::default();
        let mut diff = diff_documents("old", "new", &load(old), &load(new), &options);
        docx_diff::split_moves(&mut diff.blocks);
        let stories = diff_stories(old, new, &diff, &options).unwrap();
        let out = merge_with_stories(old, new, &diff, &stories, "A", "").unwrap();
        assert_eq!(
            read_through(&out, "w:ins"),
            read_through(new, "w:ins"),
            "{}\n{}",
            part(&out, DOCUMENT_PART),
            part(&out, "word/footnotes.xml")
        );
        assert_eq!(
            read_through(&out, "w:del"),
            read_through(old, "w:ins"),
            "{}\n{}",
            part(&out, DOCUMENT_PART),
            part(&out, "word/footnotes.xml")
        );
        out
    }

    /// 文字と脚注の参照 (`#番号`) の段落。
    fn cited(text: &str) -> String {
        let runs: String = text
            .split_inclusive('#')
            .flat_map(|piece| {
                // 番号は 1 桁で、`#` の次の片に入っている。
                let (id, text) = match piece.chars().next().filter(char::is_ascii_digit) {
                    Some(id) => (Some(id), &piece[1..]),
                    None => (None, piece),
                };
                let id = id.map(|id| format!(r#"<w:r><w:footnoteReference w:id="{id}"/></w:r>"#));
                let text = text.trim_end_matches('#');
                [
                    id.unwrap_or_default(),
                    format!("<w:r><w:t>{text}</w:t></w:r>"),
                ]
            })
            .collect();
        format!("<w:p>{runs}</w:p>")
    }

    #[test]
    fn 脚注の中の変更にも印を付ける() {
        let old = with_notes(&cited("本文#1の続き"), &[(1, &p("期間は一年とする"))], None);
        let new = with_notes(&cited("本文#3の続き"), &[(3, &p("期間は二年とする"))], None);
        let out = compared(&old, &new);
        let notes = part(&out, "word/footnotes.xml");
        assert!(notes.contains(">一</w:delText>"), "{notes}");
        assert!(!part(&out, DOCUMENT_PART).contains("<w:ins "));
    }

    #[test]
    fn 増えた脚注と消えた脚注は参照ごと印を付ける() {
        let text = [(1, "甲の注"), (2, "乙の注"), (3, "丙の注")].map(|(id, t)| (id, p(t)));
        let notes: Vec<(u32, &str)> = text.iter().map(|(id, t)| (*id, t.as_str())).collect();
        let renumbered = [(1, notes[1].1), (2, notes[2].1)];
        for (old, new) in [
            // 真ん中、先頭、末尾の脚注が消える。番号は詰められる。
            ("条文#1の前#2の後#3", "条文の前#1の後#2"),
            // 文字も同時に変わる。
            ("条文#1の前半#2の後#3", "条文の後半#1の後#2"),
            // 脚注ごと文字が消える。
            ("条文あ#1いの前#2の後#3", "条文の前#1の後#2"),
        ] {
            let more = with_notes(&cited(old), &notes, None);
            let less = with_notes(&cited(new), &renumbered, None);
            let gone = compared(&more, &less);
            let xml = part(&gone, "word/footnotes.xml");
            assert!(xml.contains("<w:delText>甲の注</w:delText>"), "{xml}");
            compared(&less, &more);
        }
    }

    #[test]
    fn 段落ごと増減した脚注も両側に戻る() {
        let (kept, gone) = (p("残る注"), p("消える注"));
        let more = with_notes(
            &[cited("消える段落の文#1"), cited("残る段落の文#2")].concat(),
            &[(1, &gone), (2, &kept)],
            None,
        );
        let less = with_notes(&cited("残る段落の文#1"), &[(1, &kept)], None);
        compared(&more, &less);
        compared(&less, &more);
    }

    #[test]
    fn ヘッダーの変更にも印を付ける() {
        let old = with_notes(&p("本文"), &[], Some(&p("第一版")));
        let new = with_notes(&p("本文"), &[], Some(&p("第二版")));
        let header = part(&compared(&old, &new), "word/header1.xml");
        assert_eq!(texts(&decide(&header, "w:ins")), ["第二版"], "{header}");
        assert_eq!(texts(&decide(&header, "w:del")), ["第一版"], "{header}");

        let without = with_notes(&p("本文"), &[], None);
        let header = part(&compared(&without, &new), "word/header1.xml");
        assert_eq!(texts(&decide(&header, "w:ins")), ["第二版"], "{header}");
        assert!(texts(&decide(&header, "w:del")).is_empty(), "{header}");
        // 同じものには触らない。
        assert!(!part(&compared(&new, &new), "word/header1.xml").contains("<w:ins"));
    }

    /// 参照の前後で文字が消えても、参照が文の中で動いても、元の所に戻る。
    #[test]
    fn 残る脚注の参照は旧でも同じ文字の隣にある() {
        let note = p("注");
        let texts = [
            "契約#1は",
            "契約書#1は",
            "契約#1書は",
            "書契約#1",
            "契約は#1",
            "#1契約は",
            "約款#1",
            "#1",
        ];
        for old in texts {
            for new in texts {
                let notes: &[(u32, &str)] = &[(1, &note)];
                let out = compared(
                    &with_notes(&cited(old), notes, None),
                    &with_notes(&cited(new), notes, None),
                );
                if old == new {
                    assert!(!part(&out, DOCUMENT_PART).contains("<w:ins "));
                }
                let count = part(&out, "word/footnotes.xml")
                    .matches("<w:footnote ")
                    .count();
                let moved = (old, new) == ("契約#1は", "契約は#1");
                if moved || (old, new) == ("契約#1は", "契約書#1は") {
                    assert_eq!(count, if moved { 3 } else { 2 }, "{old} → {new}");
                }
            }
        }
    }

    /// 脚注のパーツを持たない側からは、脚注が消えたことになる。
    #[test]
    fn 脚注のパーツが無い文書にも消えた脚注を残す() {
        let old = with_notes(&cited("本文#1の続き"), &[(1, &p("消える注"))], None);
        let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
        for (name, xml) in [
            (
                CONTENT_TYPES_PART,
                r#"<Types xmlns="t"></Types>"#.to_string(),
            ),
            (DOCUMENT_PART, format!("{HEAD}{}{TAIL}", p("本文の続き"))),
        ] {
            writer
                .start_file(name, SimpleFileOptions::default())
                .unwrap();
            writer.write_all(xml.as_bytes()).unwrap();
        }
        let new = writer.finish().unwrap().into_inner();
        let out = compared(&old, &new);
        assert!(part(&out, CONTENT_TYPES_PART).contains(r#"PartName="/word/footnotes.xml""#));
        assert!(part(&out, RELATIONSHIPS_PART).contains(r#"Target="footnotes.xml""#));
        let notes = part(&out, "word/footnotes.xml");
        assert!(notes.contains(r#"w:type="separator""#), "{notes}");
        assert_eq!(notes.matches("<w:footnote ").count(), 2, "{notes}");
    }

    /// 持ってきた XML の接頭辞が新の側で宣言されていないと、Word が開けない。
    #[test]
    fn 消えた段落が使う名前空間を補う() {
        let new = format!("{HEAD}{}{TAIL}", p("残る"));
        let old = concat!(
            r#"<w:document xmlns:w="w" xmlns:w14="fourteen" xmlns:w15="unused" "#,
            r#"xmlns:mc="compat" mc:Ignorable="w14 w15"></w:document>"#
        );
        let out = package::with_namespaces(new.replace("<w:p>", r#"<w:p w14:paraId="1">"#), old);
        let root = &out[..out.find("<w:body>").unwrap()];
        assert!(root.contains(r#" xmlns:w14="fourteen""#), "{root}");
        assert!(root.contains(r#" xmlns:mc="compat""#), "{root}");
        assert!(root.contains(r#" mc:Ignorable="w14""#), "{root}");
        assert!(!root.contains("w15"), "{root}");
        assert_eq!(root.matches("xmlns:w=").count(), 1, "{root}");
        // 要らなければ触らない。
        assert_eq!(package::with_namespaces(new.clone(), old), new);
    }

    /// 箱の中へ移った段落は、消えて入ったものになる。その参照も同じ。
    #[test]
    fn テキストボックスへ移った段落の脚注も残す() {
        let note = p("注");
        let notes: &[(u32, &str)] = &[(1, &note)];
        let boxed = boxed("抱える段落", &[&["箱へ移る段落"]]);
        let inside = cited("箱へ移る段落#1");
        let moved = boxed.replace("<w:p><w:r><w:t>箱へ移る段落</w:t></w:r></w:p>", &inside);
        let old = with_notes(&[inside.as_str(), &p("末尾")].concat(), notes, None);
        let new = with_notes(&[moved.as_str(), &p("末尾")].concat(), notes, None);
        let out = compared(&old, &new);
        let body = part(&out, DOCUMENT_PART);
        assert_eq!(body.matches("<w:footnoteReference").count(), 2, "{body}");
    }

    /// Info-ZIP で固めた docx は、各パーツに独自の拡張情報を持つ。
    #[test]
    fn info_zipで固めた文書も合成する() {
        let packed = include_bytes!("../../../public/fixtures/hyperlink.docx");
        assert!(packed.windows(2).any(|bytes| bytes == b"ux"));
        compared(&docx(&p("元の文")), packed);
    }

    /// 本文と同じく、際限のない入れ子はスタックを使い切る前に断る。
    #[test]
    fn ヘッダーの深すぎる表を断る() {
        let (open, close) = ("<w:tbl><w:tr><w:tc>", "</w:tc></w:tr></w:tbl>");
        let deep = format!("{}{}{}", open.repeat(300), p("底"), close.repeat(300));
        let old = with_notes(&p("本文"), &[], Some(&p("浅い")));
        let new = with_notes(&p("本文"), &[], Some(&deep));
        let options = DiffOptions::default();
        let load = |bytes: &[u8]| load_document_bytes(bytes, &Limits::default()).unwrap();
        let diff = diff_documents("old", "new", &load(&old), &load(&new), &options);
        assert!(diff_stories(&old, &new, &diff, &options).is_err());
    }
}
