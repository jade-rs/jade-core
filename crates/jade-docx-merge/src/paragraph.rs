//! 書き換わった段落を、消えた文字と入った文字が両方見える形に組み直す。
//!
//! 差分は文字単位の内訳 (`segments`) を持っている。新の段落の run を先頭から
//! たどり、内訳の境目で run を割って、入った文字を `w:ins` に、消えた文字を
//! `w:del` に入れる。文字を持たないもの (画像、フィールドの区切り、脚注の参照、
//! リンク、ブックマーク) と run ごとの書式は、新の段落のものがそのまま残る。
//!
//! 消えた文字の書式は旧の段落から取る。

use docx_diff::{Segment, SegmentKind};

use crate::markup::{
    attribute, children, element_end, escape, is_spare_copy, open_and_close, tags, tags_from,
    text_of, Tag, TagKind,
};
use crate::revision::{Mode, RevisionIds};

/// 変わった段落を 1 つの `w:p` に組み直す。
pub fn rebuild_changed(
    new_xml: &str,
    old_xml: Option<&str>,
    segments: &[Segment],
    ids: &mut RevisionIds,
) -> String {
    if segments
        .iter()
        .all(|segment| segment.kind == SegmentKind::Equal)
    {
        return new_xml.to_string();
    }
    let new_text = side(segments, SegmentKind::Delete);
    if own_text(new_xml) != new_text {
        return rebuild_as_text(new_xml, segments, ids);
    }
    let old = old_xml
        .map(old_pieces)
        .filter(|pieces| {
            let text: String = pieces.iter().map(|piece| piece.text.as_str()).collect();
            text == side(segments, SegmentKind::Insert)
        })
        .unwrap_or_default();

    let mut changes = Changes::new(segments);
    let (open, close) = open_and_close(new_xml);
    let mut out = String::with_capacity(new_xml.len() + 256);
    out.push_str(&open);
    let end = match new_xml.strip_suffix(&close) {
        Some(head) => head.len(),
        None => new_xml.len(),
    };
    let mut at = tags(new_xml).next().map_or(end, |tag| tag.end);
    // `w:ins` の中にいる間は、入った文字を重ねて包まない。
    let mut inserted_until = 0usize;
    // フィールドの命令の中 (`begin` から `separate` まで) の深さ。ここへ消えた
    // 文字を挟むとフィールドが壊れる。
    let mut instruction = 0usize;

    while let Some(tag) = tags_from(new_xml, at).next().filter(|tag| tag.start < end) {
        out.push_str(&new_xml[at..tag.start]);
        at = tag.end;
        match (tag.name, tag.kind) {
            ("mc:Fallback", TagKind::Open) if is_spare_copy(new_xml, &tag) => {
                at = element_end(new_xml, &tag);
                out.push_str(&new_xml[tag.start..at]);
            }
            ("w:r", TagKind::Open) => {
                at = element_end(new_xml, &tag);
                rebuild_run(
                    &new_xml[tag.start..at],
                    tag.start < inserted_until,
                    &mut instruction,
                    &mut changes,
                    &old,
                    ids,
                    &mut out,
                );
            }
            ("w:pPr" | "w:del" | "w:moveFrom" | "w:sdtPr", TagKind::Open) => {
                at = element_end(new_xml, &tag);
                out.push_str(&new_xml[tag.start..at]);
            }
            ("w:ins" | "w:moveTo", TagKind::Open) => {
                inserted_until = inserted_until.max(element_end(new_xml, &tag));
                out.push_str(&new_xml[tag.start..at]);
            }
            _ => out.push_str(&new_xml[tag.start..at]),
        }
    }
    if at < end {
        out.push_str(&new_xml[at..end]);
    }
    let props = first_run_props(new_xml);
    changes.push_deleted(usize::MAX, &old, props, ids, &mut out);
    out.push_str(&close);
    out
}

/// 新の側の文字の位置で引ける形にした内訳。
struct Changes {
    /// 新の文字ごとに、入った文字か。
    inserted: Vec<bool>,
    /// 消えた文字。新の側の位置、旧の側の位置、文字。
    deleted: std::iter::Peekable<std::vec::IntoIter<(usize, usize, String)>>,
    /// 次に書き出す新の文字の位置。
    at: usize,
}

