//! Resolve Office Open XML names before the semantic parser and XML editor
//! consume them. Keep declarations and values intact for unknown extensions.

use std::{borrow::Cow, collections::HashSet, io, ops::Range};

use quick_xml::{
    escape::unescape,
    events::{attributes::Attribute, Event},
    name::{NamespaceResolver, QName, ResolveResult},
    reader::{NsReader, Reader},
};

const WORD: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";

const MARKUP_COMPATIBILITY: &str = "http://schemas.openxmlformats.org/markup-compatibility/2006";

const CANONICAL_NAMESPACES: &[(&str, &str)] = &[
    ("w", WORD),
    ("mc", MARKUP_COMPATIBILITY),
    (
        "wp",
        "http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing",
    ),
    ("a", "http://schemas.openxmlformats.org/drawingml/2006/main"),
    (
        "wps",
        "http://schemas.microsoft.com/office/word/2010/wordprocessingShape",
    ),
    (
        "wpg",
        "http://schemas.microsoft.com/office/word/2010/wordprocessingGroup",
    ),
    (
        "pic",
        "http://schemas.openxmlformats.org/drawingml/2006/picture",
    ),
    (
        "r",
        "http://schemas.openxmlformats.org/officeDocument/2006/relationships",
    ),
];

fn canonical_prefix(uri: &str, include_drawings: bool) -> Option<&'static str> {
    if uri == WORD {
        return Some("w");
    }
    if uri == MARKUP_COMPATIBILITY {
        return Some("mc");
    }
    if !include_drawings {
        return None;
    }
    CANONICAL_NAMESPACES[2..]
        .iter()
        .find_map(|&(prefix, known_uri)| (uri == known_uri).then_some(prefix))
}

type NameChange = (Range<usize>, String);

fn canonical_name(
    xml: &str,
    resolver: &NamespaceResolver,
    name: QName<'_>,
    local: &[u8],
    uri: Option<&str>,
    declarations: &mut HashSet<&'static str>,
    include_drawings: bool,
) -> Result<Option<NameChange>, Error> {
    let Some(prefix) = uri.and_then(|uri| canonical_prefix(uri, include_drawings)) else {
        return Ok(None);
    };
    if name
        .prefix()
        .is_some_and(|p| p.as_ref() == prefix.as_bytes())
    {
        return Ok(None);
    }

    let probe = format!("{prefix}:probe");
    let (binding, _) = resolver.resolve_element(QName(probe.as_bytes()));
    if matches!(binding, ResolveResult::Unknown(_)) {
        declarations.insert(prefix);
    } else if namespace(binding)?.as_deref() != uri {
        return Err(invalid(format!(
            "The reserved prefix {prefix} is bound to another namespace"
        )));
    }

    Ok(Some((
        source_range(xml, name)?,
        format!("{prefix}:{}", std::str::from_utf8(local)?),
    )))
}

type ExpandedName = (Option<String>, Vec<u8>);

/// Checks an attribute that declares no namespace against the ones before it
/// and returns its rename.
fn canonical_attribute(
    xml: &str,
    resolver: &NamespaceResolver,
    attribute: &Attribute<'_>,
    expanded: &mut HashSet<ExpandedName>,
    declarations: &mut HashSet<&'static str>,
    include_drawings: bool,
) -> Result<Option<NameChange>, Error> {
    let (resolved, local) = resolver.resolve_attribute(attribute.key);
    let resolved = namespace(resolved)?;
    if !expanded.insert((
        resolved.as_deref().map(str::to_owned),
        local.as_ref().to_vec(),
    )) {
        return Err(invalid("Duplicate expanded XML attribute name"));
    }
    canonical_name(
        xml,
        resolver,
        attribute.key,
        local.as_ref(),
        resolved.as_deref(),
        declarations,
        include_drawings,
    )
}

/// Drawing prefixes are fixed for this pass. Most tags have only Word
/// names and attributes. Filter on the first byte of an element name and
/// the last prefix byte of an attribute before comparing entire aliases.
struct DrawingAliases<'a> {
    markers: &'a [Vec<u8>],
    starts: [bool; 256],
    ends: [bool; 256],
}

impl<'a> DrawingAliases<'a> {
    fn new(markers: &'a [Vec<u8>]) -> Self {
        let mut aliases = Self {
            markers,
            starts: [false; 256],
            ends: [false; 256],
        };
        for marker in markers {
            aliases.starts[marker[0] as usize] = true;
            // A marker ends with the namespace separator.
            aliases.ends[marker[marker.len().saturating_sub(2)] as usize] = true;
        }
        aliases
    }

