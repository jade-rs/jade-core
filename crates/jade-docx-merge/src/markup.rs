//! `document.xml` を書き換えずに読むための、タグ単位の走査。
//!
//! 合成は元の XML の切り貼りで行う (読んで書き直すと名前空間の前置きや属性の
//! 並びが変わる)。必要なのは「どこからどこまでがどの要素か」だけなので、
//! 位置を返す走査をここにまとめる。

use std::ops::Range;

use quick_xml::escape::unescape;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TagKind {
    Open,
    Close,
    Empty,
}

#[derive(Debug, Clone, Copy)]
pub struct Tag<'a> {
    pub name: &'a str,
    pub kind: TagKind,
    pub start: usize,
    pub end: usize,
}

/// `xml` のタグを順に返す。コメント・CDATA・処理命令は飛ばす。
pub struct Tags<'a> {
    xml: &'a str,
    at: usize,
}

pub fn tags(xml: &str) -> Tags<'_> {
    tags_from(xml, 0)
}

pub fn tags_from(xml: &str, at: usize) -> Tags<'_> {
    Tags { xml, at }
}

impl<'a> Iterator for Tags<'a> {
    type Item = Tag<'a>;

    fn next(&mut self) -> Option<Tag<'a>> {
        loop {
            let start = self.at + self.xml[self.at..].find('<')?;
            let rest = &self.xml[start..];
            let skipped = [("<!--", "-->"), ("<![CDATA[", "]]>"), ("<?", "?>")]
                .into_iter()
                .find(|(open, _)| rest.starts_with(open));
            if let Some((open, close)) = skipped {
                let inner = start + open.len();
                self.at = inner + self.xml[inner..].find(close)? + close.len();
                continue;
            }

            let end = tag_end(self.xml, start)?;
            self.at = end;
            let inner = &self.xml[start + 1..end - 1];
            let (kind, inner) = if let Some(inner) = inner.strip_prefix('/') {
                (TagKind::Close, inner)
            } else if let Some(inner) = inner.strip_suffix('/') {
                (TagKind::Empty, inner)
            } else {
                (TagKind::Open, inner)
            };
            let name = inner
                .split(|ch: char| ch.is_ascii_whitespace())
                .next()
                .unwrap_or_default();
            return Some(Tag {
                name,
                kind,
                start,
                end,
            });
        }
    }
}

/// タグの終わり (`>` の次)。属性値の中の `>` は XML として正しいので飛ばす。
fn tag_end(xml: &str, start: usize) -> Option<usize> {
    let mut quote: Option<u8> = None;
    for (at, &byte) in xml.as_bytes().iter().enumerate().skip(start) {
        match quote {
            Some(open) if byte == open => quote = None,
            Some(_) => {}
            None if byte == b'>' => return Some(at + 1),
            None if byte == b'"' || byte == b'\'' => quote = Some(byte),
            None => {}
        }
    }
    None
}

/// `tag` が開いた要素の終わり (閉じタグの次)。
pub fn element_end(xml: &str, tag: &Tag<'_>) -> usize {
    if tag.kind != TagKind::Open {
        return tag.end;
    }
    let mut depth = 1usize;
    for inner in tags_from(xml, tag.end) {
        if inner.name != tag.name {
            continue;
        }
        match inner.kind {
            TagKind::Open => depth += 1,
            TagKind::Close => depth -= 1,
            TagKind::Empty => {}
        }
        if depth == 0 {
            return inner.end;
        }
    }
    xml.len()
}

/// `mc:Choice` と同じ中身を、それを読めないアプリのために書き直したものか。
/// `jade-docx-extract` はこれを読まない。
pub fn is_spare_copy(xml: &str, tag: &Tag<'_>) -> bool {
    tag.name == "mc:Fallback" && tag.kind == TagKind::Open && {
        let before = xml[..tag.start].trim_end();
        before.ends_with("</mc:Choice>")
            || before.ends_with("/>")
                && before
                    .rfind('<')
                    .is_some_and(|at| before[at..].starts_with("<mc:Choice"))
    }
}

/// 要素 1 つぶんの XML から、直下の要素を順に返す。
pub fn children(xml: &str) -> impl Iterator<Item = (Tag<'_>, &str)> {
    let mut at = tags(xml)
        .next()
        .filter(|tag| tag.kind == TagKind::Open)
        .map_or(xml.len(), |tag| tag.end);
    std::iter::from_fn(move || {
        let tag = tags_from(xml, at)
            .next()
            .filter(|tag| tag.kind != TagKind::Close)?;
        at = element_end(xml, &tag);
        Some((tag, &xml[tag.start..at]))
    })
}