impl Changes {
    fn new(segments: &[Segment]) -> Self {
        let mut inserted = Vec::new();
        let mut deleted: Vec<(usize, usize, String)> = Vec::new();
        let mut old_at = 0usize;
        for segment in segments {
            let len = segment.text.chars().count();
            match segment.kind {
                SegmentKind::Delete => deleted.push((inserted.len(), old_at, segment.text.clone())),
                SegmentKind::Equal => inserted.resize(inserted.len() + len, false),
                SegmentKind::Insert => inserted.resize(inserted.len() + len, true),
            }
            if segment.kind != SegmentKind::Insert {
                old_at += len;
            }
        }
        Self {
            inserted,
            deleted: deleted.into_iter().peekable(),
            at: 0,
        }
    }

    /// `until` までに消えた文字があるか。
    fn deletes_by(&mut self, until: usize) -> bool {
        self.deleted.peek().is_some_and(|(at, ..)| *at <= until)
    }

    fn push_deleted(
        &mut self,
        until: usize,
        old: &[OldPiece],
        props: &str,
        ids: &mut RevisionIds,
        out: &mut String,
    ) {
        while let Some((_, old_at, text)) = self.deleted.next_if(|(at, ..)| *at <= until) {
            let runs = deleted_runs(old, old_at, &text, props);
            if !runs.is_empty() {
                out.push_str(&ids.wrap(Mode::Delete, &runs));
            }
        }
    }

    /// 次の `len` 文字のうち、同じ扱いで書ける長さと、入った文字か。
    fn stretch(&mut self, len: usize) -> (usize, bool) {
        let inserted = self.inserted.get(self.at).copied().unwrap_or(false);
        let mut end = self.at + len;
        if let Some((next, ..)) = self.deleted.peek() {
            end = end.min((*next).max(self.at + 1));
        }
        let same = self.inserted[self.at.min(self.inserted.len())..end.min(self.inserted.len())]
            .iter()
            .take_while(|&&other| other == inserted)
            .count();
        (same.max(1), inserted)
    }
}

/// 同じ扱いの中身をまとめて 1 つの run に書く。
struct RunWriter<'a> {
    open: &'a str,
    props: &'a str,
    content: String,
    inserted: bool,
}

impl RunWriter<'_> {
    fn push(&mut self, content: &str, inserted: bool, ids: &mut RevisionIds, out: &mut String) {
        if self.inserted != inserted {
            self.finish(ids, out);
            self.inserted = inserted;
        }
        self.content.push_str(content);
    }

    fn finish(&mut self, ids: &mut RevisionIds, out: &mut String) {
        if self.content.is_empty() {
            return;
        }
        let run = format!("{}{}{}</w:r>", self.open, self.props, self.content);
        self.content.clear();
        match self.inserted {
            true => out.push_str(&ids.wrap(Mode::Insert, &run)),
            false => out.push_str(&run),
        }
    }
}

fn rebuild_run(
    run: &str,
    already_inserted: bool,
    instruction: &mut usize,
    changes: &mut Changes,
    old: &[OldPiece],
    ids: &mut RevisionIds,
    out: &mut String,
) {
    let (open, _) = open_and_close(run);
    let mut writer = RunWriter {
        open: &open,
        props: "",
        content: String::new(),
        inserted: false,
    };
    for (tag, xml) in children(run) {
        if tag.name == "w:rPr" {
            writer.props = xml;
            continue;
        }
        if tag.name == "w:fldChar" {
            match attribute(run, &tag, "w:fldCharType") {
                Some("begin") => *instruction += 1,
                Some("separate" | "end") => *instruction = instruction.saturating_sub(1),
                _ => {}
            }
        }
        let text: Vec<char> = child_text(xml).chars().collect();
        if text.is_empty() {
            // 文字を持たないものは、変わったかどうかを差分が見ていない。
            writer.push(xml, false, ids, out);
            continue;
        }
        if *instruction > 0 {
            writer.push(xml, false, ids, out);
            changes.at += text.len();
            continue;
        }
        let mut done = 0usize;
        while done < text.len() {
            let at = changes.at;
            if changes.deletes_by(at) {
                writer.finish(ids, out);
                changes.push_deleted(at, old, writer.props, ids, out);
            }
            let left = text.len() - done;
            let (len, inserted) = match tag.name {
                "w:t" => changes.stretch(left),
                // 1 つの要素で 2 文字以上になるもの (ルビ、記号) は割れない。
                _ => (left, changes.stretch(left) == (left, true)),
            };
            let inserted = inserted && !already_inserted;
            if len == text.len() {
                writer.push(xml, inserted, ids, out);
            } else {
                let part: String = text[done..done + len].iter().collect();
                writer.push(&text_element("w:t", &part), inserted, ids, out);
            }
            done += len;
            changes.at += len;
        }
    }
    writer.finish(ids, out);
}