    fn used_in(&self, name: &[u8], attributes: &[u8]) -> bool {
        name.first()
            .is_some_and(|&first| self.starts[first as usize])
            && self.markers.iter().any(|alias| name.starts_with(alias))
            || !attributes.is_empty()
                && memchr::memchr_iter(b':', attributes).any(|at| {
                    at > 0
                        && self.ends[attributes[at - 1] as usize]
                        && self
                            .markers
                            .iter()
                            .any(|alias| attributes[..=at].ends_with(alias))
                })
    }
}

/// Collects the renames after the root's start tag when the root holds every
/// namespace declaration. Bindings are then fixed, so only tags that use a
/// DrawingML alias can change and the others need no name resolution. Only a
/// caller that renames drawings finds such aliases.
fn rename_drawing_aliases(
    xml: &str,
    mut reader: Reader<&[u8]>,
    mut resolver: NamespaceResolver,
    root_is_empty: bool,
    aliases: &[Vec<u8>],
    changes: &mut Vec<NameChange>,
    declarations: &mut HashSet<&'static str>,
) -> Result<(), Error> {
    let aliases = DrawingAliases::new(aliases);
    let mut depth = 1usize;
    if root_is_empty {
        depth = 0;
        resolver.pop();
    }
    loop {
        let event = reader.read_event()?;
        let (name, attributes) = match &event {
            Event::Start(element) | Event::Empty(element) => {
                (element.name(), element.attributes_raw())
            }
            Event::End(element) => (element.name(), &[][..]),
            Event::Eof => return Ok(()),
            _ => continue,
        };
        if aliases.used_in(name.as_ref(), attributes) {
            let (resolved, local) = resolver.resolve_element(name);
            let resolved = namespace(resolved)?;
            changes.extend(canonical_name(
                xml,
                &resolver,
                name,
                local.as_ref(),
                resolved.as_deref(),
                declarations,
                true,
            )?);
            if let Event::Start(element) | Event::Empty(element) = &event {
                let mut expanded = HashSet::new();
                for attribute in element.attributes() {
                    changes.extend(canonical_attribute(
                        xml,
                        &resolver,
                        &attribute?,
                        &mut expanded,
                        declarations,
                        true,
                    )?);
                }
            }
        }
        match event {
            Event::Start(_) => depth += 1,
            Event::End(_) => {
                depth = depth.saturating_sub(1);
                // The root's bindings end with it.
                if depth == 0 {
                    resolver.pop();
                }
            }
            _ => {}
        }
    }
}

/// Whether every namespace declaration in `body` binds a canonical namespace
/// to its own prefix or leaves both alone, as pasted content and drawings do.
/// Names there then need renaming only where they use an alias of the root.
/// A default declaration, or a value this cannot compare as written, says no.
fn declares_only_canonical_prefixes(body: &str) -> bool {
    memchr::memmem::find_iter(body.as_bytes(), b"xmlns").all(|at| {
        let Some(declaration) = body[at..].strip_prefix("xmlns:") else {
            return false;
        };
        let Some((prefix, value)) = declaration.split_once('=') else {
            return false;
        };
        let Some(uri) = ['"', '\'']
            .into_iter()
            .find_map(|quote| value.strip_prefix(quote)?.split_once(quote))
            .map(|(uri, _)| uri)
        else {
            return false;
        };
        !uri.contains('&')
            && CANONICAL_NAMESPACES
                .iter()
                .all(|&(canonical, known)| (canonical == prefix) == (known == uri))
    })
}

type Error = Box<dyn std::error::Error>;

fn invalid(message: impl Into<String>) -> Error {
    io::Error::new(io::ErrorKind::InvalidData, message.into()).into()
}

fn namespace(result: ResolveResult<'_>) -> Result<Option<Cow<'_, str>>, Error> {
    match result {
        ResolveResult::Bound(uri) => Ok(Some(unescape(std::str::from_utf8(uri.0)?)?)),
        ResolveResult::Unbound => Ok(None),
        ResolveResult::Unknown(prefix) => Err(invalid(format!(
            "Unbound XML namespace prefix: {}",
            String::from_utf8_lossy(&prefix)
        ))),
    }
}

fn source_range(xml: &str, name: QName<'_>) -> Result<Range<usize>, Error> {
    let start = (name.0.as_ptr() as usize)
        .checked_sub(xml.as_ptr() as usize)
        .ok_or_else(|| invalid("XML name is outside its source"))?;
    let end = start + name.0.len();
    if xml.get(start..end).map(str::as_bytes) != Some(name.0) {
        return Err(invalid("XML name is outside its source"));
    }
    Ok(start..end)
}

/// Canonicalize recognized namespaces for semantic parsing.
/// Non-Word XML parts and ordinary canonical documents remain borrowed.
///
/// Original declarations and QName-valued attributes remain intact. A binding
/// of `w` to a foreign namespace is rejected rather than changing their meaning.
pub fn normalize(xml: &str) -> Result<Cow<'_, str>, Error> {
    normalize_namespaces(xml, true)
}

