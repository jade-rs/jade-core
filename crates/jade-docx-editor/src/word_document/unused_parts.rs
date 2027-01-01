//! What an edit took out of the text also leaves the saved file.
//!
//! Undo needs a deleted picture, embedded file, link target or header, so the
//! live document keeps its relationship and part. The file does not: whoever
//! receives it could still take them out of the package. Word writes only what
//! the document uses, and so does an export, with one difference: what nothing
//! used when the file was opened was not put there by an edit, and stays.

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};

use jade_docx_reader::OpenXmlPackage;
use quick_xml::events::Event;
use rustc_hash::FxHashSet;

/// The relationships a part names by id, by the last segment of their type.
/// Others (styles, comments, settings, custom XML data) are used without being
/// named.
const NAMED: &[&str] = &[
    "aFChunk",
    "audio",
    "chart",
    "chartEx",
    "diagramColors",
    "diagramData",
    "diagramDrawing",
    "diagramLayout",
    "diagramQuickStyle",
    "footer",
    "header",
    "hyperlink",
    "image",
    "ink",
    "media",
    "oleObject",
    "package",
    "video",
];

/// Takes the relationships that an edit left unused out of `overrides`, and
/// returns the parts that nothing points at any more.
pub(super) fn drop_unused(
    package: &OpenXmlPackage,
    overrides: &mut HashMap<String, Vec<u8>>,
    removed: &HashSet<String>,
) -> HashSet<String> {
    let mut sources: Vec<String> = overrides
        .keys()
        .filter_map(|path| source_of(path).or_else(|| Some(path.clone())))
        .filter(|path| is_story(path) && !removed.contains(path))
        .collect();
    sources.sort();
    sources.dedup();

    let mut candidates = Vec::new();
    for source in sources {
        let rels_path = jade_opc::rels_part_name(&source);
        let (Some(rels), Some(content)) = (
            bytes(package, overrides, &rels_path),
            bytes(package, overrides, &source),
        ) else {
            continue;
        };
        if names_every_relationship(content, rels) {
            continue;
        }
        let (Ok(rels), Ok(content)) = (std::str::from_utf8(rels), std::str::from_utf8(content))
        else {
            continue;
        };
        let rels = rels.to_string();
        let relationships = relationships(package, &rels);
        let ids: HashSet<&str> = relationships
            .iter()
            .filter(|relationship| NAMED.contains(&relationship.kind.as_str()))
            .map(|relationship| relationship.id.as_str())
            .collect();
        let mut used = named_ids(content, &ids);
        used.extend(diagram_drawings(&relationships, &source, &used, |path| {
            text(package, overrides, path)
        }));
        if ids.is_subset(&used) {
            continue;
        }
        let original = original_text(package, &source);
        let original_rels = original_text(package, &rels_path);
        let mut used_when_opened = named_ids(original.as_deref().unwrap_or_default(), &ids);
        used_when_opened.extend(diagram_drawings(
            &relationships,
            &source,
            &used_when_opened,
            |path| original_text(package, path),
        ));
        let there_when_opened = named_ids(original_rels.as_deref().unwrap_or_default(), &ids);
        let unused: Vec<_> = relationships
            .iter()
            .filter(|relationship| {
                let id = relationship.id.as_str();
                let unused_when_opened =
                    there_when_opened.contains(id) && !used_when_opened.contains(id);
                ids.contains(id) && !used.contains(id) && !unused_when_opened
            })
            .collect();
        if unused.is_empty() {
            continue;
        }
        let mut kept = rels;
        for relationship in unused {
            if let Some(range) = declaration(&kept, &relationship.id) {
                kept.replace_range(range, "");
                candidates.extend(relationship.part(&source));
            }
        }
        overrides.insert(rels_path, kept.into_bytes());
    }
    unreachable_parts(package, overrides, removed, candidates)
}