fn text_element(tag: &str, text: &str) -> String {
    format!(r#"<{tag} xml:space="preserve">{}</{tag}>"#, escape(text))
}

/// 段落の run の子 1 つが持つ文字。`jade-docx-extract` の数え方に合わせる。
pub fn child_text(xml: &str) -> String {
    let mut out = String::new();
    let mut at = 0usize;
    while let Some(tag) = tags_from(xml, at).next() {
        at = tag.end;
        if tag.kind == TagKind::Close {
            continue;
        }
        match tag.name {
            // テキストボックスの中は別の段落。
            "w:txbxContent" | "w:tabs" | "w:del" | "w:moveFrom" => at = element_end(xml, &tag),
            "mc:Fallback" if is_spare_copy(xml, &tag) => at = element_end(xml, &tag),
            _ => push_tag_text(xml, &tag, &mut out),
        }
    }
    out
}

fn push_tag_text(xml: &str, tag: &Tag<'_>, out: &mut String) {
    match tag.name {
        "w:t" | "w:delText" => out.push_str(&text_of(xml, tag)),
        "w:tab" | "w:ptab" => out.push('\t'),
        "w:br" | "w:cr" => out.push('\n'),
        "w:noBreakHyphen" => out.push('\u{2011}'),
        "w:sym" => out.push_str(attribute(xml, tag, "w:char").unwrap_or_default()),
        _ => {}
    }
}

fn own_text(paragraph: &str) -> String {
    children(paragraph)
        .map(|(_, xml)| child_text(xml))
        .collect()
}

fn side(segments: &[Segment], without: SegmentKind) -> String {
    segments
        .iter()
        .filter(|segment| segment.kind != without)
        .map(|segment| segment.text.as_str())
        .collect()
}

/// 旧の段落の文字と、その run の書式。
#[derive(Debug)]
struct OldPiece {
    text: String,
    props: String,
    /// 文字ではなく要素として書くもの (タブ、改行、記号)。
    element: Option<String>,
}

fn old_pieces(paragraph: &str) -> Vec<OldPiece> {
    let mut pieces = Vec::new();
    let mut at = tags(paragraph).next().map_or(0, |tag| tag.end);
    let mut props = "";
    while let Some(tag) = tags_from(paragraph, at).next() {
        at = tag.end;
        if tag.kind == TagKind::Close {
            continue;
        }
        let end = element_end(paragraph, &tag);
        match tag.name {
            "w:r" => props = "",
            "w:rPr" => {
                props = &paragraph[tag.start..end];
                at = end;
            }
            "w:pPr" | "w:txbxContent" | "w:del" | "w:moveFrom" => at = end,
            "mc:Fallback" if is_spare_copy(paragraph, &tag) => at = end,
            _ => {
                let mut text = String::new();
                push_tag_text(paragraph, &tag, &mut text);
                if text.is_empty() {
                    continue;
                }
                let element = !matches!(tag.name, "w:t" | "w:delText");
                let element = element.then(|| paragraph[tag.start..end].to_string());
                pieces.push(OldPiece {
                    text,
                    props: props.to_string(),
                    element,
                });
            }
        }
    }
    pieces
}

/// 消えた文字の run。`old` があれば書式と要素をそこから取る。
fn deleted_runs(old: &[OldPiece], old_at: usize, text: &str, props: &str) -> String {
    if old.is_empty() {
        return format!("<w:r>{props}{}</w:r>", deleted_text(text));
    }
    let mut out = String::new();
    let (mut from, end) = (0usize, old_at + text.chars().count());
    for piece in old {
        let len = piece.text.chars().count();
        let (start, stop) = (from.max(old_at), (from + len).min(end));
        if start < stop {
            let content = match &piece.element {
                // 途中から消えた記号は 1 つの記号のまま消す。
                Some(element) => element.clone(),
                None => {
                    let part: String = piece
                        .text
                        .chars()
                        .skip(start - from)
                        .take(stop - start)
                        .collect();
                    text_element("w:delText", &part)
                }
            };
            out.push_str(&format!("<w:r>{}{content}</w:r>", piece.props));
        }
        from += len;
        if from >= end {
            break;
        }
    }
    out
}

/// タブと改行は、文字ではなく要素で書く。
fn deleted_text(text: &str) -> String {
    let mut out = String::new();
    for part in text.split_inclusive(['\t', '\n']) {
        let plain = part.trim_end_matches(['\t', '\n']);
        if !plain.is_empty() {
            out.push_str(&text_element("w:delText", plain));
        }
        match part.chars().last() {
            Some('\t') => out.push_str("<w:tab/>"),
            Some('\n') => out.push_str("<w:br/>"),
            _ => {}
        }
    }
    out
}

/// 内訳が新の段落と噛み合わないときの組み直し。文字だけを並べる。
fn rebuild_as_text(new_xml: &str, segments: &[Segment], ids: &mut RevisionIds) -> String {
    let (open, close) = open_and_close(new_xml);
    let props = children(new_xml)
        .find(|(tag, _)| tag.name == "w:pPr")
        .map_or("", |(_, xml)| xml);
    let run_props = first_run_props(new_xml);
    let mut out = format!("{open}{props}");
    for segment in segments.iter().filter(|segment| !segment.text.is_empty()) {
        let deleted = deleted_text(&segment.text);
        let kept = deleted.replace("w:delText", "w:t");
        match segment.kind {
            SegmentKind::Equal => out.push_str(&format!("<w:r>{run_props}{kept}</w:r>")),
            SegmentKind::Insert => {
                out.push_str(&ids.wrap(Mode::Insert, &format!("<w:r>{run_props}{kept}</w:r>")))
            }
            SegmentKind::Delete => {
                out.push_str(&ids.wrap(Mode::Delete, &format!("<w:r>{run_props}{deleted}</w:r>")))
            }
        }
    }
    out.push_str(&close);
    out
}

/// 最初の run の `w:rPr`。`w:pPr` の中の `w:rPr` は段落記号の書式なので見ない。
fn first_run_props(paragraph: &str) -> &str {
    children(paragraph)
        .find(|(tag, _)| tag.name == "w:r")
        .and_then(|(_, run)| children(run).find(|(tag, _)| tag.name == "w:rPr"))
        .map_or("", |(_, props)| props)
}

#[cfg(test)]
#[allow(non_snake_case)]
mod tests {
    use super::*;

    /// 前後の一致を除いた真ん中を、消えて入ったものとする。
    fn segments(old: &str, new: &str) -> Vec<Segment> {
        let (old, new): (Vec<char>, Vec<char>) = (old.chars().collect(), new.chars().collect());
        let head = old.iter().zip(&new).take_while(|(a, b)| a == b).count();
        let tail = old[head..].iter().rev().zip(new[head..].iter().rev());
        let tail = tail.take_while(|(a, b)| a == b).count();
        [
            (SegmentKind::Equal, &old[..head]),
            (SegmentKind::Delete, &old[head..old.len() - tail]),
            (SegmentKind::Insert, &new[head..new.len() - tail]),
            (SegmentKind::Equal, &old[old.len() - tail..]),
        ]
        .into_iter()
        .filter(|(_, text)| !text.is_empty())
        .map(|(kind, text)| Segment {
            kind,
            text: text.iter().collect(),
        })
        .collect()
    }

    fn rebuild(old: &str, new: &str) -> String {
        let segments = segments(&own_text(old), &own_text(new));
        rebuild_changed(
            new,
            Some(old),
            &segments,
            &mut RevisionIds::labelled("a", "d"),
        )
        .replace(r#" w:author="a" w:date="d""#, "")
    }

    #[test]
    fn 中身の無くなった段落も正しい_XML_になる() {
        assert_eq!(
            rebuild("<w:p><w:r><w:t>旧</w:t></w:r></w:p>", r#"<w:p w:x="1"/>"#),
            r#"<w:p w:x="1"><w:del w:id="1"><w:r><w:delText xml:space="preserve">旧</w:delText></w:r></w:del></w:p>"#
        );
    }

    #[test]
    fn 書式と画像とリンクを残して文字だけを割る() {
        let old = concat!(
            "<w:p><w:r><w:rPr><w:i/></w:rPr><w:t>甲は乙</w:t></w:r>",
            "<w:r><w:t>へ</w:t></w:r></w:p>"
        );
        let new = concat!(
            "<w:p><w:pPr><w:jc/></w:pPr>",
            "<w:r><w:rPr><w:b/></w:rPr><w:t>甲は丙</w:t><w:drawing/></w:r>",
            r#"<w:hyperlink r:id="rId1"><w:r><w:t>へ</w:t></w:r></w:hyperlink></w:p>"#
        );
        let out = rebuild(old, new);
        assert_eq!(
            out,
            concat!(
                "<w:p><w:pPr><w:jc/></w:pPr>",
                r#"<w:r><w:rPr><w:b/></w:rPr><w:t xml:space="preserve">甲は</w:t></w:r>"#,
                r#"<w:del w:id="1"><w:r><w:rPr><w:i/></w:rPr><w:delText xml:space="preserve">乙</w:delText></w:r></w:del>"#,
                r#"<w:ins w:id="2"><w:r><w:rPr><w:b/></w:rPr><w:t xml:space="preserve">丙</w:t></w:r></w:ins>"#,
                r#"<w:r><w:rPr><w:b/></w:rPr><w:drawing/></w:r>"#,
                r#"<w:hyperlink r:id="rId1"><w:r><w:t>へ</w:t></w:r></w:hyperlink></w:p>"#
            )
        );
    }

    #[test]
    fn タブと改行は要素のまま() {
        let out = rebuild(
            "<w:p><w:r><w:t>a</w:t><w:tab/><w:t>b</w:t></w:r></w:p>",
            r#"<w:p><w:r><w:t>a</w:t><w:br w:type="page"/><w:t>b</w:t></w:r></w:p>"#,
        );
        assert!(
            out.contains(r#"<w:del w:id="1"><w:r><w:tab/></w:r></w:del>"#),
            "{out}"
        );
        assert!(
            out.contains(r#"<w:ins w:id="2"><w:r><w:br w:type="page"/></w:r></w:ins>"#),
            "{out}"
        );
    }

    #[test]
    fn フィールドの命令には割り込まない() {
        let field = |instruction: &str, result: &str| {
            format!(
                concat!(
                    r#"<w:p><w:r><w:fldChar w:fldCharType="begin"/></w:r>"#,
                    "<w:r><w:instrText>{}</w:instrText></w:r>",
                    r#"<w:r><w:fldChar w:fldCharType="separate"/></w:r>"#,
                    "<w:r><w:t>{}</w:t></w:r>",
                    r#"<w:r><w:fldChar w:fldCharType="end"/></w:r></w:p>"#
                ),
                instruction, result
            )
        };
        let out = rebuild(&field("REF a", "第1条"), &field("REF b", "第2条"));
        assert!(
            out.contains("<w:r><w:instrText>REF b</w:instrText></w:r>"),
            "{out}"
        );
        // 命令の違いは見える文字ではない。
        assert!(!out.contains("REF a"), "{out}");
    }

    #[test]
    fn 要素で書かれた文字と互換用の写し() {
        let paragraph = |hyphen: &str, text: &str| {
            format!(
                "<w:p><w:r><w:t>a</w:t>{hyphen}</w:r><mc:AlternateContent><mc:Choice><w:r><w:t>{text}</w:t></w:r>\
                 </mc:Choice><mc:Fallback><w:r><w:t>写し</w:t></w:r></mc:Fallback></mc:AlternateContent></w:p>"
            )
        };
        let out = rebuild(&paragraph("<w:noBreakHyphen/>", "旧"), &paragraph("", "新"));
        assert!(out.contains("<w:noBreakHyphen/></w:r>"), "{out}");
        assert!(
            out.contains("<mc:Fallback><w:r><w:t>写し</w:t></w:r></mc:Fallback>"),
            "{out}"
        );
        assert!(
            out.contains(r#"<w:t xml:space="preserve">新</w:t>"#) || out.contains("<w:t>新</w:t>")
        );
    }

    #[test]
    fn 元からある挿入の中では重ねて包まない() {
        let out = rebuild(
            "<w:p><w:r><w:t>a</w:t></w:r></w:p>",
            r#"<w:p><w:r><w:t>a</w:t></w:r><w:ins w:id="9"><w:r><w:t>b</w:t></w:r></w:ins></w:p>"#,
        );
        assert_eq!(out.matches("<w:ins ").count(), 1, "{out}");
    }

    #[test]
    fn 変更は渡した名前と日時で記録する() {
        let mut ids = RevisionIds::labelled("Ann & Co", "2026-10-22T09:00:00Z");
        let out = rebuild_changed(
            "<w:p><w:r><w:t>new</w:t></w:r></w:p>",
            None,
            &[
                Segment {
                    kind: SegmentKind::Delete,
                    text: "a<b".into(),
                },
                Segment {
                    kind: SegmentKind::Insert,
                    text: "new".into(),
                },
            ],
            &mut ids,
        );
        assert_eq!(
            out.matches(r#"w:author="Ann &amp; Co""#).count(),
            2,
            "{out}"
        );
        assert!(out.contains(r#"w:date="2026-10-22T09:00:00Z""#), "{out}");
        assert!(out.contains("a&lt;b"), "{out}");
    }
}
