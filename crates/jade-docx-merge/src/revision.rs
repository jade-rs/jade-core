//! 段落や行を「挿入」「削除」に印を付ける。
//!
//! Word の変更履歴 (`w:ins` / `w:del`) と同じ形にする。こうしておくと、
//! 描く側は変更履歴を表示する既存の道をそのまま使える。合成のために
//! 独自の印を作らないのは、その道に乗せるため。
//!
//! 削除した文字は `w:t` ではなく `w:delText` に入れる決まりになっている
//! (ECMA-376 §17.3.3.7)。`w:t` のままだと本文として読まれてしまう。

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::ops::Range;

use crate::markup::{children, element_end, open_and_close, tags, tags_from, Tag, TagKind};
use crate::story::{note_key, NoteKey};

/// 変更履歴の作者。実在の人物ではないと分かる名前にする。
pub const AUTHOR: &str = "ellisii";
/// 変更履歴の日時。比較のたびに変わると差分が出るので固定する。
pub const DATE: &str = "1970-01-01T00:00:00Z";

/// 連番と、変更に付ける作者と日時。番号は 1 つの文書の中で重ならなければよい。
#[derive(Debug)]
pub struct RevisionIds {
    next: usize,
    author: String,
    date: String,
}

impl Default for RevisionIds {
    fn default() -> Self {
        Self::labelled(AUTHOR, DATE)
    }
}

impl RevisionIds {
    /// 変更を `author` の `date` のものとして記録する。Word の「変更の
    /// 表示名」に当たる。
    pub fn labelled(author: &str, date: &str) -> Self {
        Self {
            next: 0,
            author: author.to_string(),
            date: date.to_string(),
        }
    }

    pub fn next(&mut self) -> usize {
        self.next += 1;
        self.next
    }

    /// 中身を包まない印。段落記号や行に付ける。
    pub fn marker(&mut self, mode: Mode) -> String {
        let id = self.next();
        format!("<{}{}/>", mode.tag(), self.attrs(id))
    }

    /// `runs` を挿入 / 削除として包む。
    pub fn wrap(&mut self, mode: Mode, runs: &str) -> String {
        let id = self.next();
        let tag = mode.tag();
        format!("<{tag}{}>{runs}</{tag}>", self.attrs(id))
    }

    /// `w:ins` / `w:del` に付ける属性。
    pub fn attrs(&self, id: usize) -> String {
        format!(
            r#" w:id="{id}" w:author="{}" w:date="{}""#,
            escape_attr(&self.author),
            escape_attr(&self.date)
        )
    }
}