/// Whether `content` plainly names every relationship in `rels` that has to be
/// named, which leaves nothing to drop. Nearly every export asks this of a long
/// part, so it reads neither file as XML: `false` also stands for what it cannot
/// tell, and the full check follows.
fn names_every_relationship(content: &[u8], rels: &[u8]) -> bool {
    let Some(mut unseen) = plain_named_ids(rels) else {
        return false;
    };
    let Some(&first) = unseen.iter().next() else {
        return true;
    };
    // One search for what all the ids start with (`"rId`) finds each.
    let shared = unseen.iter().fold(first.len(), |shared, id| {
        let same = id.iter().zip(first).take_while(|(a, b)| a == b).count();
        shared.min(same)
    });
    let start = [b"\"", &first[..shared]].concat();
    for at in memchr::memmem::find_iter(content, &start) {
        let value = &content[at + 1..];
        let Some(end) = value[shared..].iter().position(|&byte| byte == b'"') else {
            return false;
        };
        if unseen.remove(&value[..shared + end]) && unseen.is_empty() {
            return true;
        }
    }
    false
}

/// The ids of the [`NAMED`] relationships in `rels`, or none if it has anything
/// but tags with the attributes of a relationship in double quotes.
fn plain_named_ids(rels: &[u8]) -> Option<FxHashSet<&[u8]>> {
    let mut ids = FxHashSet::default();
    let (mut id, mut is_named): (Option<&[u8]>, _) = (None, false);
    let mut quotes = memchr::memchr_iter(b'"', rels);
    let mut after = 0;
    while let Some(open) = quotes.next() {
        let value = &rels[open + 1..quotes.next()?];
        let mut name = &rels[after..open];
        after = open + value.len() + 2;
        if let Some(tag) = memchr::memrchr(b'<', name) {
            if name.contains(&b'\'') {
                return None;
            }
            ids.extend(id.take().filter(|_| is_named));
            is_named = false;
            name = &name[tag + name[tag..].iter().position(|&byte| byte == b' ')?..];
        }
        match name {
            b" Id=" if !value.contains(&b'&') => id = Some(value),
            b" Type=" if !value.contains(&b'&') => {
                let kind = memchr::memrchr(b'/', value).map_or(value, |at| &value[at + 1..]);
                is_named = NAMED.iter().any(|named| named.as_bytes() == kind);
            }
            b" Target=" | b" TargetMode=" | b" xmlns=" | b" version=" | b" encoding="
            | b" standalone=" => {}
            _ => return None,
        }
    }
    ids.extend(id.filter(|_| is_named));
    (!rels[after..].contains(&b'\'')).then_some(ids)
}

/// The drawings of the diagrams whose data is `used`. A story has the
/// relationship to one, and only the data of the diagram names it.
fn diagram_drawings<'a, 'b>(
    relationships: &'a [Named],
    source: &str,
    used: &HashSet<&str>,
    read: impl Fn(&str) -> Option<Cow<'b, str>>,
) -> Vec<&'a str> {
    let of_kind = |kind: &'static str| {
        relationships
            .iter()
            .filter(move |relationship| relationship.kind == kind)
    };
    let data: Vec<_> = of_kind("diagramData")
        .filter(|data| used.contains(data.id.as_str()))
        .filter_map(|data| read(&data.part(source)?))
        .collect();
    of_kind("diagramDrawing")
        .map(|drawing| drawing.id.as_str())
        .filter(|id| {
            data.iter()
                .any(|data| !named_ids(data, &[*id].into()).is_empty())
        })
        .collect()
}

