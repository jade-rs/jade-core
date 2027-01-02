//! `word/document.xml` の段落と表に、差分と同じ番号を振る。
//!
//! 差分は段落と表を文書全体の通し番号で指してくる。その番号は
//! `jade-docx-extract` が返す順なので、ここでも同じ順に数える:
//! 段落は**閉じた順** (テキストボックスの中の段落は、それを抱える段落より
//! 先)、表は**開いた順**で段落を 1 つも含まない表は数えない。

use std::collections::HashMap;
use std::ops::Range;

use anyhow::{anyhow, Result};

use crate::markup::{content_of, element_end, is_spare_copy, tags, TagKind};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BlockId {
    Paragraph(usize),
    Table(usize),
}

pub struct Body<'a> {
    pub xml: &'a str,
    /// `<w:body>` の中身の範囲。末尾の `w:sectPr` は含めない。
    pub inner: Range<usize>,
    /// 番号順 (0 始まり) の範囲。
    paragraphs: Vec<Range<usize>>,
    tables: Vec<Range<usize>>,
    /// 開始位置から番号を引く。
    ids: HashMap<usize, BlockId>,
    /// すべての段落と表の開始位置 (昇順) と終わり。
    blocks: Vec<Range<usize>>,
    /// テキストボックスの中身の範囲。開始位置の昇順。
    text_boxes: Vec<Range<usize>>,
}

impl<'a> Body<'a> {
    pub fn parse(xml: &'a str) -> Result<Self> {
        let mut paragraphs: Vec<Range<usize>> = Vec::new();
        let mut tables: Vec<Range<usize>> = Vec::new();
        let mut open_paragraphs: Vec<usize> = Vec::new();
        // 表の開始位置と、開いたときの段落の数。
        let mut open_tables: Vec<(usize, usize)> = Vec::new();
        let mut body_start: Option<usize> = None;
        let mut body_end: Option<usize> = None;
        let mut section: Option<Range<usize>> = None;

        let mut text_boxes: Vec<Range<usize>> = Vec::new();
        let mut skipped_to = 0usize;

        for tag in tags(xml) {
            if tag.start < skipped_to {
                continue;
            }
            match (tag.name, tag.kind) {
                ("mc:Fallback", TagKind::Open) if is_spare_copy(xml, &tag) => {
                    skipped_to = element_end(xml, &tag)
                }
                ("w:txbxContent", TagKind::Open) => {
                    let element = tag.start..element_end(xml, &tag);
                    text_boxes.push(content_of(xml, &element));
                }
                ("w:body", TagKind::Open) => body_start = Some(tag.end),
                ("w:body", TagKind::Close) => body_end = Some(tag.start),
                ("w:p", TagKind::Open) => open_paragraphs.push(tag.start),
                ("w:p", TagKind::Empty) => paragraphs.push(tag.start..tag.end),
                ("w:p", TagKind::Close) => {
                    if let Some(start) = open_paragraphs.pop() {
                        paragraphs.push(start..tag.end);
                    }
                }
                ("w:tbl", TagKind::Open) => open_tables.push((tag.start, paragraphs.len())),
                ("w:tbl", TagKind::Close) => {
                    if let Some((start, before)) = open_tables.pop() {
                        if paragraphs.len() > before {
                            tables.push(start..tag.end);
                        }
                    }
                }
                ("w:sectPr", TagKind::Open | TagKind::Empty)
                    if open_paragraphs.is_empty() && open_tables.is_empty() =>
                {
                    section = Some(tag.start..tag.end)
                }
                ("w:sectPr", TagKind::Close) => {
                    if let Some(section) = section.as_mut().filter(|_| open_paragraphs.is_empty()) {
                        section.end = tag.end;
                    }
                }
                _ => {}
            }
        }
        tables.sort_by_key(|range| range.start);

        let start = body_start.ok_or_else(|| anyhow!("document.xml に <w:body> がありません"))?;
        let end = body_end.ok_or_else(|| anyhow!("document.xml の </w:body> が見つかりません"))?;
        // 本文の最後にあるものだけが、文書の節の設定。
        let end = section
            .filter(|section| xml[section.end..end].trim().is_empty())
            .map_or(end, |section| section.start);

        let mut ids = HashMap::with_capacity(paragraphs.len() + tables.len());
        for (index, range) in paragraphs.iter().enumerate() {
            ids.insert(range.start, BlockId::Paragraph(index + 1));
        }
        for (index, range) in tables.iter().enumerate() {
            ids.insert(range.start, BlockId::Table(index + 1));
        }
        let mut blocks: Vec<_> = paragraphs.iter().chain(&tables).cloned().collect();
        blocks.sort_by_key(|range| range.start);

        Ok(Self {
            xml,
            inner: start..end,
            paragraphs,
            tables,
            ids,
            blocks,
            text_boxes,
        })
    }