fn escape_attr(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// 旧の文書から持ってくる XML が、新の文書でもそのまま使える参照。
///
/// 画像やリンクは `r:id` で、脚注は番号で別のパーツを指す。新の側で同じものを
/// 指していない参照を持ち込むと、別の画像が出たり、Word が開けない文書に
/// なったりする。
#[derive(Debug, Default)]
pub struct Carried {
    /// 新旧で同じものを指す `r:id`。
    pub relationships: HashSet<String>,
    /// 脚注と文末脚注のパーツが新旧で同じか。
    pub same_notes: bool,
    /// 新の側へ写した旧の脚注と、そこでの番号。
    pub note_ids: HashMap<NoteKey, String>,
}

impl Carried {
    /// 旧の側の脚注の参照を、新の側の番号に直したもの。相手が無ければ `None`。
    pub fn note_reference(&self, xml: &str, tag: &Tag<'_>) -> Option<String> {
        let raw = &xml[tag.start..tag.end];
        let key = note_key(xml, tag)?;
        let Some(id) = self.note_ids.get(&key) else {
            return self.same_notes.then(|| raw.to_string());
        };
        ["\"", "'"].iter().find_map(|quote| {
            let old = format!("w:id={quote}{}{quote}", key.1);
            raw.contains(&old)
                .then(|| raw.replacen(&old, &format!("w:id={quote}{id}{quote}"), 1))
        })
    }

    fn allows(&self, xml: &str) -> bool {
        let mut rest = xml;
        while let Some(at) = rest.find(" r:") {
            rest = &rest[at + 3..];
            let value = rest
                .split_once('=')
                .filter(|(name, _)| name.bytes().all(|byte| byte.is_ascii_alphanumeric()))
                .and_then(|(_, value)| value.get(1..)?.split(['"', '\'']).next());
            if value.is_some_and(|id| !id.is_empty() && !self.relationships.contains(id)) {
                return false;
            }
        }
        true
    }
}

/// 段落を含む XML (段落、セル、行) を、まるごと挿入または削除にする。
///
/// run だけでなく段落記号にも印を付ける。run だけだと、変更を承諾したときに
/// 空の段落が残る。`carried` は旧の側から持ってくるもの (削除) に渡す。
pub fn mark_block(xml: &str, mode: Mode, ids: &mut RevisionIds, carried: &Carried) -> String {
    let deleting = mode == Mode::Delete;
    let mut out = String::with_capacity(xml.len() + 256);
    let mut at = 0usize;
    // 新の側で既に挿入になっている範囲の終わり。二重には包まない。
    let mut inserted_until = 0usize;
    // 閉じタグも落とす要素の、閉じタグの開始位置。
    let mut dropped_closes: Vec<usize> = Vec::new();

    while let Some(tag) = tags_from(xml, at).next() {
        out.push_str(&xml[at..tag.start]);
        let raw = &xml[tag.start..tag.end];
        at = tag.end;
        if tag.kind == TagKind::Close {
            match dropped_closes.last() {
                Some(&start) if start == tag.start => {
                    dropped_closes.pop();
                }
                _ => out.push_str(raw),
            }
            continue;
        }
        let end = element_end(xml, &tag);
        match tag.name {
            "w:p" => {
                let (open, close) = open_and_close(raw);
                out.push_str(&open);
                let props = tags_from(xml, at)
                    .next()
                    .filter(|next| tag.kind == TagKind::Open && next.name == "w:pPr");
                let props = props.map_or("", |next| {
                    at = element_end(xml, &next);
                    &xml[next.start..at]
                });
                out.push_str(&mark_paragraph_props(props, mode, ids));
                if tag.kind == TagKind::Empty {
                    out.push_str(&close);
                }
            }
            "w:r" => {
                at = end;
                let run = &xml[tag.start..end];
                if !deleting {
                    if tag.start < inserted_until {
                        out.push_str(run);
                    } else {
                        out.push_str(&ids.wrap(mode, run));
                    }
                } else if let Some(run) = deleted_run(run, carried) {
                    out.push_str(&ids.wrap(mode, &run));
                }
            }
            // 既に消してある文字。旧の側のものは、比べた本文に入っていない。
            "w:del" | "w:moveFrom" => {
                at = end;
                if !deleting {
                    out.push_str(&xml[tag.start..end]);
                }
            }
            "w:ins" | "w:moveTo" if tag.kind == TagKind::Open => {
                if deleting {
                    dropped_closes.push(close_start(xml, end));
                } else {
                    inserted_until = inserted_until.max(end);
                    out.push_str(raw);
                }
            }
            "w:hyperlink" if deleting && !carried.allows(raw) => {
                if tag.kind == TagKind::Open {
                    dropped_closes.push(close_start(xml, end));
                }
            }
            // 番号や名前が新の側と重なるもの、対になる相手を失うもの。
            "w:bookmarkStart"
            | "w:bookmarkEnd"
            | "w:commentRangeStart"
            | "w:commentRangeEnd"
            | "w:moveFromRangeStart"
            | "w:moveFromRangeEnd"
            | "w:moveToRangeStart"
            | "w:moveToRangeEnd"
            | "w:permStart"
            | "w:permEnd"
                if deleting =>
            {
                at = end;
            }
            "w:trPr" | "w:tcPr" | "w:sdtPr" => {
                at = end;
                out.push_str(&xml[tag.start..end]);
            }
            _ => out.push_str(raw),
        }
    }
    out.push_str(&xml[at..]);
    out
}

/// `end` で終わる要素の閉じタグが始まる位置。
fn close_start(xml: &str, end: usize) -> usize {
    xml[..end].rfind("</").unwrap_or(end)
}

/// 削除した run の中身。文字は `w:delText` へ移し、新の側で使えない参照は
/// 落とす。何も残らなければ `None`。
fn deleted_run(run: &str, carried: &Carried) -> Option<String> {
    let (mut out, close) = open_and_close(run);
    let mut kept = false;
    for (tag, xml) in children(run) {
        match tag.name {
            "w:rPr" => {
                out.push_str(xml);
                continue;
            }
            "w:commentReference" => continue,
            "w:footnoteReference" | "w:endnoteReference" => {
                match carried.note_reference(run, &tag) {
                    Some(reference) => out.push_str(&reference),
                    None => continue,
                }
            }
            "w:t" => out.push_str(&renamed(xml, "w:t", "w:delText")),
            "w:instrText" => out.push_str(&renamed(xml, "w:instrText", "w:delInstrText")),
            _ if carried.allows(xml) => out.push_str(&without_references(xml, carried)),
            _ => continue,
        }
        kept = true;
    }
    out.push_str(&close);
    kept.then_some(out)
}

/// 図形の中身から、新の側に相手が無いかもしれないものを除く。
fn without_references<'a>(xml: &'a str, carried: &Carried) -> Cow<'a, str> {
    if !xml.contains("<w:txbxContent") {
        return Cow::Borrowed(xml);
    }
    let mut out = String::with_capacity(xml.len());
    let mut at = 0usize;
    for tag in tags(xml) {
        let kept = match tag.name {
            "w:footnoteReference" | "w:endnoteReference" => carried.note_reference(xml, &tag),
            "w:commentReference" | "w:commentRangeStart" | "w:commentRangeEnd" => None,
            "w:bookmarkStart" | "w:bookmarkEnd" => None,
            _ => continue,
        };
        out.push_str(&xml[at..tag.start]);
        out.push_str(&kept.unwrap_or_default());
        at = tag.end;
    }
    out.push_str(&xml[at..]);
    Cow::Owned(out)
}