/// `element` にある要素の、開始タグと閉じタグの間。
pub fn content_of(xml: &str, element: &Range<usize>) -> Range<usize> {
    match tags_from(xml, element.start).next() {
        Some(tag) if tag.kind == TagKind::Open => {
            let close = xml[..element.end].rfind("</").unwrap_or(tag.end);
            tag.end..close.max(tag.end)
        }
        _ => element.end..element.end,
    }
}

/// 要素の開始タグと、閉じタグ。中身の無い `<w:p/>` は開いた形に直す。
pub fn open_and_close(xml: &str) -> (String, String) {
    let Some(tag) = tags(xml).next() else {
        return (String::new(), String::new());
    };
    let open = match tag.kind {
        TagKind::Empty => format!("{}>", xml[..tag.end - 2].trim_end()),
        _ => xml[..tag.end].to_string(),
    };
    (open, format!("</{}>", tag.name))
}

/// 属性の値。
pub fn attribute<'a>(xml: &'a str, tag: &Tag<'_>, name: &str) -> Option<&'a str> {
    let head = &xml[tag.start..tag.end];
    let mut from = 0;
    while let Some(at) = head[from..].find(name).map(|at| from + at) {
        from = at + name.len();
        if !head[..at].ends_with(|ch: char| ch.is_ascii_whitespace()) {
            continue;
        }
        let Some(value) = head[from..].trim_start().strip_prefix('=') else {
            continue;
        };
        let value = value.trim_start();
        let quote = value.chars().next()?;
        return value[1..].split(quote).next();
    }
    None
}

/// 要素の中の文字。実体参照と CDATA を戻す。
pub fn text_of(xml: &str, tag: &Tag<'_>) -> String {
    if tag.kind != TagKind::Open {
        return String::new();
    }
    let end = element_end(xml, tag);
    let inner = &xml[tag.end..end];
    let inner = &inner[..inner.rfind("</").unwrap_or(inner.len())];
    let mut out = String::new();
    let mut rest = inner;
    while let Some(at) = rest.find("<![CDATA[") {
        out.push_str(&unescaped(&rest[..at]));
        rest = &rest[at + "<![CDATA[".len()..];
        let end = rest.find("]]>").unwrap_or(rest.len());
        out.push_str(&rest[..end]);
        rest = rest.get(end + 3..).unwrap_or_default();
    }
    out.push_str(&unescaped(rest));
    if attribute(xml, tag, "xml:space") != Some("preserve") {
        out.retain(|ch| ch != '\r');
    }
    out
}

fn unescaped(text: &str) -> String {
    unescape(text).map_or_else(|_| text.to_string(), |text| text.into_owned())
}

pub fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            _ => out.push(ch),
        }
    }
    out
}

#[cfg(test)]
#[allow(non_snake_case)]
mod tests {
    use super::*;

    #[test]
    fn 属性の中の大なりで切れない() {
        let xml = r#"<a x="1>2"><b/><!-- <c> --></a>"#;
        let names: Vec<_> = tags(xml).map(|tag| (tag.name, tag.kind)).collect();
        assert_eq!(
            names,
            [
                ("a", TagKind::Open),
                ("b", TagKind::Empty),
                ("a", TagKind::Close)
            ]
        );
    }

    #[test]
    fn 直下の要素だけを返す() {
        let xml = "<w:tr><w:trPr><w:x/></w:trPr><w:tc><w:tr/></w:tc></w:tr>";
        let names: Vec<_> = children(xml).map(|(tag, _)| tag.name).collect();
        assert_eq!(names, ["w:trPr", "w:tc"]);
        assert_eq!(children("<w:tr/>").count(), 0);
    }

    #[test]
    fn 属性は名前全体で引く() {
        let xml = r#"<w:p w14:id="1" id = '2'>"#;
        let tag = tags(xml).next().unwrap();
        assert_eq!(attribute(xml, &tag, "id"), Some("2"));
        assert_eq!(attribute(xml, &tag, "w14:id"), Some("1"));
        assert_eq!(attribute(xml, &tag, "x"), None);
    }
}