/// The `candidates` no relationship points at, and the parts only they use, as
/// the package names them.
fn unreachable_parts(
    package: &OpenXmlPackage,
    overrides: &mut HashMap<String, Vec<u8>>,
    removed: &HashSet<String>,
    mut candidates: Vec<String>,
) -> HashSet<String> {
    let mut gone = HashSet::new();
    if candidates.is_empty() {
        return gone;
    }
    let mut targets: HashMap<String, Vec<String>> = HashMap::new();
    let rels_paths: HashSet<String> = package
        .files
        .keys()
        .chain(overrides.keys())
        .filter(|path| path.to_ascii_lowercase().ends_with(".rels") && !removed.contains(*path))
        .cloned()
        .collect();
    for path in rels_paths {
        let source = part_key(&source_of(&path).unwrap_or_default());
        // What an unread one (in UTF-16, cut off or with a namespace prefix,
        // say) points at may be any of them.
        let rels = text(package, overrides, &path);
        let Some(relationships) = rels.and_then(|rels| all_relationships(package, &rels)) else {
            return gone;
        };
        let parts = relationships
            .iter()
            .filter_map(|relationship| relationship.part(&source));
        let parts: Vec<_> = parts.collect();
        targets.entry(source).or_default().extend(parts);
    }
    // The names are [`part_key`] until here.
    while let Some(part) = candidates.pop() {
        if gone.contains(&part) || targets.values().flatten().any(|target| *target == part) {
            continue;
        }
        candidates.extend(targets.remove(&part).unwrap_or_default());
        gone.insert(jade_opc::rels_part_name(&part));
        gone.insert(part);
    }
    drop_content_types(package, overrides, &gone);
    package
        .files
        .keys()
        .chain(overrides.keys())
        .filter(|path| gone.contains(&part_key(path)))
        .cloned()
        .collect()
}

fn drop_content_types(
    package: &OpenXmlPackage,
    overrides: &mut HashMap<String, Vec<u8>>,
    gone: &HashSet<String>,
) {
    const PATH: &str = "[Content_Types].xml";
    let Some(mut types) = text(package, overrides, PATH).map(Cow::into_owned) else {
        return;
    };
    let declared: Vec<String> = types
        .split(['"', '\''])
        .filter(|value| {
            value
                .strip_prefix('/')
                .is_some_and(|part| gone.contains(&part_key(part)))
        })
        .map(str::to_string)
        .collect();
    for part in &declared {
        while let Some(range) = declaration(&types, part) {
            types.replace_range(range, "");
        }
    }
    if !declared.is_empty() {
        overrides.insert(PATH.to_string(), types.into_bytes());
    }
}

struct Named {
    id: String,
    /// The last segment of the relationship type.
    kind: String,
    target: String,
    is_external: bool,
}

impl Named {
    /// The part of this package it points at from `source`, [`part_key`].
    fn part(&self, source: &str) -> Option<String> {
        (!self.is_external).then(|| {
            part_key(&super::WordDocument::resolve_target_path(
                source,
                &self.target.replace('\\', "/"),
            ))
        })
    }
}

/// The relationships in `rels`, if the reader takes every one written there.
fn all_relationships(package: &OpenXmlPackage, rels: &str) -> Option<Vec<Named>> {
    let read = relationships(package, rels);
    (written_relationships(rels)? == read.len()).then_some(read)
}

/// How many relationships `rels` has under any namespace prefix, or none if it
/// is not whole.
fn written_relationships(rels: &str) -> Option<usize> {
    let mut reader = quick_xml::Reader::from_str(rels);
    let (mut count, mut depth, mut elements) = (0, 0_usize, 0);
    loop {
        let element = match reader.read_event().ok()? {
            Event::Start(element) => {
                depth += 1;
                element
            }
            Event::Empty(element) => element,
            Event::End(_) => {
                depth = depth.checked_sub(1)?;
                continue;
            }
            Event::Eof => return (depth == 0 && elements > 0).then_some(count),
            _ => continue,
        };
        elements += 1;
        count += usize::from(element.local_name().as_ref() == b"Relationship");
    }
}

fn relationships(package: &OpenXmlPackage, rels: &str) -> Vec<Named> {
    package
        .parse_relationships(rels.as_bytes())
        .unwrap_or_default()
        .into_iter()
        .map(|relationship| Named {
            kind: relationship
                .r#type
                .rsplit('/')
                .next()
                .unwrap_or_default()
                .to_string(),
            is_external: relationship
                .target_mode
                .is_some_and(|mode| mode.eq_ignore_ascii_case("external")),
            id: relationship.id,
            target: relationship.target,
        })
        .collect()
}