/// 残った段落 (`old` はその旧の姿) から消えたテキストボックスを、消した run に
/// する。`gone` は `old` の中での、消えたテキストボックスの中身の位置。
pub fn removed_text_boxes(
    old: &str,
    gone: &[usize],
    ids: &mut RevisionIds,
    carried: &Carried,
) -> String {
    let mut out = String::new();
    for (run_tag, run) in children(old).filter(|(tag, _)| tag.name == "w:r") {
        let mut props = "";
        for (tag, xml) in children(run) {
            if tag.name == "w:rPr" {
                props = xml;
                continue;
            }
            let start = run_tag.start + tag.start;
            let range = start..start + xml.len();
            if !gone.iter().any(|at| range.contains(at)) {
                continue;
            }
            if let Some(run) = deleted_run(&format!("<w:r>{props}{xml}</w:r>"), carried) {
                out.push_str(&ids.wrap(Mode::Delete, &run));
            }
        }
    }
    out
}

fn renamed(xml: &str, from: &str, to: &str) -> String {
    let xml = xml.replacen(&format!("<{from}"), &format!("<{to}"), 1);
    match xml.strip_suffix(&format!("</{from}>")) {
        Some(head) => format!("{head}</{to}>"),
        None => xml,
    }
}

/// 段落の設定に、段落記号の挿入 / 削除を加える。
fn mark_paragraph_props(props: &str, mode: Mode, ids: &mut RevisionIds) -> String {
    let marker = ids.marker(mode);
    let mut before = String::new();
    let mut mark = String::new();
    let mut after = String::new();
    for (tag, xml) in children(props) {
        match tag.name {
            "w:rPr" => {
                for (tag, xml) in children(xml) {
                    match (tag.name, mode) {
                        // 新の側で既に挿入になっている段落は、その印のまま。
                        ("w:ins", Mode::Insert) => return props.to_string(),
                        ("w:ins" | "w:del" | "w:moveFrom" | "w:moveTo", Mode::Delete) => {}
                        _ => mark.push_str(xml),
                    }
                }
            }
            // 節の設定は旧の側のヘッダーやフッターを指す。
            "w:sectPr" if mode == Mode::Delete => {}
            "w:sectPr" | "w:pPrChange" => after.push_str(xml),
            _ => before.push_str(xml),
        }
    }
    format!("<w:pPr>{before}<w:rPr>{marker}{mark}</w:rPr>{after}</w:pPr>")
}

/// 表のすべての行を挿入 / 削除にする。
pub fn mark_table(xml: &str, mode: Mode, ids: &mut RevisionIds, carried: &Carried) -> String {
    let mut out = String::with_capacity(xml.len() + 256);
    let mut at = 0usize;
    for row in rows_of(xml, 0..xml.len()) {
        out.push_str(&xml[at..row.start]);
        out.push_str(&mark_row(&xml[row.clone()], mode, ids, carried));
        at = row.end;
    }
    out.push_str(&xml[at..]);
    out
}

/// `table` の範囲にある表の行を順に返す。入れ子の表の行は、それを含む行の一部。
pub fn rows_of(xml: &str, table: Range<usize>) -> Vec<Range<usize>> {
    outermost(xml, table, "w:tr")
}

/// `row` の範囲にある行のセルを順に返す。
pub fn cells_of(xml: &str, row: Range<usize>) -> Vec<Range<usize>> {
    outermost(xml, row, "w:tc")
}

