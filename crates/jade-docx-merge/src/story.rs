//! 本文の外にある文章: 脚注、文末脚注、ヘッダー、フッター。
//!
//! どれも中身は本文と同じ段落と表なので、本文の形に包んで同じ差分と同じ合成に
//! かける。脚注は番号が振り直されるので、対応する段落の中の参照の順で組ませる。

use std::collections::{HashMap, HashSet};
use std::io::{Cursor, Read, Seek};
use std::ops::Range;
use std::rc::Rc;

use anyhow::{Context, Result};
use docx_diff::{
    diff_documents, load_document_parts, split_moves, BlockChange, ChangeKind, DiffOptions,
    DocumentDiff, DocumentIr, Limits, ParagraphChange,
};
use jade_docx_reader::word_namespaces::with_word_prefix;
use zip::ZipArchive;

use crate::fragment::{BlockId, Body};
use crate::markup::{attribute, content_of, element_end, tags, tags_from, Tag, TagKind};
use crate::paragraph::{child_text, note_references, stays, unchanged};
use crate::{read_part, relationships, DOCUMENT_PART};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum NoteKind {
    Footnote,
    Endnote,
}

impl NoteKind {
    pub const ALL: [Self; 2] = [Self::Footnote, Self::Endnote];

    pub fn part(self) -> &'static str {
        match self {
            Self::Footnote => "word/footnotes.xml",
            Self::Endnote => "word/endnotes.xml",
        }
    }

    pub fn element(self) -> &'static str {
        match self {
            Self::Footnote => "w:footnote",
            Self::Endnote => "w:endnote",
        }
    }
}

/// 脚注の種類と `w:id`。
pub type NoteKey = (NoteKind, String);

/// `tag` が脚注の参照なら、指している脚注。
pub fn note_key(xml: &str, tag: &Tag<'_>) -> Option<NoteKey> {
    let kind = match tag.name {
        "w:footnoteReference" => NoteKind::Footnote,
        "w:endnoteReference" => NoteKind::Endnote,
        _ => return None,
    };
    (tag.kind != TagKind::Close).then_some((kind, attribute(xml, tag, "w:id")?.to_string()))
}

/// 文章のありか。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Place {
    pub part: String,
    /// 脚注なら、そのパーツの中のどれか。
    pub note: Option<NoteKey>,
}

/// 本文の外にある文章 1 つの変更。組になった脚注は、変わらなくても並ぶ。
#[derive(Debug, Clone)]
pub struct Story {
    /// 片側に無ければ `None`。両方が `None` になることはない。
    pub(crate) old: Option<Place>,
    pub(crate) new: Option<Place>,
    /// 中身の変更。番号はその文章の中で振る。
    pub blocks: Vec<BlockChange>,
}

/// 本文の外の文章を比べ、変わったものを返す。`diff` は本文の差分で、脚注の
/// 参照を組ませるのに使う。無くなったヘッダーは、結果に置き場所が無いので
/// 含めない。
pub fn diff_stories(
    old_docx: &[u8],
    new_docx: &[u8],
    diff: &DocumentDiff,
    options: &DiffOptions,
) -> Result<Vec<Story>> {
    let mut old = Side::open(old_docx).context("旧")?;
    let mut new = Side::open(new_docx).context("新")?;
    let mut pairs = note_pairs(&mut old, &mut new, diff)?;
    pairs.extend(header_pairs(&mut old, &mut new));

    let mut stories = Vec::new();
    for (old_place, new_place) in pairs {
        let old_xml = old_place.as_ref().and_then(|place| old.wrapped(place));
        let new_xml = new_place.as_ref().and_then(|place| new.wrapped(place));
        // 変わらない脚注も、参照の対応を合成へ伝えるために残す。
        let paired_note = |place: &Option<Place>| place.as_ref().is_some_and(|p| p.note.is_some());
        let paired_note = paired_note(&old_place) && paired_note(&new_place);
        if old_xml == new_xml {
            if paired_note {
                stories.push(Story {
                    old: old_place,
                    new: new_place,
                    blocks: Vec::new(),
                });
            }
            continue;
        }
        let (old_ir, new_ir) = (old.read(old_xml.as_deref())?, new.read(new_xml.as_deref())?);
        let mut blocks = diff_documents("", "", &old_ir, &new_ir, options).blocks;
        split_moves(&mut blocks);
        let story = Story {
            old: old_xml.and(old_place),
            new: new_xml.and(new_place),
            blocks,
        };
        let changed = story
            .blocks
            .iter()
            .any(|b| b.kind() != ChangeKind::Unchanged);
        if changed || paired_note || story.old.is_none() || story.new.is_none() {
            stories.push(story);
        }
    }
    Ok(stories)
}