/// Whether `path` is a part whose text can be edited. What a chart or another
/// embedded object uses is its own matter.
fn is_story(path: &str) -> bool {
    let name = path.strip_suffix(".xml").unwrap_or_default();
    [
        "document",
        "header",
        "footer",
        "footnotes",
        "endnotes",
        "comments",
    ]
    .iter()
    .any(|story| {
        name.rsplit('/')
            .next()
            .and_then(|name| name.strip_prefix(story))
            .is_some_and(|rest| rest.bytes().all(|byte| byte.is_ascii_digit()))
    })
}

/// The part whose relationships `path` holds.
fn source_of(path: &str) -> Option<String> {
    let (directory, name) = path.rsplit_once("_rels/")?;
    let stem = name.len().checked_sub(".rels".len())?;
    (name.get(stem..)?.eq_ignore_ascii_case(".rels"))
        .then(|| format!("{directory}{}", &name[..stem]))
}

/// Those of `ids` that an attribute of `xml` has as its value, found in one pass
/// however many there are.
fn named_ids<'a>(xml: &'a str, ids: &HashSet<&str>) -> HashSet<&'a str> {
    let mut named = HashSet::new();
    let longest = ids.iter().map(|id| id.len()).max().unwrap_or(0);
    for quote in ['"', '\''] {
        let mut value_start = None;
        for (at, _) in xml.match_indices(quote) {
            let value = value_start.map(|start| &xml[start..at]);
            named.extend(value.filter(|value| value.len() <= longest && ids.contains(value)));
            value_start = Some(at + 1);
        }
    }
    named
}

/// The empty element of `xml` with an attribute of the value `value`.
fn declaration(xml: &str, value: &str) -> Option<std::ops::Range<usize>> {
    let at = [format!("\"{value}\""), format!("'{value}'")]
        .iter()
        .find_map(|quoted| xml.find(quoted.as_str()))?;
    let start = xml[..at].rfind('<')?;
    let end = at + xml[at..].find('>')? + 1;
    xml[..end].ends_with("/>").then_some(start..end)
}

/// The one spelling of `path` to compare it by. A relationship, a content type
/// and the package itself may each write a name with `%E3%82%B0` or the
/// characters, in another case, or with a backslash.
fn part_key(path: &str) -> String {
    let mut bytes = Vec::with_capacity(path.len());
    let mut rest = path.as_bytes();
    while let Some((&first, after)) = rest.split_first() {
        let code = (first == b'%')
            .then(|| std::str::from_utf8(after.get(..2)?).ok())
            .flatten()
            .filter(|code| code.bytes().all(|byte| byte.is_ascii_hexdigit()))
            .and_then(|code| u8::from_str_radix(code, 16).ok());
        bytes.push(code.unwrap_or(first));
        rest = if code.is_some() { &after[2..] } else { after };
    }
    String::from_utf8(bytes)
        .unwrap_or_else(|_| path.to_string())
        .replace('\\', "/")
        .to_lowercase()
}

fn text<'a>(
    package: &'a OpenXmlPackage,
    overrides: &'a HashMap<String, Vec<u8>>,
    path: &str,
) -> Option<Cow<'a, str>> {
    let bytes = bytes(package, overrides, path)?;
    std::str::from_utf8(bytes).ok().map(Cow::Borrowed)
}

fn bytes<'a>(
    package: &'a OpenXmlPackage,
    overrides: &'a HashMap<String, Vec<u8>>,
    path: &str,
) -> Option<&'a [u8]> {
    overrides
        .get(path)
        .or_else(|| package.files.get(path))
        .or_else(|| named_otherwise(overrides, path))
        .or_else(|| named_otherwise(&package.files, path))
        .map(Vec::as_slice)
}