fn outermost(xml: &str, within: Range<usize>, name: &str) -> Vec<Range<usize>> {
    let mut found = Vec::new();
    let mut at = within.start;
    while let Some(tag) = tags_from(xml, at)
        .next()
        .filter(|tag| tag.start < within.end)
    {
        at = tag.end;
        if tag.name == name && tag.kind != TagKind::Close {
            at = element_end(xml, &tag);
            found.push(tag.start..at);
        }
    }
    found
}

/// 行そのものを挿入 / 削除として印を付ける (`w:trPr` の中に置く)。
///
/// run 側の印だけだと、Word も描く側も「行が増えた / 減った」とは受け取れない。
pub fn mark_row(xml: &str, mode: Mode, ids: &mut RevisionIds, carried: &Carried) -> String {
    let marked = mark_block(xml, mode, ids, carried);
    let marker = ids.marker(mode);
    let (open, close) = open_and_close(&marked);
    let mut exceptions = "";
    let mut props = String::new();
    // 新の側で既に消してある行は、挿入してもその印を残す。
    let mut deleted = "";
    let mut change = "";
    let mut rest = String::new();
    for (tag, xml) in children(&marked) {
        match tag.name {
            "w:tblPrEx" => exceptions = xml,
            // `w:ins` / `w:del` は行の設定の後ろ、`w:trPrChange` の前
            // (ECMA-376 CT_TrPr)。
            "w:trPr" => {
                for (tag, xml) in children(xml) {
                    match tag.name {
                        "w:trPrChange" => change = xml,
                        "w:del" if mode == Mode::Insert => deleted = xml,
                        "w:ins" | "w:del" => {}
                        _ => props.push_str(xml),
                    }
                }
            }
            _ => rest.push_str(xml),
        }
    }
    format!("{open}{exceptions}<w:trPr>{props}{marker}{deleted}{change}</w:trPr>{rest}{close}")
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Insert,
    Delete,
}

impl Mode {
    fn tag(self) -> &'static str {
        match self {
            Mode::Insert => "w:ins",
            Mode::Delete => "w:del",
        }
    }
}

#[cfg(test)]
#[allow(non_snake_case)]
mod tests {
    use super::*;