    /// 番号 (1 始まり) の段落や表がある範囲。
    pub fn range(&self, id: BlockId) -> Option<Range<usize>> {
        let (list, index) = match id {
            BlockId::Paragraph(index) => (&self.paragraphs, index),
            BlockId::Table(index) => (&self.tables, index),
        };
        list.get(index.checked_sub(1)?).cloned()
    }

    /// `within` の段落が抱えるテキストボックスの中身を順に返す。
    pub fn text_boxes(&self, within: &Range<usize>) -> Vec<Range<usize>> {
        // 中身の最初の段落は、中身と同じ位置から始まる。
        let first = self
            .text_boxes
            .partition_point(|range| range.start <= within.start);
        let mut out: Vec<Range<usize>> = Vec::new();
        for range in &self.text_boxes[first..] {
            if range.start >= within.end {
                break;
            }
            if out.last().is_none_or(|last| range.start >= last.end) {
                out.push(range.clone());
            }
        }
        out
    }

    /// `within` の中の段落と表を、いちばん外側のものだけ順に返す。
    pub fn outer_blocks(&self, within: Range<usize>) -> Vec<(BlockId, Range<usize>)> {
        let first = self
            .blocks
            .partition_point(|range| range.start < within.start);
        let mut out = Vec::new();
        let mut at = within.start;
        for range in &self.blocks[first..] {
            if range.start >= within.end {
                break;
            }
            if range.start >= at {
                out.push((self.ids[&range.start], range.clone()));
                at = range.end;
            }
        }
        out
    }
}

#[cfg(test)]
#[allow(non_snake_case)]
mod tests {
    use super::*;

    fn texts(xml: &str, body: &Body<'_>, within: Range<usize>) -> Vec<String> {
        body.outer_blocks(within)
            .into_iter()
            .map(|(id, range)| format!("{id:?}={}", &xml[range]))
            .collect()
    }

    #[test]
    fn 本文直下だけを順に返し_末尾の節の設定は含めない() {
        let xml = concat!(
            "<w:document><w:body><w:p>あ</w:p>",
            "<w:sdt><w:sdtContent><w:tbl><w:tr><w:tc><w:p/></w:tc></w:tr></w:tbl></w:sdtContent></w:sdt>",
            "<w:p>う</w:p><w:sectPr><w:pgSz/></w:sectPr></w:body></w:document>",
        );
        let body = Body::parse(xml).unwrap();
        assert_eq!(
            texts(xml, &body, body.inner.clone()),
            [
                "Paragraph(1)=<w:p>あ</w:p>",
                "Table(1)=<w:tbl><w:tr><w:tc><w:p/></w:tc></w:tr></w:tbl>",
                "Paragraph(3)=<w:p>う</w:p>",
            ]
        );
        assert!(xml[body.inner.end..].starts_with("<w:sectPr>"));
    }

    #[test]
    fn テキストボックスの段落は抱える段落より先に数える() {
        let xml = concat!(
            "<w:body><w:p><w:txbxContent><w:p>中</w:p></w:txbxContent></w:p>",
            "<w:p>後</w:p></w:body>",
        );
        let body = Body::parse(xml).unwrap();
        let ids: Vec<_> = body
            .outer_blocks(body.inner.clone())
            .into_iter()
            .map(|(id, _)| id)
            .collect();
        assert_eq!(ids, [BlockId::Paragraph(2), BlockId::Paragraph(3)]);
    }

    #[test]
    fn 互換用の写しの段落は数えない() {
        let xml = concat!(
            "<w:body><w:p><mc:AlternateContent>",
            "<mc:Choice><w:txbxContent><w:p>中</w:p></w:txbxContent></mc:Choice>",
            "<mc:Fallback><w:txbxContent><w:p>写し</w:p></w:txbxContent></mc:Fallback>",
            "</mc:AlternateContent></w:p><w:p>後</w:p></w:body>",
        );
        let body = Body::parse(xml).unwrap();
        let after = body.range(BlockId::Paragraph(3)).unwrap();
        assert_eq!(&xml[after], "<w:p>後</w:p>");
    }
}
