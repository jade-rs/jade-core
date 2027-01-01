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
//! テキストボックスの中の変更は印を付けない (新の側のまま出す)。動いただけの
//! ものも印を付けない。印が要るなら先に `docx_diff::split_moves` で分ける。

mod fragment;
mod markup;
mod paragraph;
mod revision;

use std::collections::{HashMap, HashSet};
use std::io::{Cursor, Read, Seek, Write};
use std::ops::Range;

use anyhow::{Context, Result};
use docx_diff::{BlockChange, ChangeKind, DocumentDiff, RowChange, TableChange};
use jade_docx_reader::word_namespaces::with_word_prefix;
use zip::write::SimpleFileOptions;
use zip::{ZipArchive, ZipWriter};

use fragment::{BlockId, Body};
use markup::{attribute, content_of, tags};
use revision::{cells_of, mark_block, mark_row, mark_table, rows_of, Carried, Mode, RevisionIds};

const DOCUMENT_PART: &str = "word/document.xml";
const RELATIONSHIPS_PART: &str = "word/_rels/document.xml.rels";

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

fn merge_with(
    old_docx: &[u8],
    new_docx: &[u8],
    diff: &DocumentDiff,
    ids: RevisionIds,
) -> Result<Vec<u8>> {
    let mut old_parts = ZipArchive::new(Cursor::new(old_docx))?;
    let mut new_parts = ZipArchive::new(Cursor::new(new_docx))?;
    let old_xml = read_part(&mut old_parts, DOCUMENT_PART).context("旧の document.xml")?;
    let new_xml = read_part(&mut new_parts, DOCUMENT_PART).context("新の document.xml")?;
    // The diff numbers blocks as extraction reads them, under `w:` names.
    let (old_xml, new_xml) = (with_word_prefix(&old_xml), with_word_prefix(&new_xml));

    let mut merger = Merger {
        old: Body::parse(&old_xml).context("旧の本文")?,
        new: Body::parse(&new_xml).context("新の本文")?,
        carried: carried(&mut old_parts, &mut new_parts),
        ids,
    };
    let merged = merger.document(&diff.blocks);
    repack(new_docx, &merged)
}

struct Merger<'a> {
    old: Body<'a>,
    new: Body<'a>,
    carried: Carried,
    ids: RevisionIds,
}