fn original_text<'a>(package: &'a OpenXmlPackage, path: &str) -> Option<Cow<'a, str>> {
    let files = &package.files;
    let bytes = files.get(path).or_else(|| named_otherwise(files, path))?;
    std::str::from_utf8(bytes).ok().map(Cow::Borrowed)
}

/// The file whose [`part_key`] name is `path`.
fn named_otherwise<'a>(files: &'a HashMap<String, Vec<u8>>, path: &str) -> Option<&'a Vec<u8>> {
    files
        .iter()
        .find(|(name, _)| part_key(name) == path)
        .map(|(_, bytes)| bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn package<const N: usize>(files: [(&str, String); N]) -> OpenXmlPackage {
        let files = files.map(|(path, content)| (path.to_string(), content.into_bytes()));
        OpenXmlPackage {
            files: std::sync::Arc::new(files.into()),
            relationships: Vec::new(),
            original_size_bytes: None,
        }
    }

    #[test]
    fn a_name_is_the_same_however_it_is_written() {
        assert_eq!(part_key("word/a%20b/%E3%82%B01.xml"), "word/a b/グ1.xml");
        assert_eq!(part_key(r"word\Media/Image1.PNG"), "word/media/image1.png");
        for plain in ["word/グ1.xml", "100%.xml", "a%zz", "a%+1", "a%ff"] {
            assert_eq!(part_key(plain), plain);
        }
    }

    #[test]
    fn relationships_that_cannot_all_be_read_are_not_taken_for_none() {
        let one = r#"Id="a" Type="t/image" Target="a.png"/>"#;
        let count = |rels: &str| {
            let package = package([]);
            all_relationships(&package, rels).map(|read| read.len())
        };
        assert_eq!(
            count(&format!(
                "<Relationships><Relationship {one}</Relationships>"
            )),
            Some(1)
        );
        assert_eq!(count("<Relationships/>"), Some(0));
        for unread in [
            format!("<n:Relationships><n:Relationship {one}</n:Relationships>"),
            format!("<Relationships><Relationship {one}"),
            format!("<Relationships><Relationship {one}<Relationship Id="),
            "<Relationships><Relationship Target=\"a.png\"/></Relationships>".to_string(),
            String::new(),
        ] {
            assert_eq!(count(&unread), None, "{unread}");
        }
    }

    #[test]
    fn a_picture_stays_when_the_other_relationships_cannot_be_read() {
        let named = |prefix: &str| {
            format!(
                r#"<{prefix}Relationships><{prefix}Relationship Id="r1" Type="t/image" Target="media/logo.png"/></{prefix}Relationships>"#
            )
        };
        let dropped = |header_rels: String| {
            let package = package([
                (
                    "word/document.xml",
                    r#"<w:p><a:blip r:embed="r1"/></w:p>"#.to_string(),
                ),
                ("word/_rels/document.xml.rels", named("")),
                ("word/_rels/header1.XML.RELS", header_rels),
                ("word/media/logo.png", String::new()),
            ]);
            let edited = ("word/document.xml".to_string(), b"<w:p/>".to_vec());
            drop_unused(&package, &mut [edited].into(), &HashSet::new())
        };
        assert!(dropped("<Relationships/>".to_string()).contains("word/media/logo.png"));
        assert!(dropped(named("")).is_empty());
        assert!(dropped(named("n:")).is_empty());
    }

    #[test]
    fn an_id_is_named_by_a_whole_attribute_value_in_either_quote() {
        let ids = ["rId1", "rId2", "rId3", "rId10"].into();
        let xml = r#"<a r:id="rId10"/><b it's r:id='rId2' x="1"/>rId3<c v="see rId1"/>"#;

        assert_eq!(named_ids(xml, &ids), ["rId10", "rId2"].into());
    }

    /// The ids `rels` keeps when a document that named each of its
    /// relationships is saved as `content`.
    fn kept_ids(rels: &str, content: &str) -> Vec<String> {
        let ids: Vec<_> = relationships(&package([]), rels)
            .into_iter()
            .map(|relationship| relationship.id)
            .collect();
        let named: String = ids.iter().map(|id| format!("<a r:id='{id}'/>")).collect();
        let package = package([
            ("word/document.xml", named),
            ("word/_rels/document.xml.rels", rels.to_string()),
        ]);
        let edited = ("word/document.xml".to_string(), content.as_bytes().to_vec());
        let mut overrides = [edited].into();
        drop_unused(&package, &mut overrides, &HashSet::new());
        let written = text(&package, &overrides, "word/_rels/document.xml.rels").unwrap();
        relationships(&package, &written)
            .into_iter()
            .map(|relationship| relationship.id)
            .collect()
    }

    fn links(ids: &[&str]) -> String {
        let links: String = (ids.iter())
            .map(|id| format!(r#"<Relationship Id="{id}" Type="t/hyperlink" Target="u"/>"#))
            .collect();
        format!(r#"<Relationships xmlns="n">{links}</Relationships>"#)
    }

    #[test]
    fn a_saved_document_keeps_the_links_its_text_has() {
        let rels = links(&["rId1", "rId12", "rId2"]);
        for (content, kept) in [
            // All of them, in any order and in either quote.
            (
                r#"<a r:id="rId12"/><a r:id="rId2"/><a r:id="rId1"/>"#,
                vec!["rId1", "rId12", "rId2"],
            ),
            (
                r#"<a r:id="rId12"/><a r:id='rId2'/><a r:id="rId1"/>"#,
                vec!["rId1", "rId12", "rId2"],
            ),
            // One that only begins another, or is in the text, is not there.
            (
                r#"<a r:id="rId12"/><a r:id="rId2"/>"#,
                vec!["rId12", "rId2"],
            ),
            (r#"<a r:id="rId12"/>"rId1, rId2"#, vec!["rId12"]),
            (r#"<w:p/>"#, vec![]),
        ] {
            assert_eq!(kept_ids(&rels, content), kept, "{content}");
        }
    }

    #[test]
    fn a_relationship_is_read_however_its_file_writes_it() {
        let (named, unnamed) = (r#"<a r:id="a"/>"#, "<w:p/>");
        for link in [
            r#"<Relationship Id="a" Type="t/hyperlink" Target="u" TargetMode="External"/>"#,
            r#"<Relationship Target="u" Type="t/hyperlink" Id="a"></Relationship>"#,
            r#"<Relationship Target="it's" Type="t/hyperlink" Id="a"/>"#,
            r#"<Relationship Id='a' Type='t/hyperlink' Target='u'/>"#,
            "<Relationship\n  Id=\"a\"\n  Type=\"t/hyperlink\" Target=\"u\"/>",
            r#"<Relationship Id="&#97;" Type="t/hyperlink" Target="u"/>"#,
        ] {
            // What the text does not name by id stays.
            let style = r#"<Relationship Id="s" Type="t/styles" Target="s.xml"/>"#;
            for rels in [format!("{style}{link}"), format!("{link}{style}")] {
                let rels = format!("<Relationships>{rels}</Relationships>");
                let mut kept = kept_ids(&rels, named);
                kept.sort();
                assert_eq!(kept, ["a", "s"], "{rels}");
                // Only a tag of its own with a plain id is taken out.
                if link.ends_with("/>") && !link.contains("&#97;") {
                    assert_eq!(kept_ids(&rels, unnamed), ["s"], "{rels}");
                }
            }
        }
    }

    #[test]
    fn a_long_document_that_names_every_link_is_not_read_as_xml() {
        let ids: Vec<_> = (0..40).map(|n| format!("rId{n}")).collect();
        let rels = links(&ids.iter().map(String::as_str).collect::<Vec<_>>());
        let content: String = ids
            .iter()
            .map(|id| format!(r#"<a r:id="{id}"/>"#))
            .collect();
        assert!(names_every_relationship(
            content.as_bytes(),
            rels.as_bytes()
        ));
        assert!(names_every_relationship(b"", links(&[]).as_bytes()));
    }
}