/// 読んだパーツを覚えておく文書。脚注は 1 つのパーツに何百もある。
pub(crate) struct Parts<'a> {
    pub archive: ZipArchive<Cursor<&'a [u8]>>,
    pub read: HashMap<String, Rc<str>>,
    /// 脚注ごとの、中身がある範囲。
    notes: HashMap<NoteKind, HashMap<String, Range<usize>>>,
}

impl<'a> Parts<'a> {
    pub fn open(docx: &'a [u8]) -> Result<Self> {
        Ok(Self {
            archive: ZipArchive::new(Cursor::new(docx))?,
            read: HashMap::new(),
            notes: HashMap::new(),
        })
    }

    pub fn read(&mut self, part: &str) -> Result<Rc<str>> {
        if let Some(xml) = self.read.get(part) {
            return Ok(Rc::clone(xml));
        }
        let xml: Rc<str> = prefixed_part(&mut self.archive, part)?.into();
        self.read.insert(part.to_string(), Rc::clone(&xml));
        Ok(xml)
    }

    /// `place` の中身がある範囲。
    pub fn content(&mut self, place: &Place) -> Option<Range<usize>> {
        let xml = self.read(&place.part).ok()?;
        let Some((kind, id)) = &place.note else {
            let tag = tags(&xml).next()?;
            return Some(content_of(&xml, &(tag.start..element_end(&xml, &tag))));
        };
        let notes = self.notes.entry(*kind).or_insert_with(|| {
            let mut notes = HashMap::new();
            for tag in tags(&xml) {
                if tag.name == kind.element() && tag.kind != TagKind::Close {
                    let Some(id) = attribute(&xml, &tag, "w:id") else {
                        continue;
                    };
                    let range = tag.start..element_end(&xml, &tag);
                    notes
                        .entry(id.to_string())
                        .or_insert_with(|| content_of(&xml, &range));
                }
            }
            notes
        });
        notes.get(id).cloned()
    }
}

struct Side<'a> {
    parts: Parts<'a>,
    document: Rc<str>,
    numbering: Option<String>,
    styles: Option<String>,
}

impl<'a> Side<'a> {
    fn open(docx: &'a [u8]) -> Result<Self> {
        let mut parts = Parts::open(docx)?;
        Ok(Self {
            numbering: read_part(&mut parts.archive, "word/numbering.xml").ok(),
            styles: read_part(&mut parts.archive, "word/styles.xml").ok(),
            document: parts.read(DOCUMENT_PART)?,
            parts,
        })
    }

    fn wrapped(&mut self, place: &Place) -> Option<String> {
        let range = self.parts.content(place)?;
        Some(wrap(&self.parts.read(&place.part).ok()?, &range))
    }

    fn read(&self, xml: Option<&str>) -> Result<DocumentIr> {
        match xml {
            None => Ok(DocumentIr { blocks: Vec::new() }),
            Some(xml) => load_document_parts(
                xml,
                self.numbering.as_deref(),
                self.styles.as_deref(),
                &Limits::default(),
            ),
        }
    }

    fn note_text(&mut self, key: &NoteKey) -> Option<String> {
        let place = note_place(key);
        let range = self.parts.content(&place)?;
        Some(child_text(&self.parts.read(&place.part).ok()?[range]))
    }
}

pub(crate) fn prefixed_part<R: Read + Seek>(
    parts: &mut ZipArchive<R>,
    name: &str,
) -> Result<String> {
    Ok(with_word_prefix(&read_part(parts, name)?).into_owned())
}

fn note_place(key: &NoteKey) -> Place {
    Place {
        part: key.0.part().to_string(),
        note: Some(key.clone()),
    }
}