impl Merger<'_> {
    fn document(&mut self, blocks: &[BlockChange]) -> String {
        let (old, new) = (self.old.inner.clone(), self.new.inner.clone());
        let xml = self.new.xml;
        let mut out = String::with_capacity(xml.len() + xml.len() / 4);
        out.push_str(&xml[..new.start]);
        self.blocks(old, new.clone(), blocks, &mut out);
        out.push_str(&xml[new.end..]);
        out
    }

    /// 本文、またはセル 1 つの中身を合成する。
    ///
    /// 並べる順は**新の文書の並び**を軸にする。消えたものは、旧の文書で直前に
    /// あった「新にも残っているもの」の後ろへ差し込む。最後に書いたものが
    /// 消えた表なら `true` (セルは段落で終わらなければならない)。
    fn blocks(
        &mut self,
        old_range: Range<usize>,
        new_range: Range<usize>,
        changes: &[BlockChange],
        out: &mut String,
    ) -> bool {
        let mut by_old: HashMap<BlockId, &BlockChange> = HashMap::new();
        let mut by_new: HashMap<BlockId, &BlockChange> = HashMap::new();
        for change in changes {
            let (old, new) = ids_of(change);
            if let Some(id) = old {
                by_old.insert(id, change);
            }
            if let Some(id) = new {
                by_new.insert(id, change);
            }
        }

        // 旧の並びを辿り、消えたものを「直前の残っているもの」に紐づける。
        let new_blocks = self.new.outer_blocks(new_range.clone());
        let placed: HashSet<BlockId> = new_blocks.iter().map(|(id, _)| *id).collect();
        let mut removed: HashMap<Option<BlockId>, Vec<(BlockId, Range<usize>)>> = HashMap::new();
        let mut anchor: Option<BlockId> = None;
        for (id, range) in self.old.outer_blocks(old_range) {
            let Some(change) = by_old.get(&id) else {
                continue;
            };
            match ids_of(change).1 {
                None => removed.entry(anchor).or_default().push((id, range)),
                Some(new) if placed.contains(&new) => anchor = Some(new),
                Some(_) => {}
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
            self.block(range, by_new.get(&id).copied(), out);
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
                BlockId::Paragraph(_) => {
                    mark_block(xml, Mode::Delete, &mut self.ids, &self.carried)
                }
                BlockId::Table(_) => mark_table(xml, Mode::Delete, &mut self.ids, &self.carried),
            });
        }
        matches!(removed.last(), Some((BlockId::Table(_), _)))
    }

    fn block(&mut self, range: Range<usize>, change: Option<&BlockChange>, out: &mut String) {
        let xml = &self.new.xml[range.clone()];
        match change {
            Some(BlockChange::Paragraph(change)) => match change.kind {
                ChangeKind::Added => {
                    out.push_str(&mark_block(xml, Mode::Insert, &mut self.ids, &self.carried))
                }
                ChangeKind::Changed => {
                    let old = change
                        .old_index
                        .and_then(|index| self.old.range(BlockId::Paragraph(index)))
                        .map(|range| &self.old.xml[range]);
                    out.push_str(&paragraph::rebuild_changed(
                        xml,
                        old,
                        &change.body_segments(),
                        &mut self.ids,
                    ));
                }
                // 移動と無変更はそのまま。移動そのものは一覧と左右の枠で見える。
                _ => out.push_str(xml),
            },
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
                let marked = mark_table(new_table, Mode::Insert, &mut self.ids, &self.carried);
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
                    out.push_str(&mark_row(xml, Mode::Insert, &mut self.ids, &self.carried))
                }
                // Word の変更履歴にはセル 1 つの増減が無いので、行ごと入れ替える。
                Some(change) if change.cells_differ() => {
                    let old = row(change.old_index).and_then(|old| old_rows.get(old));
                    if let Some(old) = old {
                        let xml = &self.old.xml[old.clone()];
                        out.push_str(&mark_row(xml, Mode::Delete, &mut self.ids, &self.carried));
                    }
                    out.push_str(&mark_row(xml, Mode::Insert, &mut self.ids, &self.carried))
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
            out.push_str(&mark_row(xml, Mode::Delete, &mut self.ids, &self.carried));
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
            if self.blocks(old_cell, content, &changes.blocks, out) {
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

/// 旧の側から持ってきても、新の側で同じものを指す参照。
fn carried<R: Read + Seek>(old: &mut ZipArchive<R>, new: &mut ZipArchive<R>) -> Carried {
    let relationships = |parts: &mut ZipArchive<R>| -> HashMap<String, (String, String, bool)> {
        let xml = read_part(parts, RELATIONSHIPS_PART).unwrap_or_default();
        tags(&xml)
            .filter(|tag| tag.name.rsplit(':').next() == Some("Relationship"))
            .filter_map(|tag| {
                let value = |name| attribute(&xml, &tag, name).unwrap_or_default().to_string();
                let id = value("Id");
                let external = value("TargetMode") == "External";
                (!id.is_empty()).then(|| (id, (value("Type"), value("Target"), external)))
            })
            .collect()
    };
    let (old_relationships, new_relationships) = (relationships(old), relationships(new));
    let mut same_part = |target: &str| {
        let path = match target.strip_prefix('/') {
            Some(path) => path.to_string(),
            None => format!("word/{target}"),
        };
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
    let notes = ["footnotes.xml", "endnotes.xml"].map(|part| {
        let path = format!("word/{part}");
        read_bytes(old, &path) == read_bytes(new, &path)
    });
    Carried {
        relationships: ids,
        notes: notes == [true, true],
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

/// 新の docx をそのまま写しつつ、document.xml だけ差し替える。
fn repack(new_docx: &[u8], document_xml: &str) -> Result<Vec<u8>> {
    let mut archive = ZipArchive::new(Cursor::new(new_docx))?;
    let mut writer = ZipWriter::new(Cursor::new(Vec::with_capacity(new_docx.len())));
    let options = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);

    for index in 0..archive.len() {
        let entry = archive.by_index_raw(index)?;
        if entry.is_dir() {
            continue;
        }
        if entry.name()? == DOCUMENT_PART {
            writer.start_file(DOCUMENT_PART, options)?;
            writer.write_all(document_xml.as_bytes())?;
        } else {
            // 変えないパーツは圧縮されたまま写す。
            writer.raw_copy_file(entry)?;
        }
    }
    Ok(writer.finish()?.into_inner())
}

#[cfg(test)]
#[allow(non_snake_case)]
mod tests {
    use super::*;
    use docx_diff::{diff_documents, load_document_bytes, DiffOptions, Limits};
    use markup::{children, element_end, tags_from, Tag, TagKind};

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
}
