//! 旧の側の XML を受け入れるための、新の側のパーツの手当て。

use crate::markup::{attribute, element_end, tags, Tag, TagKind};
use crate::story::NoteKind;

const RELATIONSHIP_TYPES: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
const CONTENT_TYPES: &str = "application/vnd.openxmlformats-officedocument.wordprocessingml";

fn root(xml: &str) -> Option<Tag<'_>> {
    tags(xml).next()
}

/// `xml` のルートが宣言していない接頭辞のうち、使われているものを、旧の側の
/// ルート `old` の宣言で補う。旧で読み飛ばしてよかったものは、新でもそうする。
pub(crate) fn with_namespaces(xml: String, old: &str) -> String {
    let (Some(new_root), Some(old_root)) = (root(&xml), root(old)) else {
        return xml;
    };
    let old_head = &old[old_root.start..old_root.end];
    let ignorable = |xml: &str, tag: &Tag<'_>| -> Vec<String> {
        let value = attribute(xml, tag, "mc:Ignorable").unwrap_or_default();
        value.split_whitespace().map(String::from).collect()
    };
    let (old_ignorable, mut new_ignorable) =
        (ignorable(old, &old_root), ignorable(&xml, &new_root));
    let had_ignorable = attribute(&xml, &new_root, "mc:Ignorable").map(String::from);

    let mut added = String::new();
    let mut declare = |prefix: &str| {
        let name = format!("xmlns:{prefix}");
        if attribute(&xml, &new_root, &name).is_none() {
            if let Some(uri) = attribute(old, &old_root, &name) {
                added.push_str(&format!(r#" {name}="{uri}""#));
                return true;
            }
        }
        false
    };
    let mut skips = false;
    for piece in old_head.split("xmlns:").skip(1) {
        let prefix = piece.split(['=', ' ']).next().unwrap_or_default();
        let used = [format!("<{prefix}:"), format!(" {prefix}:")];
        if used.iter().any(|used| xml.contains(used))
            && declare(prefix)
            && old_ignorable.iter().any(|old| old == prefix)
        {
            new_ignorable.push(prefix.to_string());
            skips = true;
        }
    }
    if skips {
        declare("mc");
    }
    if added.is_empty() {
        return xml;
    }
    let mut head = xml[new_root.start..new_root.end].to_string();
    let value = new_ignorable.join(" ");
    match had_ignorable.filter(|_| skips) {
        Some(old) => {
            for quote in ['"', '\''] {
                head = head.replacen(
                    &format!("{quote}{old}{quote}"),
                    &format!("{quote}{value}{quote}"),
                    1,
                );
            }
        }
        None if skips => added.push_str(&format!(r#" mc:Ignorable="{value}""#)),
        None => {}
    }
    let at = 1 + new_root.name.len();
    format!(
        "{}{}{added}{}{}",
        &xml[..new_root.start],
        &head[..at],
        &head[at..],
        &xml[new_root.end..]
    )
}

/// 旧の脚注のパーツから、区切り線だけを残したもの。脚注を持たない新の側に置く。
pub(crate) fn empty_notes(old: &str, kind: NoteKind) -> Option<String> {
    let root = root(old).filter(|tag| tag.kind == TagKind::Open)?;
    let mut out = old[..root.end].to_string();
    for tag in tags(old).filter(|tag| tag.name == kind.element() && tag.kind == TagKind::Open) {
        if attribute(old, &tag, "w:type").is_some_and(|kind| kind != "normal") {
            out.push_str(&old[tag.start..element_end(old, &tag)]);
        }
    }
    out.push_str(&format!("</{}>", root.name));
    Some(out)
}

/// `[Content_Types].xml` に脚注のパーツを足す。
pub(crate) fn declare_part(types: &str, kind: NoteKind) -> Option<String> {
    let name = kind.part();
    let content = format!(
        "{CONTENT_TYPES}.{}s+xml",
        kind.element().strip_prefix("w:")?
    );
    append(
        types,
        "Override",
        &format!(r#"PartName="/{name}" ContentType="{content}""#),
    )
}

/// 本文の関係に脚注のパーツを足す。
pub(crate) fn relate_part(relationships: &str, kind: NoteKind) -> Option<String> {
    let name = kind.element().strip_prefix("w:")?;
    let id = (1..)
        .map(|n| format!("rIdNotes{n}"))
        .find(|id| !relationships.contains(&format!("{id}\"")))?;
    append(
        relationships,
        "Relationship",
        &format!(r#"Id="{id}" Type="{RELATIONSHIP_TYPES}/{name}s" Target="{name}s.xml""#),
    )
}

/// ルートの末尾に、ルートと同じ接頭辞の空要素を足す。
fn append(xml: &str, name: &str, attributes: &str) -> Option<String> {
    let root = root(xml)?;
    let prefix = root.name.rfind(':').map_or("", |at| &root.name[..=at]);
    let element = format!("<{prefix}{name} {attributes}/>");
    Some(match root.kind {
        TagKind::Empty => format!(
            "{}>{element}</{}>",
            xml[..root.end - 2].trim_end(),
            root.name
        ),
        _ => {
            let end = xml.rfind("</")?;
            format!("{}{element}{}", &xml[..end], &xml[end..])
        }
    })
}