    fn mark(xml: &str, mode: Mode) -> String {
        mark_block(xml, mode, &mut RevisionIds::default(), &Carried::default())
            .replace(r#" w:author="ellisii" w:date="1970-01-01T00:00:00Z""#, "")
    }

    fn row(xml: &str, mode: Mode) -> String {
        mark_row(xml, mode, &mut RevisionIds::default(), &Carried::default())
            .replace(r#" w:author="ellisii" w:date="1970-01-01T00:00:00Z""#, "")
    }

    #[test]
    fn 挿入は_run_と段落記号に付く() {
        assert_eq!(
            mark("<w:p><w:r><w:t>あ</w:t></w:r></w:p>", Mode::Insert),
            r#"<w:p><w:pPr><w:rPr><w:ins w:id="1"/></w:rPr></w:pPr><w:ins w:id="2"><w:r><w:t>あ</w:t></w:r></w:ins></w:p>"#
        );
    }

    #[test]
    fn 削除した文字は_delText_へ移り_空白の指定は残る() {
        assert_eq!(
            mark(
                r#"<w:p><w:r><w:t xml:space="preserve"> あ</w:t><w:instrText>PAGE</w:instrText></w:r></w:p>"#,
                Mode::Delete
            ),
            r#"<w:p><w:pPr><w:rPr><w:del w:id="1"/></w:rPr></w:pPr><w:del w:id="2"><w:r><w:delText xml:space="preserve"> あ</w:delText><w:delInstrText>PAGE</w:delInstrText></w:r></w:del></w:p>"#
        );
    }

    #[test]
    fn 段落記号の印は書式の先頭_節の設定の前に入る() {
        assert_eq!(
            mark(
                r#"<w:p><w:pPr><w:jc/><w:rPr><w:b/></w:rPr><w:sectPr/></w:pPr></w:p>"#,
                Mode::Insert
            ),
            r#"<w:p><w:pPr><w:jc/><w:rPr><w:ins w:id="1"/><w:b/></w:rPr><w:sectPr/></w:pPr></w:p>"#
        );
        // 中身の無い段落にも付く。節の設定は旧の側から持ち込まない。
        assert_eq!(
            mark(
                r#"<w:p w:x="1"/><w:p><w:pPr><w:sectPr/></w:pPr></w:p>"#,
                Mode::Delete
            ),
            concat!(
                r#"<w:p w:x="1"><w:pPr><w:rPr><w:del w:id="1"/></w:rPr></w:pPr></w:p>"#,
                r#"<w:p><w:pPr><w:rPr><w:del w:id="2"/></w:rPr></w:pPr></w:p>"#
            )
        );
    }

    #[test]
    fn 元からある変更履歴を二重に包まない() {
        let tracked = "<w:p><w:ins><w:r><w:t>a</w:t></w:r></w:ins><w:del><w:r><w:delText>b</w:delText></w:r></w:del></w:p>";
        assert_eq!(
            mark(tracked, Mode::Insert),
            r#"<w:p><w:pPr><w:rPr><w:ins w:id="1"/></w:rPr></w:pPr><w:ins><w:r><w:t>a</w:t></w:r></w:ins><w:del><w:r><w:delText>b</w:delText></w:r></w:del></w:p>"#
        );
        // 旧の側は、変更履歴を反映した後の本文が消える。
        assert_eq!(
            mark(tracked, Mode::Delete),
            r#"<w:p><w:pPr><w:rPr><w:del w:id="1"/></w:rPr></w:pPr><w:del w:id="2"><w:r><w:delText>a</w:delText></w:r></w:del></w:p>"#
        );
    }

    #[test]
    fn 新の側に無い参照は持ち込まない() {
        let xml = concat!(
            r#"<w:p><w:bookmarkStart w:id="0"/><w:hyperlink r:id="rId1"><w:r><w:t>a</w:t></w:r></w:hyperlink>"#,
            r#"<w:r><w:drawing><a:blip r:embed="rId2"/></w:drawing></w:r>"#,
            r#"<w:r><w:footnoteReference w:id="2"/></w:r></w:p>"#
        );
        let out = mark(xml, Mode::Delete);
        for gone in ["bookmark", "hyperlink", "drawing", "footnote"] {
            assert!(!out.contains(gone), "{gone}: {out}");
        }
        assert!(out.contains("<w:delText>a</w:delText>"), "{out}");

        let carried = Carried {
            relationships: ["rId1", "rId2"].map(String::from).into(),
            same_notes: true,
            ..Carried::default()
        };
        let out = mark_block(xml, Mode::Delete, &mut RevisionIds::default(), &carried);
        for kept in ["</w:hyperlink>", "rId2", "footnoteReference"] {
            assert!(out.contains(kept), "{kept}: {out}");
        }
    }

    #[test]
    fn 消してある行を挿入しても_消した印は残る() {
        let xml = r#"<w:tr><w:trPr><w:del w:id="9"/></w:trPr><w:tc/></w:tr>"#;
        assert_eq!(
            row(xml, Mode::Insert),
            r#"<w:tr><w:trPr><w:ins w:id="1"/><w:del w:id="9"/></w:trPr><w:tc/></w:tr>"#
        );
        assert_eq!(
            row(xml, Mode::Delete),
            r#"<w:tr><w:trPr><w:del w:id="1"/></w:trPr><w:tc/></w:tr>"#
        );
    }

    #[test]
    fn 行の印は_trPr_の設定の後ろに入る() {
        assert_eq!(
            row(
                r#"<w:tr w:x="1"><w:tc><w:tcPr/></w:tc></w:tr>"#,
                Mode::Insert
            ),
            r#"<w:tr w:x="1"><w:trPr><w:ins w:id="1"/></w:trPr><w:tc><w:tcPr/></w:tc></w:tr>"#
        );
        assert_eq!(
            row(
                "<w:tr><w:tblPrEx/><w:trPr><w:trHeight/><w:trPrChange/></w:trPr><w:tc/></w:tr>",
                Mode::Delete
            ),
            r#"<w:tr><w:tblPrEx/><w:trPr><w:trHeight/><w:del w:id="1"/><w:trPrChange/></w:trPr><w:tc/></w:tr>"#
        );
    }

    #[test]
    fn 表の直下の行だけを切り出す() {
        let xml =
            "<w:tbl><w:tblPr/><w:tr><w:tc><w:tbl><w:tr/></w:tbl></w:tc></w:tr><w:tr/></w:tbl>";
        let rows: Vec<_> = rows_of(xml, 0..xml.len())
            .into_iter()
            .map(|row| &xml[row])
            .collect();
        assert_eq!(
            rows,
            [
                "<w:tr><w:tc><w:tbl><w:tr/></w:tbl></w:tc></w:tr>",
                "<w:tr/>"
            ]
        );
    }
}