/// Canonicalize only a part that binds the Word namespace to a prefix other
/// than `w`, for readers that match `w:` names as text. A part that cannot be
/// canonicalized comes back as it is.
pub fn with_word_prefix(xml: &str) -> Cow<'_, str> {
    let aliased = memchr::memmem::find_iter(xml.as_bytes(), WORD).any(|at| {
        let before = &xml.as_bytes()[..at];
        let declares = before.ends_with(b"=\"") || before.ends_with(b"='");
        declares && !before[..at - 2].ends_with(b"xmlns:w")
    });
    if !aliased {
        return Cow::Borrowed(xml);
    }
    normalize(xml).unwrap_or(Cow::Borrowed(xml))
}

/// Preserve DrawingML spellings in the editable tree.
pub(crate) fn normalize_word_only(xml: &str) -> Result<Cow<'_, str>, Error> {
    normalize_namespaces(xml, false)
}

fn normalize_namespaces(xml: &str, include_drawings: bool) -> Result<Cow<'_, str>, Error> {
    let mut reader = NsReader::from_str(xml);
    let mut changes = Vec::new();
    let mut declarations = HashSet::new();
    let mut root_name_end = None;
    let mut drawing_aliases = Vec::<Vec<u8>>::new();
    loop {
        let event = match reader.read_event() {
            Ok(event) => event,
            // Unrelated package parts are not validated by this adapter.
            Err(_) if root_name_end.is_none() => return Ok(Cow::Borrowed(xml)),
            Err(error) => return Err(error.into()),
        };
        let name = match &event {
            Event::Start(element) | Event::Empty(element) => element.name(),
            Event::End(element) => element.name(),
            Event::Eof => break,
            _ => continue,
        };
        let resolver = reader.resolver();
        let (resolved, local) = resolver.resolve_element(name);
        if root_name_end.is_none() && matches!(resolved, ResolveResult::Unknown(_)) {
            return Ok(Cow::Borrowed(xml));
        }
        let resolved = namespace(resolved)?;
        let is_root = root_name_end.is_none();
        if is_root {
            if resolved.as_deref() != Some(WORD) {
                return Ok(Cow::Borrowed(xml));
            }
            root_name_end = Some(source_range(xml, name)?.end);
        }
        changes.extend(canonical_name(
            xml,
            resolver,
            name,
            local.as_ref(),
            resolved.as_deref(),
            &mut declarations,
            include_drawings,
        )?);
        let (Event::Start(element) | Event::Empty(element)) = &event else {
            continue;
        };
        let mut expanded = HashSet::new();
        let mut aliased_namespace = false;
        let mut canonical_binding = false;
        let mut only_explicit_drawing_aliases = true;
        for attribute in element.attributes() {
            let attribute = attribute?;
            if attribute.key.0 == b"xmlns" || attribute.key.0.starts_with(b"xmlns:") {
                let uri = attribute.normalized_value(quick_xml::XmlVersion::Implicit1_0)?;
                if attribute.key.0 == b"xmlns:w" {
                    // Keeping the original declarations also preserves QName
                    // values such as mc:Ignorable. Do not repurpose a foreign w.
                    if uri != WORD {
                        return Err(invalid(
                            "The reserved Word prefix w is bound to another namespace",
                        ));
                    }
                    canonical_binding = true;
                }
                if let Some(prefix) = canonical_prefix(&uri, include_drawings) {
                    let bound_prefix = attribute.key.0.strip_prefix(b"xmlns:");
                    if bound_prefix != Some(prefix.as_bytes()) {
                        aliased_namespace = true;
                        if is_root {
                            if let Some(alias) =
                                bound_prefix.filter(|_| !matches!(prefix, "w" | "mc"))
                            {
                                let mut marker = alias.to_vec();
                                marker.push(b':');
                                drawing_aliases.push(marker);
                            } else {
                                only_explicit_drawing_aliases = false;
                            }
                        }
                    }
                }
                continue;
            }
            changes.extend(canonical_attribute(
                xml,
                resolver,
                &attribute,
                &mut expanded,
                &mut declarations,
                include_drawings,
            )?);
        }
        if is_root {
            // Most Word files declare namespaces once, on the root. Avoid a
            // second tokenization of their potentially very large body.
            let after_root = reader.buffer_position() as usize;
            let body = &xml[after_root..];
            if canonical_binding && memchr::memmem::find(body.as_bytes(), b"xmlns").is_none() {
                if !aliased_namespace {
                    return Ok(Cow::Borrowed(xml));
                }
                // Long documents often hold a handful of drawings. Do not
                // resolve every run and attribute to rename those.
                if only_explicit_drawing_aliases {
                    let root_is_empty = matches!(event, Event::Empty(_));
                    let resolver = resolver.clone();
                    rename_drawing_aliases(
                        xml,
                        Reader::clone(&reader),
                        resolver,
                        root_is_empty,
                        &drawing_aliases,
                        &mut changes,
                        &mut declarations,
                    )?;
                    break;
                }
            } else if canonical_binding
                && only_explicit_drawing_aliases
                && changes.is_empty()
                && !drawing_aliases
                    .iter()
                    .any(|alias| memchr::memmem::find(body.as_bytes(), alias).is_some())
                && declares_only_canonical_prefixes(body)
            {
                return Ok(Cow::Borrowed(xml));
            }
            if !canonical_binding {
                declarations.insert("w");
            }
        }
    }
    if let Some(end) = root_name_end {
        for &(prefix, uri) in CANONICAL_NAMESPACES {
            if declarations.contains(prefix) {
                changes.push((end..end, format!(" xmlns:{prefix}=\"{uri}\"")));
            }
        }
    }
    if changes.is_empty() {
        return Ok(Cow::Borrowed(xml));
    }
    // Attribute edits may have been queued before the root declaration.
    changes.sort_by_key(|(range, _)| range.start);
    let mut normalized = String::with_capacity(xml.len());
    let mut cursor = 0;
    for (range, replacement) in changes {
        normalized.push_str(&xml[cursor..range.start]);
        normalized.push_str(&replacement);
        cursor = range.end;
    }
    normalized.push_str(&xml[cursor..]);
    Ok(Cow::Owned(normalized))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn canonical_document_borrows_original_bytes() {
        let xml = format!(
            r#"<?xml version='1.0'?><w:document xmlns:w='{WORD}' xmlns:x='urn:extension'><w:body><w:p x:keep='yes'/></w:body></w:document>"#
        );
        assert!(matches!(normalize(&xml).unwrap(), Cow::Borrowed(_)));
    }

    #[test]
    fn only_word_names_change_and_original_namespace_aliases_survive() {
        let xml = format!(
            r#"<?xml version='1.0'?><n:document xmlns:n='{WORD}' xmlns:x='urn:extension' x:type='n:custom'><n:body><!-- n:p --><n:p x:keep='n:literal' n:rsidR='0011'><n:r><n:t><![CDATA[n:literal]]></n:t></n:r><x:opaque n:keep='yes' plain='unchanged'/></n:p></n:body></n:document>"#
        );
        let expected = xml
            .replace("<n:", "<w:")
            .replace("</n:", "</w:")
            .replace(" n:rsidR=", " w:rsidR=")
            .replace(" n:keep=", " w:keep=")
            .replace("<w:document", &format!("<w:document xmlns:w=\"{WORD}\""));
        assert_eq!(normalize(&xml).unwrap(), expected);
    }

    #[test]
    fn default_namespace_does_not_apply_to_unprefixed_attributes() {
        let xml = format!(
            r#"<document xmlns='{WORD}' xmlns:n='{WORD}'><body><p><pPr><jc val='left' n:val='right'/></pPr></p></body></document>"#
        );
        let normalized = normalize(&xml).unwrap();
        assert!(normalized.contains("<w:jc val='left' w:val='right'/>"));
    }

    #[test]
    fn foreign_canonical_prefix_is_rejected_instead_of_changing_qname_values() {
        for xml in [
            format!(
                r#"<n:document xmlns:n='{WORD}' xmlns:w='urn:extension' type='w:custom'><n:body/></n:document>"#
            ),
            format!(
                r#"<w:document xmlns:w='{WORD}'><w:body><x:opaque xmlns:x='urn:x' xmlns:w='urn:extension' type='w:custom'/></w:body></w:document>"#
            ),
        ] {
            assert!(normalize(&xml)
                .unwrap_err()
                .to_string()
                .contains("bound to another namespace"));
        }
    }

    #[test]
    fn unrelated_xml_is_byte_identical_even_with_word_descendants() {
        let xml = format!(r#"<custom xmlns:n='{WORD}'><n:p n:val='1'/></custom>"#);
        assert!(matches!(normalize(&xml).unwrap(), Cow::Borrowed(_)));
        assert!(matches!(normalize("contents").unwrap(), Cow::Borrowed(_)));
    }

    #[test]
    fn duplicate_expanded_attributes_are_rejected() {
        let xml = format!(
            r#"<n:document xmlns:n='{WORD}' xmlns:other='{WORD}'><n:body><n:p n:rsidR='one' other:rsidR='two'/></n:body></n:document>"#
        );
        assert!(normalize(&xml)
            .unwrap_err()
            .to_string()
            .contains("Duplicate expanded"));
    }

    #[test]
    fn root_drawing_aliases_are_renamed_only_where_they_are_used() {
        let drawing = CANONICAL_NAMESPACES[3].1;
        let shape = CANONICAL_NAMESPACES[4].1;
        let xml = format!(
            r#"<w:document xmlns:w='{WORD}' xmlns:ns5='{drawing}' xmlns:ns7='{shape}'><w:p w:x='1'>ns5:text<!-- ns5:x --><w:r ns5:k='ns7:v'><ns7:wsp><ns5:t/></ns7:wsp></w:r></w:p><w:p w:keep='ns5:v' xns5:k=''/></w:document>"#
        );
        // `xns5` is unbound, and its tag is resolved because it holds a marker.
        assert!(normalize(&xml).unwrap_err().to_string().contains("xns5"));
        let xml = xml.replace(" xns5:k=''", "");
        let expected = xml
            .replace("ns5:k=", "a:k=")
            .replace("<ns7:", "<wps:")
            .replace("</ns7:", "</wps:")
            .replace("<ns5:", "<a:")
            .replace(
                "<w:document",
                &format!("<w:document xmlns:a=\"{drawing}\" xmlns:wps=\"{shape}\""),
            );
        assert_eq!(normalize(&xml).unwrap(), expected);
    }

    #[test]
    fn canonical_declarations_in_the_body_change_nothing() {
        let drawing = CANONICAL_NAMESPACES[3].1;
        let document = |body: &str| {
            format!("<w:document xmlns:w='{WORD}' xmlns:ns5='{drawing}'>{body}</w:document>")
        };
        for body in [
            format!(r#"<w:p xmlns:w="{WORD}"><a:t xmlns:a='{drawing}' a:k='1'/></w:p>"#),
            format!(r#"<w:p><x:y xmlns:x="urn:x" x:k="1"/><w:t>xmlns:a="{drawing}"</w:t></w:p>"#),
        ] {
            let xml = document(&body);
            assert!(declares_only_canonical_prefixes(&body));
            assert!(matches!(normalize(&xml).unwrap(), Cow::Borrowed(_)));
        }
        // Another alias, a default declaration, and a value to be unescaped.
        for (body, renamed) in [
            (format!(r#"<b:t xmlns:b="{drawing}"/>"#), "<a:t "),
            (format!(r#"<p xmlns="{WORD}"/>"#), "<w:p "),
            (
                format!(
                    r#"<b:t xmlns:b="{}"/>"#,
                    drawing.replace("main", "m&#97;in")
                ),
                "<a:t ",
            ),
            // The root's alias, used next to a canonical declaration.
            (format!(r#"<ns5:t/><a:t xmlns:a="{drawing}"/>"#), "<a:t/>"),
        ] {
            let xml = document(&body);
            assert!(normalize(&xml).unwrap().contains(renamed), "{body}");
        }
        // A reserved prefix bound to another namespace is still refused where
        // a name needs it.
        assert!(!declares_only_canonical_prefixes(
            r#"<a:t xmlns:a="urn:x"/>"#
        ));
    }

    #[test]
    fn root_drawing_aliases_end_with_the_root() {
        let drawing = CANONICAL_NAMESPACES[3].1;
        for root in ["<w:document DECL></w:document>", "<w:document DECL/>"] {
            let root = root.replace("DECL", &format!("xmlns:w='{WORD}' xmlns:ns5='{drawing}'"));
            assert!(normalize(&format!("{root}<ns5:t/>"))
                .unwrap_err()
                .to_string()
                .contains("Unbound"));
        }
    }

    #[test]
    fn entity_encoded_namespace_uri_is_resolved() {
        let xml = format!(
            r#"<n:document xmlns:n='{}'><n:body/></n:document>"#,
            WORD.replace("/main", "/m&#97;in")
        );
        assert!(normalize(&xml).unwrap().contains("<w:body/>"));
    }
}