/// 中身を、名前空間の宣言ごと本文の形に包む。
pub(crate) fn wrap(xml: &str, content: &Range<usize>) -> String {
    let attributes = tags(xml).next().map_or("", |tag| {
        let inner = &xml[tag.start + 1 + tag.name.len()..tag.end - 1];
        inner.strip_suffix('/').unwrap_or(inner)
    });
    format!(
        "<w:document{attributes}><w:body>{}</w:body></w:document>",
        &xml[content.clone()]
    )
}

type Pair = (Option<Place>, Option<Place>);

/// 本文が参照する脚注を組ませる。
fn note_pairs(old: &mut Side<'_>, new: &mut Side<'_>, diff: &DocumentDiff) -> Result<Vec<Pair>> {
    let (old_xml, new_xml) = (old.document.clone(), new.document.clone());
    let (all_old, all_new) = (notes_in(&old_xml), notes_in(&new_xml));
    if all_old.is_empty() && all_new.is_empty() {
        return Ok(Vec::new());
    }
    let (old_body, new_body) = (Body::parse(&old_xml)?, Body::parse(&new_xml)?);
    let mut paragraphs = Vec::new();
    paragraph_pairs(&diff.blocks, &mut paragraphs);

    let mut pairs: HashMap<NoteKey, NoteKey> = HashMap::new();
    let mut used: HashSet<NoteKey> = HashSet::new();
    for (old_index, new_index) in paragraphs
        .iter()
        .filter_map(|change| change.old_index.zip(change.new_index))
    {
        let notes = |body: &Body<'_>, index| {
            let range = body.range(BlockId::Paragraph(index));
            range.map_or_else(Vec::new, |range| notes_in(&body.xml[range]))
        };
        let mut from = notes(&old_body, old_index);
        let mut to = notes(&new_body, new_index);
        from.retain(|key| !used.contains(key));
        to.retain(|key| !pairs.contains_key(key));
        for kind in NoteKind::ALL {
            let mut from: Vec<_> = from.iter().filter(|key| key.0 == kind).collect();
            let mut to: Vec<_> = to.iter().filter(|key| key.0 == kind).collect();
            // 数が違えば、まず中身が同じものを組ませる。
            if from.len() != to.len() {
                to.retain(|new_key| {
                    let text = new.note_text(new_key);
                    let same = from.iter().position(|key| old.note_text(key) == text);
                    if let Some(at) = same {
                        let key = from.remove(at).clone();
                        used.insert(key.clone());
                        pairs.insert((*new_key).clone(), key);
                    }
                    same.is_none()
                });
            }
            for (from, to) in from.into_iter().zip(to) {
                used.insert(from.clone());
                pairs.insert(to.clone(), from.clone());
            }
        }
    }

    let gone = all_old.iter().filter(|key| !used.contains(*key));
    let mut out: Vec<Pair> = all_new
        .iter()
        .map(|key| (pairs.get(key).map(note_place), Some(note_place(key))))
        .collect();
    out.extend(gone.map(|key| (Some(note_place(key)), None)));
    Ok(out)
}

/// 組になった脚注のうち、参照が文の中で動いたもの。新の側の脚注で返す。
pub(crate) fn moved_notes(
    old: &Body<'_>,
    new: &Body<'_>,
    diff: &DocumentDiff,
    pairs: &HashMap<NoteKey, NoteKey>,
) -> HashSet<NoteKey> {
    let mut out = HashSet::new();
    if pairs.is_empty() {
        return out;
    }
    let mut paragraphs = Vec::new();
    paragraph_pairs(&diff.blocks, &mut paragraphs);
    for change in paragraphs {
        let range = |body: &Body<'_>, index: Option<usize>| body.range(BlockId::Paragraph(index?));
        let (Some(old_range), Some(new_range)) =
            (range(old, change.old_index), range(new, change.new_index))
        else {
            continue;
        };
        let moved = in_text_box(old.xml, old_range.start) != in_text_box(new.xml, new_range.start);
        let (old_xml, new_xml) = (&old.xml[old_range], &new.xml[new_range]);
        if !new_xml.contains("noteReference") || !old_xml.contains("noteReference") {
            continue;
        }
        let from: HashMap<NoteKey, usize> = note_references(old_xml)
            .into_iter()
            .map(|(at, _, _, key)| (key, at))
            .collect();
        let segments = match change.kind {
            ChangeKind::Changed => change.body_segments(),
            _ => unchanged(new_xml),
        };
        for (at, _, _, key) in note_references(new_xml) {
            let from = pairs.get(&key).and_then(|key| from.get(key));
            if from.is_some_and(|from| moved || !stays(&segments, *from, at)) {
                out.insert(key);
            }
        }
    }
    out
}

/// `at` がテキストボックスの中か。
fn in_text_box(xml: &str, at: usize) -> bool {
    let open = xml[..at].rfind("<w:txbxContent");
    open.is_some_and(|open| !xml[open..at].contains("</w:txbxContent>"))
}

/// 両側に残る段落。まるごと入れ替える行の中は含めない。
fn paragraph_pairs<'c>(blocks: &'c [BlockChange], out: &mut Vec<&'c ParagraphChange>) {
    for block in blocks {
        match block {
            BlockChange::Paragraph(change) => {
                if change.old_index.is_some() && change.new_index.is_some() {
                    out.push(change);
                }
            }
            BlockChange::Table(table) => {
                for row in table.rows.iter().filter(|row| !row.cells_differ()) {
                    for cell in &row.cells {
                        paragraph_pairs(&cell.blocks, out);
                    }
                }
            }
        }
    }
}

/// `xml` が参照する脚注を、初めて現れた順に 1 度ずつ返す。
fn notes_in(xml: &str) -> Vec<NoteKey> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    let mut at = 0usize;
    while let Some(tag) = tags_from(xml, at).next() {
        at = tag.end;
        if matches!(tag.name, "w:del" | "w:moveFrom") {
            at = element_end(xml, &tag);
        } else if let Some(key) = note_key(xml, &tag) {
            if seen.insert(key.clone()) {
                out.push(key);
            }
        }
    }
    out
}

/// 節ごとのヘッダーとフッターを組ませる。旧の節に自分のものが無ければ、前の
/// 節から引き継いでいるものと比べる。
fn header_pairs(old: &mut Side<'_>, new: &mut Side<'_>) -> Vec<Pair> {
    let old_sections = headers_by_section(&old.document, &mut old.parts.archive);
    let new_sections = headers_by_section(&new.document, &mut new.parts.archive);
    let mut inherited: Vec<HashMap<HeaderKey, String>> = Vec::new();
    for section in old_sections {
        let mut all = inherited.last().cloned().unwrap_or_default();
        all.extend(section);
        inherited.push(all);
    }
    let count = new_sections.len();
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for (index, section) in new_sections.into_iter().enumerate() {
        // 節の数が違っても、最後の節は最後の節と比べる。
        let source = match index + 1 == count {
            true => inherited.last(),
            false => inherited.get(index).or(inherited.last()),
        };
        let mut section: Vec<_> = section.into_iter().collect();
        section.sort();
        for (key, part) in section {
            if !seen.insert(part.clone()) {
                continue;
            }
            let place = |part: &String| Place {
                part: part.clone(),
                note: None,
            };
            let old = source.and_then(|source| source.get(&key)).map(place);
            out.push((old, Some(place(&part))));
        }
    }
    out
}

/// ヘッダーかフッターかと、`w:type`。
type HeaderKey = (bool, String);

fn headers_by_section<R: Read + Seek>(
    document: &str,
    parts: &mut ZipArchive<R>,
) -> Vec<HashMap<HeaderKey, String>> {
    let targets = relationships(parts, DOCUMENT_PART);
    let mut out = Vec::new();
    for section in tags(document).filter(|tag| tag.name == "w:sectPr") {
        if section.kind == TagKind::Close {
            continue;
        }
        let end = element_end(document, &section);
        let references = tags_from(document, section.end)
            .take_while(|tag| tag.start < end)
            .filter_map(|tag| {
                let header = match tag.name {
                    "w:headerReference" => true,
                    "w:footerReference" => false,
                    _ => return None,
                };
                let kind = attribute(document, &tag, "w:type").unwrap_or("default");
                let (_, target, _) = targets.get(attribute(document, &tag, "r:id")?)?;
                Some(((header, kind.to_string()), part_path(target)))
            });
        out.push(references.collect());
    }
    out
}

/// 本文の関係が指すパーツの、パッケージの中での名前。
pub(crate) fn part_path(target: &str) -> String {
    match target.strip_prefix('/') {
        Some(path) => path.to_string(),
        None => format!("word/{target}"),
    }
}
