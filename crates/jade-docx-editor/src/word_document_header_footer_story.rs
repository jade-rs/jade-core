// Headers and footers edited as Word edits them: in place, as a story with
// every formatting, several paragraphs, tables and pictures, rather than as
// one line of text.
//
// A story is a part of its own (`word/header1.xml`) whose root holds the
// same block content a body does. So the editor opens it as a document of
// its own — [`WordDocument::story_docx`] packages the story's blocks as the
// body of a copy of this package, on a page as wide as the section's, with
// the same styles, numbering, theme and fonts — and the shell edits that
// document with every tool it has. [`WordDocument::replace_story_from_docx`]
// writes the edited body back into the part, its pictures and links with it.
//
// Word's 前と同じヘッダー/フッター (link to previous) is here too: a section
// without a reference of its own shows the previous section's story.

use super::{
    hf_reference_for_section, section_hf_reference, HeaderFooterRole, HeaderFooterVariant,
    WordDocument,
};
use crate::common::{Relationship, RelationshipTypes};
use crate::docx_xml::{DocxXmlDocument, XmlAttribute, XmlElement, XmlNode};
use std::collections::{HashMap, HashSet};
use std::io::{Cursor, Read};

/// Relationship ids a story's own relationships take in the story document,
/// so they cannot collide with the main document's.
const STORY_ID_PREFIX: &str = "jStory";

/// The main document's relationships a story document keeps: what its
/// paragraphs are styled, numbered and themed with.
fn is_infrastructure_relationship(kind: &str) -> bool {
    [
        "/styles",
        "/numbering",
        "/settings",
        "/fontTable",
        "/theme",
        "/webSettings",
        "/stylesWithEffects",
    ]
    .iter()
    .any(|suffix| kind.ends_with(suffix))
}

/// Parts only the main document may relate to (ECMA-376 Part 1, 11.3):
/// the notes and comments a story document holds for markup that
/// [`drop_body_only_markup`] keeps out of the header.
fn is_main_document_only_relationship(kind: &str) -> bool {
    [
        "/footnotes",
        "/endnotes",
        "/comments",
        "/commentsExtended",
        "/commentsIds",
        "/commentsExtensible",
        "/people",
    ]
    .iter()
    .any(|suffix| kind.ends_with(suffix))
}

pub(crate) fn parse_role(role: &str) -> Result<HeaderFooterRole, String> {
    match role {
        "header" => Ok(HeaderFooterRole::Header),
        "footer" => Ok(HeaderFooterRole::Footer),
        other => Err(format!("unknown header/footer role: {other}")),
    }
}

pub(crate) fn parse_variant(variant: &str) -> Result<HeaderFooterVariant, String> {
    match variant {
        "default" => Ok(HeaderFooterVariant::Default),
        "first" => Ok(HeaderFooterVariant::First),
        "even" => Ok(HeaderFooterVariant::Even),
        other => Err(format!("unknown header/footer variant: {other}")),
    }
}

/// Keep package targets stable when a story moves to another directory.
/// External links and absolute package references already have a stable base.
fn rebase_story_relationships(
    source: &str,
    destination: &str,
    mut relationships: Vec<Relationship>,
) -> Vec<Relationship> {
    if source.rsplit_once('/').map(|(directory, _)| directory)
        != destination.rsplit_once('/').map(|(directory, _)| directory)
    {
        for relationship in &mut relationships {
            if relationship.target_mode.as_deref() != Some("External")
                && !relationship.target.starts_with('/')
                && !relationship.target.contains(':')
            {
                let target = WordDocument::resolve_target_path(source, &relationship.target);
                let target_segments: Vec<_> = target.split('/').collect();
                let destination_directory = destination
                    .rsplit_once('/')
                    .map(|(directory, _)| directory)
                    .unwrap_or("");
                let destination_segments: Vec<_> = destination_directory
                    .split('/')
                    .filter(|segment| !segment.is_empty())
                    .collect();
                let common = target_segments
                    .iter()
                    .zip(&destination_segments)
                    .take_while(|(left, right)| left == right)
                    .count();
                let mut relative = vec![".."; destination_segments.len() - common];
                relative.extend_from_slice(&target_segments[common..]);
                relationship.target = relative.join("/");
            }
        }
    }
    relationships
}

fn twips(points: f32) -> String {
    ((points * 20.0).round() as i64).max(0).to_string()
}

fn relationships_xml(relationships: &[Relationship]) -> Result<String, String> {
    let mut document = DocxXmlDocument::parse(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"/>"#,
    )
    .map_err(|err| err.to_string())?;
    let children = relationships
        .iter()
        .map(|relationship| {
            let mut attributes = vec![
                XmlAttribute {
                    name: "Id".to_string(),
                    value: relationship.id.clone(),
                },
                XmlAttribute {
                    name: "Type".to_string(),
                    value: relationship.r#type.clone(),
                },
                XmlAttribute {
                    name: "Target".to_string(),
                    value: relationship.target.clone(),
                },
            ];
            if let Some(mode) = relationship.target_mode.as_ref() {
                attributes.push(XmlAttribute {
                    name: "TargetMode".to_string(),
                    value: mode.clone(),
                });
            }
            XmlNode::Element(document.create_element("Relationship", attributes, Vec::new()))
        })
        .collect::<Vec<_>>();
    let root_id = document.root().id;
    document
        .element_mut(root_id)
        .ok_or_else(|| "relationships part has no root".to_string())?
        .children = children;
    document.rebuild_index();
    document.to_string().map_err(|err| err.to_string())
}

fn parse_relationships_xml(xml: &str) -> Result<Vec<Relationship>, String> {
    let document = DocxXmlDocument::parse(xml).map_err(|err| err.to_string())?;
    Ok(document
        .root()
        .children
        .iter()
        .filter_map(|child| match child {
            XmlNode::Element(element) if element.name.ends_with("Relationship") => {
                let attribute = |name: &str| {
                    element
                        .attributes
                        .iter()
                        .find(|attribute| attribute.name == name)
                        .map(|attribute| attribute.value.clone())
                };
                Some(Relationship {
                    id: attribute("Id")?,
                    r#type: attribute("Type")?,
                    target: attribute("Target")?,
                    target_mode: attribute("TargetMode"),
                })
            }
            _ => None,
        })
        .collect())
}

/// Renames the relationship ids the story's markup points through
/// (`r:embed`, `r:id`, `r:link`, VML's `o:relid`, …).
fn remap_relationship_ids(element: &mut XmlElement, ids: &HashMap<String, String>) {
    for attribute in &mut element.attributes {
        if attribute.name.starts_with("r:") || attribute.name == "o:relid" {
            if let Some(renamed) = ids.get(&attribute.value) {
                attribute.value = renamed.clone();
            }
        }
    }
    for child in &mut element.children {
        if let XmlNode::Element(child) = child {
            remap_relationship_ids(child, ids);
        }
    }
}

/// What Word refuses in a header or footer — note references, comments and
/// section breaks — but a story edited as a document of its own can hold.
/// Their notes, comments and sections stay in the story's package, so in the
/// header part they would point at nothing.
const BODY_ONLY_STORY_MARKUP: [&str; 6] = [
    "w:footnoteReference",
    "w:endnoteReference",
    "w:commentRangeStart",
    "w:commentRangeEnd",
    "w:commentReference",
    "w:sectPr",
];

/// Drops [`BODY_ONLY_STORY_MARKUP`] under `element` — with the custom mark
/// a note reference's `w:customMarkFollows` puts after it — and the runs,
/// revision marks and hyperlinks that held nothing else.
fn drop_body_only_markup(element: &mut XmlElement) {
    let mut custom_mark_follows = false;
    element.children.retain_mut(|child| {
        let XmlNode::Element(child) = child else {
            return true;
        };
        if BODY_ONLY_STORY_MARKUP.contains(&child.name.as_str()) {
            custom_mark_follows = child.attributes.iter().any(|attribute| {
                attribute.name == "w:customMarkFollows"
                    && matches!(attribute.value.as_str(), "1" | "true" | "on")
            });
            return false;
        }
        if std::mem::take(&mut custom_mark_follows)
            && matches!(child.name.as_str(), "w:t" | "w:sym")
        {
            return false;
        }
        let before = child.children.len();
        drop_body_only_markup(child);
        let emptied = child.children.len() < before;
        let empty = match child.name.as_str() {
            "w:r" => child
                .children
                .iter()
                .all(|node| matches!(node, XmlNode::Element(rpr) if rpr.name == "w:rPr")),
            "w:ins" | "w:del" | "w:hyperlink" => child.children.is_empty(),
            _ => false,
        };
        !(emptied && empty)
    });
}

/// Every `wp:docPr` under `element`, depth first.
fn doc_pr_elements_mut<'a>(element: &'a mut XmlElement, found: &mut Vec<&'a mut XmlElement>) {
    if element.name == "wp:docPr" {
        found.push(element);
        return;
    }
    for child in &mut element.children {
        if let XmlNode::Element(child) = child {
            doc_pr_elements_mut(child, found);
        }
    }
}

/// The `id`s of the `wp:docPr` (and, with `with_shape_ids`, `pic:cNvPr`)
/// elements in a part's text, read without building its tree.
fn drawing_ids_in_text(xml: &str, with_shape_ids: bool) -> impl Iterator<Item = u32> + '_ {
    let tags: &[&str] = if with_shape_ids {
        &["<wp:docPr ", "<pic:cNvPr "]
    } else {
        &["<wp:docPr "]
    };
    tags.iter().flat_map(move |tag| {
        xml.match_indices(tag).filter_map(move |(start, _)| {
            let element = &xml[start..];
            let element = &element[..element.find('>').unwrap_or(element.len())];
            let value = &element[element.find(" id=\"")? + 5..];
            value[..value.find('"')?].parse().ok()
        })
    })
}

fn read_zip(bytes: &[u8]) -> Result<HashMap<String, Vec<u8>>, String> {
    let mut archive = zip::ZipArchive::new(Cursor::new(bytes)).map_err(|err| err.to_string())?;
    let mut files = HashMap::new();
    for index in 0..archive.len() {
        let mut file = archive.by_index(index).map_err(|err| err.to_string())?;
        if file.is_dir() {
            continue;
        }
        let mut contents = Vec::new();
        file.read_to_end(&mut contents)
            .map_err(|err| err.to_string())?;
        files.insert(
            file.name().map_err(|err| err.to_string())?.into_owned(),
            contents,
        );
    }
    Ok(files)
}

fn image_content_type(extension: &str) -> Option<&'static str> {
    Some(match extension.to_ascii_lowercase().as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "bmp" => "image/bmp",
        "tif" | "tiff" => "image/tiff",
        "svg" => "image/svg+xml",
        "emf" => "image/x-emf",
        "wmf" => "image/x-wmf",
        "emz" => "image/x-emz",
        "wmz" => "image/x-wmz",
        _ => return None,
    })
}

impl WordDocument {
    /// The header, footer, note and comment parts the main part relates.
    pub(super) fn story_part_paths(&self) -> Vec<String> {
        const STORY_TYPES: [&str; 5] =
            ["/header", "/footer", "/footnotes", "/endnotes", "/comments"];
        let Some(part) = self.document_part.as_ref() else {
            return Vec::new();
        };
        part.relationships
            .iter()
            .filter(|relationship| {
                relationship.target_mode.as_deref() != Some("External")
                    && STORY_TYPES
                        .iter()
                        .any(|kind| relationship.r#type.ends_with(kind))
            })
            .map(|relationship| Self::resolve_target_path(&part.path, &relationship.target))
            .filter(|path| !self.removed_parts.contains(path))
            .collect()
    }

    /// The highest drawing id (`wp:docPr`, `pic:cNvPr`) the story parts hold.
    fn story_drawing_id_ceiling(&self) -> u32 {
        self.story_part_paths()
            .iter()
            .filter_map(|path| match self.parts.get(path) {
                Some(part) => drawing_ids_in_text(&part.content, true).max(),
                None => self
                    .package
                    .as_ref()
                    .and_then(|package| package.files.get(path))
                    .and_then(|bytes| std::str::from_utf8(bytes).ok())
                    .and_then(|xml| drawing_ids_in_text(xml, true).max()),
            })
            .max()
            .unwrap_or(0)
    }

    /// Starts the main part's drawing ids above every id its tree and the
    /// stories hold, once, before the first id is handed out. Edits that may
    /// hand one out call this before they detach any drawing from the tree:
    /// a first count taken during a paragraph's rebuild would miss the
    /// drawings taken out of it. Word numbers drawings per part, so the
    /// stories' ids need not be skipped; skipping them keeps every drawing
    /// the editor adds unique in the whole document.
    pub(crate) fn prime_drawing_object_ids(&mut self) {
        if let Some(mut raw) = self.raw_document.take() {
            self.prime_drawing_object_ids_in(&mut raw);
            self.raw_document = Some(raw);
        }
    }

    /// [`Self::prime_drawing_object_ids`] for `xml`, a copy of the main
    /// part's tree an edit works on.
    pub(crate) fn prime_drawing_object_ids_in(&self, xml: &mut DocxXmlDocument) {
        if !xml.drawing_object_ids_primed() {
            xml.reserve_drawing_object_ids_through(self.story_drawing_id_ceiling());
        }
    }

    /// Gives the drawings the story editor added to a story ids no part of
    /// the package holds. The story was numbered as a document of its own,
    /// so its new drawings may repeat the body's or another story's ids.
    /// Drawings the part already had keep theirs — Word numbers drawings per
    /// part and repeats ids across parts — and an `mc:AlternateContent`'s
    /// Choice and Fallback, which share an id, keep sharing one.
    fn number_new_story_drawings(&mut self, root: &mut XmlElement, destination: Option<&str>) {
        let existing: HashSet<u32> = destination
            .and_then(|path| self.read_xml_part_content(path))
            .map(|xml| drawing_ids_in_text(&xml, false).collect())
            .unwrap_or_default();
        let mut doc_prs = Vec::new();
        doc_pr_elements_mut(root, &mut doc_prs);
        let id_of = |doc_pr: &XmlElement| {
            doc_pr
                .attributes
                .iter()
                .find(|attribute| attribute.name == "id")
                .and_then(|attribute| attribute.value.parse::<u32>().ok())
        };
        doc_prs.retain(|doc_pr| id_of(doc_pr).is_none_or(|id| !existing.contains(&id)));
        if doc_prs.is_empty() {
            return;
        }
        self.prime_drawing_object_ids();
        let ceiling = self.story_drawing_id_ceiling();
        let Some(raw) = self.raw_document.as_mut() else {
            return;
        };
        raw.reserve_drawing_object_ids_through(ceiling);
        let mut renumbered = HashMap::new();
        for doc_pr in doc_prs {
            let fresh = match id_of(doc_pr) {
                Some(id) => *renumbered
                    .entry(id)
                    .or_insert_with(|| raw.allocate_drawing_object_id()),
                None => raw.allocate_drawing_object_id(),
            };
            match doc_pr
                .attributes
                .iter_mut()
                .find(|attribute| attribute.name == "id")
            {
                Some(attribute) => attribute.value = fresh.to_string(),
                None => doc_pr.attributes.insert(
                    0,
                    XmlAttribute {
                        name: "id".to_string(),
                        value: fresh.to_string(),
                    },
                ),
            }
        }
    }

    fn validate_story_section_index(&self, section: usize) -> Result<(), String> {
        let document = self
            .document
            .as_deref()
            .ok_or_else(|| "document is unavailable".to_string())?;
        if section >= document.sections.len().max(1) {
            return Err("section index is out of range".to_string());
        }
        Ok(())
    }

    /// Whether `section`'s story is linked to the previous section's: it has
    /// no reference of its own, or its reference reaches the same part the
    /// previous section shows — a section break copies the section it splits,
    /// references and all, and the two then show and change one story, as
    /// Word's 前と同じ does. The first section is never linked.
    pub fn header_footer_linked(
        &self,
        section: usize,
        role: &str,
        variant: &str,
    ) -> Result<bool, String> {
        let role = parse_role(role)?;
        let variant = parse_variant(variant)?;
        self.validate_story_section_index(section)?;
        let document = self.document.as_deref().expect("validated document");
        if section == 0 {
            return Ok(false);
        }
        let Some(own) = document
            .sections
            .get(section)
            .and_then(|range| range.properties.as_ref())
            .and_then(|properties| section_hf_reference(properties, role, variant))
        else {
            return Ok(true);
        };
        let Some(previous) = hf_reference_for_section(document, section - 1, role, variant) else {
            return Ok(false);
        };
        Ok(own == previous
            || self
                .hf_part_path_for_reference(&own)
                .is_some_and(|path| self.hf_part_path_for_reference(&previous) == Some(path)))
    }

    /// 前と同じヘッダー/フッター: linked, `section` drops its own reference
    /// and shows the previous section's story; unlinked, it gets a copy of
    /// the story it showed, which it can then change on its own. Returns
    /// whether anything changed.
    pub fn set_header_footer_link(
        &mut self,
        section: usize,
        role: &str,
        variant: &str,
        linked: bool,
    ) -> Result<bool, String> {
        let role_kind = parse_role(role)?;
        let variant_kind = parse_variant(variant)?;
        if section == 0 && linked {
            return Err("the first section has no previous section to link to".to_string());
        }
        if self.header_footer_linked(section, role, variant)? == linked {
            return Ok(false);
        }
        let previous_edit_section = self.hf_edit_section;
        self.hf_edit_section = Some(section);
        let result = if linked {
            self.link_story_to_previous(section, role_kind, variant_kind)
        } else {
            self.unlink_story(section, role_kind, variant_kind)
        };
        self.hf_edit_section = previous_edit_section;
        result.map(|_| true)
    }

    fn link_story_to_previous(
        &mut self,
        section: usize,
        role: HeaderFooterRole,
        variant: HeaderFooterVariant,
    ) -> Result<(), String> {
        let inherited = self
            .document
            .as_deref()
            .and_then(|document| hf_reference_for_section(document, section - 1, role, variant));
        let targets_default = self.section_targets_default_sect_pr(Some(section));
        self.edit_section_properties(Some(section), |properties| match (role, variant) {
            (HeaderFooterRole::Header, HeaderFooterVariant::Default) => {
                properties.header_reference = None
            }
            (HeaderFooterRole::Footer, HeaderFooterVariant::Default) => {
                properties.footer_reference = None
            }
            (HeaderFooterRole::Header, HeaderFooterVariant::First) => {
                properties.header_reference_first = None
            }
            (HeaderFooterRole::Footer, HeaderFooterVariant::First) => {
                properties.footer_reference_first = None
            }
            (HeaderFooterRole::Header, HeaderFooterVariant::Even) => {
                properties.header_reference_even = None
            }
            (HeaderFooterRole::Footer, HeaderFooterVariant::Even) => {
                properties.footer_reference_even = None
            }
        });
        if let Some(sect_pr_id) = self.sect_pr_id_for_section(Some(section))? {
            if let Some(raw) = self.raw_document.as_mut() {
                let name = role.reference_element_name();
                let kind = variant.as_w_type();
                if let Some(sect_pr) = raw.element_mut(sect_pr_id) {
                    sect_pr.children.retain(|child| {
                        !matches!(child, XmlNode::Element(element)
                        if element.name == name
                            && element.attributes.iter().any(|attribute| {
                                attribute.name == "w:type" && attribute.value == kind
                            }))
                    });
                }
                raw.rebuild_index_for_subtree(sect_pr_id);
            }
        }
        // The final section's references are also the document-wide ones
        // the flattened lines and the default header follow.
        if targets_default {
            // Removing the final section's explicit reference invalidates its
            // old flattened story, including when there is nothing to inherit.
            let lines = match (role, variant) {
                (HeaderFooterRole::Header, HeaderFooterVariant::Default) => &mut self.header_lines,
                (HeaderFooterRole::Header, HeaderFooterVariant::First) => {
                    &mut self.header_lines_first
                }
                (HeaderFooterRole::Header, HeaderFooterVariant::Even) => {
                    &mut self.header_lines_even
                }
                (HeaderFooterRole::Footer, HeaderFooterVariant::Default) => &mut self.footer_lines,
                (HeaderFooterRole::Footer, HeaderFooterVariant::First) => {
                    &mut self.footer_lines_first
                }
                (HeaderFooterRole::Footer, HeaderFooterVariant::Even) => {
                    &mut self.footer_lines_even
                }
            };
            *lines = None;
            if let Some(document) = self.document_mut() {
                match (role, variant) {
                    (HeaderFooterRole::Header, HeaderFooterVariant::Default) => {
                        document.header_reference = inherited.clone()
                    }
                    (HeaderFooterRole::Footer, HeaderFooterVariant::Default) => {
                        document.footer_reference = inherited.clone()
                    }
                    _ => {}
                }
            }
            if let Some(reference) = inherited {
                if let Some(path) = self.hf_part_path_for_reference(&reference) {
                    self.refresh_header_footer_lines_for(role, variant, &path)?;
                }
            }
        }
        Ok(())
    }

    fn unlink_story(
        &mut self,
        section: usize,
        role: HeaderFooterRole,
        variant: HeaderFooterVariant,
    ) -> Result<(), String> {
        let inherited = self.active_hf_reference(role, variant);
        let Some(source_path) = inherited
            .as_deref()
            .and_then(|reference| self.hf_part_path_for_reference(reference))
        else {
            // Nothing to copy: a blank story of its own, as Word gives a
            // section that had no header to inherit.
            return self.ensure_hf_part_for_edit(role, variant);
        };
        let followers = self.sections_linked_after(section, role, variant, &source_path);
        let content = self
            .read_xml_part_content(&source_path)
            .ok_or_else(|| format!("missing {source_path}"))?;
        let relationships = self
            .parts
            .get(&source_path)
            .map(|part| part.relationships.clone())
            .unwrap_or_default();
        let destination = self.next_header_footer_part_path(role);
        let relationships = rebase_story_relationships(&source_path, &destination, relationships);
        self.create_story_part(role, variant, content, relationships)?;
        // The sections linked to this one stay linked to it: they show the
        // copy, not the story of the sections before it. Left on the old
        // part, a later section shared a story with an earlier one it was not
        // linked to, and unlinking and editing it changed that one's too.
        // Linked, as Word writes it, is no reference of their own.
        let edit_section = self.hf_edit_section;
        let result = followers.into_iter().try_for_each(|follower| {
            self.hf_edit_section = Some(follower);
            self.link_story_to_previous(follower, role, variant)
        });
        self.hf_edit_section = edit_section;
        result?;
        Ok(())
    }

    /// The sections after `section` with a reference of their own to the
    /// part at `path`, the story `section` shows: a section break copies the
    /// split section's references, and Word counts those sections as linked
    /// (前と同じ) to `section`. Sections without a reference of their own
    /// between them inherit and are linked too; the first section with a
    /// story of its own ends the run.
    fn sections_linked_after(
        &self,
        section: usize,
        role: HeaderFooterRole,
        variant: HeaderFooterVariant,
        path: &str,
    ) -> Vec<usize> {
        let Some(document) = self.document.as_deref() else {
            return Vec::new();
        };
        let mut followers = Vec::new();
        for (index, range) in document.sections.iter().enumerate().skip(section + 1) {
            match range
                .properties
                .as_ref()
                .and_then(|properties| section_hf_reference(properties, role, variant))
            {
                None => {}
                Some(reference)
                    if self.hf_part_path_for_reference(&reference).as_deref() == Some(path) =>
                {
                    followers.push(index)
                }
                Some(_) => break,
            }
        }
        followers
    }

    /// Adds a header or footer part holding `content`, reached from the
    /// editing section's `w:sectPr` for `variant`. Returns its path.
    fn create_story_part(
        &mut self,
        role: HeaderFooterRole,
        variant: HeaderFooterVariant,
        content: String,
        relationships: Vec<Relationship>,
    ) -> Result<String, String> {
        let rel_type = match role {
            HeaderFooterRole::Header => RelationshipTypes::Header.as_str(),
            HeaderFooterRole::Footer => RelationshipTypes::Footer.as_str(),
        };
        let part_path = self.next_header_footer_part_path(role);
        let target = part_path
            .strip_prefix("word/")
            .unwrap_or(part_path.as_str())
            .to_string();
        let rel = {
            let doc_part = self
                .document_part
                .as_mut()
                .ok_or_else(|| "main document part is unavailable".to_string())?;
            let rel = Relationship {
                id: Self::next_relationship_id(&doc_part.relationships),
                r#type: rel_type.to_string(),
                target,
                target_mode: None,
            };
            doc_part.relationships.push(rel.clone());
            rel
        };
        if let Some(doc_part) = self.document_part.as_ref() {
            if let Some(part) = self.parts.get_mut(&doc_part.path) {
                part.relationships = doc_part.relationships.clone();
            }
        }
        self.ensure_raw_section_has_hf_reference(role, variant, &rel.id)?;
        self.ensure_document_relationships_part_has_relationship(&rel)?;
        self.ensure_content_types_has_override(&part_path, role.content_type())?;
        self.upsert_xml_part_content(&part_path, content);
        self.set_story_relationships(&part_path, relationships)?;
        self.set_document_hf_reference(role, variant, rel.id);
        self.refresh_story(role, variant, &part_path)?;
        Ok(part_path)
    }

    /// Writes a story part's relationships, model and `_rels` part both.
    fn set_story_relationships(
        &mut self,
        part_path: &str,
        relationships: Vec<Relationship>,
    ) -> Result<(), String> {
        let rels_path = self.get_relationships_path(part_path);
        if relationships.is_empty() && self.read_xml_part_content(&rels_path).is_none() {
            if let Some(part) = self.parts.get_mut(part_path) {
                part.relationships = relationships;
            }
            return Ok(());
        }
        let xml = relationships_xml(&relationships)?;
        self.upsert_xml_part_content(&rels_path, xml);
        if let Some(part) = self.parts.get_mut(part_path) {
            part.relationships = relationships;
        }
        Ok(())
    }

    /// Re-reads a story after its part changed, with any picture the
    /// package does not have yet (one added while it was edited) read from
    /// the media written beside it.
    pub(in crate::word_document) fn refresh_story(
        &mut self,
        role: HeaderFooterRole,
        variant: HeaderFooterVariant,
        part_path: &str,
    ) -> Result<(), String> {
        self.refresh_header_footer_lines_for(role, variant, part_path)?;
        let Some(part) = self.parts.get(part_path) else {
            return Ok(());
        };
        let media: HashMap<String, String> = part
            .relationships
            .iter()
            .filter(|relationship| relationship.r#type == RelationshipTypes::Image.as_str())
            .filter_map(|relationship| {
                let path = Self::resolve_target_path(part_path, &relationship.target);
                let bytes = self.binary_parts.get(&path)?;
                let extension = path.rsplit('.').next().unwrap_or_default();
                image_content_type(extension)?;
                Some((
                    relationship.id.clone(),
                    Self::picture_media_data_uri(&path, bytes)?,
                ))
            })
            .collect();
        if media.is_empty() {
            return Ok(());
        }
        let Some(parsed) = self
            .parts
            .get_mut(part_path)
            .and_then(|part| part.parsed_document.as_mut())
        else {
            return Ok(());
        };
        let parsed = std::rc::Rc::make_mut(parsed);
        if let Some(body) = parsed.body.as_mut() {
            fill_story_images(&mut body.elements, &media);
        }
        Ok(())
    }

    /// The part a story edit of `section` writes to: the section's own, or
    /// the one it inherits (an edit of a linked story changes every section
    /// that shows it, as in Word). `None` when no section has one yet.
    fn story_part_path(
        &self,
        section: usize,
        role: HeaderFooterRole,
        variant: HeaderFooterVariant,
    ) -> Option<String> {
        let document = self.document.as_deref()?;
        let reference = hf_reference_for_section(document, section, role, variant)?;
        self.hf_part_path_for_reference(&reference)
    }

    /// A .docx whose body is `section`'s header or footer story — its
    /// blocks, on a page as wide as the section's `page_number` (1-based,
    /// which side the binding is on), with this document's styles,
    /// numbering, theme and fonts — for an editor to open as a document of
    /// its own. A section with no story gets one empty paragraph in the
    /// header or footer style.
    pub fn story_docx(
        &self,
        section: usize,
        role: &str,
        variant: &str,
        page_number: usize,
    ) -> Result<Vec<u8>, String> {
        self.validate_story_section_index(section)?;
        let role = parse_role(role)?;
        let variant = parse_variant(variant)?;
        let exported = self.export_docx().map_err(|err| format!("{err:?}"))?;
        let mut files = read_zip(&exported)?;
        let document_rels_path = "word/_rels/document.xml.rels";
        let main_relationships = files
            .get(document_rels_path)
            .map(|bytes| parse_relationships_xml(&String::from_utf8_lossy(bytes)))
            .transpose()?
            .unwrap_or_default();
        let mut relationships: Vec<Relationship> = main_relationships
            .into_iter()
            .filter(|relationship| is_infrastructure_relationship(&relationship.r#type))
            .collect();

        let part_path = self.story_part_path(section, role, variant);
        let (content, story_relationships) = match part_path.as_deref() {
            Some(path) => (
                self.read_xml_part_content(path)
                    .ok_or_else(|| format!("missing {path}"))?,
                self.parts
                    .get(path)
                    .map(|part| part.relationships.clone())
                    .unwrap_or_default(),
            ),
            None => {
                let style = self.styles_part.as_ref().and_then(|styles| {
                    styles
                        .resolve_paragraph_style_id(role.as_label())
                        .map(str::to_string)
                });
                let properties = style
                    .map(|style| format!(r#"<w:pPr><w:pStyle w:val="{style}"/></w:pPr>"#))
                    .unwrap_or_default();
                (
                    format!(
                        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<{root} xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><w:p>{properties}</w:p></{root}>"#,
                        root = role.part_root_name()
                    ),
                    Vec::new(),
                )
            }
        };
        let story_relationships = rebase_story_relationships(
            part_path.as_deref().unwrap_or("word/document.xml"),
            "word/document.xml",
            story_relationships,
        );
        let renamed: HashMap<String, String> = story_relationships
            .iter()
            .map(|relationship| {
                (
                    relationship.id.clone(),
                    format!("{STORY_ID_PREFIX}{}", relationship.id),
                )
            })
            .collect();
        relationships.extend(
            story_relationships
                .into_iter()
                .map(|relationship| Relationship {
                    id: renamed[&relationship.id].clone(),
                    ..relationship
                }),
        );

        let mut story = DocxXmlDocument::parse(&content).map_err(|err| err.to_string())?;
        let layout = self.section_layout(Some(section));
        let margins = jade_docx_layout::section_transition::resolve_page_margins(
            layout.margin_left,
            layout.margin_right,
            layout.margin_top,
            layout.gutter,
            layout.gutter_at_top,
            layout.mirror_margins,
            page_number.max(1),
        );
        let mut section_attributes = format!(
            r#"<w:pgSz w:w="{}" w:h="{}"/><w:pgMar w:top="{}" w:right="{}" w:bottom="0" w:left="{}" w:header="0" w:footer="0" w:gutter="0"/><w:cols w:space="0"/>"#,
            twips(layout.width),
            twips(layout.height),
            twips(match role {
                HeaderFooterRole::Header => layout.header_distance,
                HeaderFooterRole::Footer => layout.footer_distance,
            }),
            twips(margins.right),
            twips(margins.left),
        );
        if layout.doc_grid.grid_type != "default" || layout.doc_grid.line_pitch.is_some() {
            section_attributes.push_str("<w:docGrid");
            if layout.doc_grid.grid_type != "default" {
                section_attributes.push_str(&format!(r#" w:type="{}""#, layout.doc_grid.grid_type));
            }
            if let Some(pitch) = layout.doc_grid.line_pitch {
                section_attributes.push_str(&format!(r#" w:linePitch="{}""#, twips(pitch)));
            }
            if let Some(pitch) = layout.doc_grid.char_pitch {
                section_attributes.push_str(&format!(
                    r#" w:charSpace="{}""#,
                    ((pitch - layout.default_font_size) * 4096.0).round() as i64
                ));
            }
            section_attributes.push_str("/>");
        }
        // The page number the story shows: the one the page has.
        section_attributes.push_str(&format!(
            r#"<w:pgNumType w:fmt="{}" w:start="{}"/>"#,
            layout.page_numbering.format,
            page_number.max(1)
        ));
        let section_xml = DocxXmlDocument::parse(&format!(
            r#"<w:sectPr xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">{section_attributes}</w:sectPr>"#
        ))
        .map_err(|err| err.to_string())?;

        let root_id = story.root().id;
        let mut blocks = std::mem::take(
            &mut story
                .element_mut(root_id)
                .ok_or_else(|| "the story has no root".to_string())?
                .children,
        );
        let has_block = blocks.iter().any(|node| {
            matches!(node, XmlNode::Element(element) if matches!(element.name.as_str(), "w:p" | "w:tbl" | "w:sdt"))
        });
        if !has_block {
            blocks.push(XmlNode::Element(story.create_element(
                "w:p",
                Vec::new(),
                Vec::new(),
            )));
        }
        for block in &mut blocks {
            if let XmlNode::Element(element) = block {
                remap_relationship_ids(element, &renamed);
            }
        }
        let section_properties =
            story.create_element("w:sectPr", Vec::new(), section_xml.root().children.clone());
        blocks.push(XmlNode::Element(section_properties));
        let body = story.create_element("w:body", Vec::new(), blocks);
        let root = story
            .element_mut(root_id)
            .ok_or_else(|| "the story has no root".to_string())?;
        root.name = "w:document".to_string();
        root.children = vec![XmlNode::Element(body)];
        story.rebuild_index();
        let document_xml = story.to_string().map_err(|err| err.to_string())?;

        let mut overrides = HashMap::new();
        overrides.insert("word/document.xml".to_string(), document_xml.into_bytes());
        overrides.insert(
            document_rels_path.to_string(),
            relationships_xml(&relationships)?.into_bytes(),
        );
        // The story document has no comments, notes or headers of its own;
        // the parts stay in the package, unreferenced.
        files.retain(|path, _| !overrides.contains_key(path));
        jade_docx_writer::write_docx_with_removed(&files, &overrides, &HashSet::new())
            .map_err(|err| format!("{err:?}"))
    }

    /// Writes a story edited as the .docx [`Self::story_docx`] made back into
    /// `section`'s header or footer: its body becomes the part's content,
    /// with the pictures and links it points to. A section that had no story
    /// gets one. Returns whether the story changed.
    pub fn replace_story_from_docx(
        &mut self,
        section: usize,
        role: &str,
        variant: &str,
        bytes: &[u8],
    ) -> Result<bool, String> {
        // The story's reference is written into the tree; without it the
        // export would save the document as it was loaded.
        self.ensure_roundtrip_xml()
            .map_err(|error| error.to_string())?;
        self.validate_story_section_index(section)?;
        let role = parse_role(role)?;
        let variant = parse_variant(variant)?;
        let files = read_zip(bytes)?;
        let document_xml = files
            .get("word/document.xml")
            .map(|bytes| String::from_utf8_lossy(bytes).to_string())
            .ok_or_else(|| "the story has no document part".to_string())?;
        let story_relationships = files
            .get("word/_rels/document.xml.rels")
            .map(|bytes| parse_relationships_xml(&String::from_utf8_lossy(bytes)))
            .transpose()?
            .unwrap_or_default();

        let mut carried = Vec::new();
        let mut renamed = HashMap::new();
        let mut taken = HashSet::new();
        // The story's own relationships come back under their old ids
        // first; ones the story editor added (`rId1`, …) may repeat an old
        // id once it is unprefixed, and take a fresh one.
        let mut incoming: Vec<_> = story_relationships
            .iter()
            .filter(|relationship| {
                !is_infrastructure_relationship(&relationship.r#type)
                    && !is_main_document_only_relationship(&relationship.r#type)
            })
            .cloned()
            .collect();
        incoming.sort_by_key(|relationship| !relationship.id.starts_with(STORY_ID_PREFIX));
        for relationship in incoming {
            let plain = relationship
                .id
                .strip_prefix(STORY_ID_PREFIX)
                .unwrap_or(&relationship.id)
                .to_string();
            let id = [plain, relationship.id.clone()]
                .into_iter()
                .chain((1..).map(|n| format!("rIdStory{n}")))
                .find(|candidate| !taken.contains(candidate))
                .expect("an unbounded supply of ids");
            taken.insert(id.clone());
            renamed.insert(relationship.id.clone(), id.clone());
            carried.push(Relationship { id, ..relationship });
        }

        let mut story = DocxXmlDocument::parse(&document_xml).map_err(|err| err.to_string())?;
        let root_id = story.root().id;
        let root = story
            .element_mut(root_id)
            .ok_or_else(|| "the story has no root".to_string())?;
        let body = root
            .children
            .iter_mut()
            .find_map(|child| match child {
                XmlNode::Element(element) if element.name == "w:body" => Some(element),
                _ => None,
            })
            .ok_or_else(|| "the story has no body".to_string())?;
        let mut blocks: Vec<XmlNode> = std::mem::take(&mut body.children)
            .into_iter()
            .filter(|node| !matches!(node, XmlNode::Element(element) if element.name == "w:sectPr"))
            .collect();
        for block in &mut blocks {
            if let XmlNode::Element(element) = block {
                remap_relationship_ids(element, &renamed);
                drop_body_only_markup(element);
            }
        }
        root.name = role.part_root_name().to_string();
        root.children = blocks;
        story.rebuild_index();
        let root_id = story.root().id;
        let formatting_changed = self.import_story_formatting(
            story.element_mut(root_id).unwrap(),
            &files,
            &story_relationships,
        )?;
        let destination = self.story_part_path(section, role, variant);
        self.number_new_story_drawings(story.element_mut(root_id).unwrap(), destination.as_deref());
        let content = story.to_string().map_err(|err| err.to_string())?;

        let previous_edit_section = self.hf_edit_section;
        self.hf_edit_section = Some(section);
        let result = self.write_story_part(
            section,
            role,
            variant,
            content,
            carried,
            &files,
            formatting_changed,
        );
        self.hf_edit_section = previous_edit_section;
        result
    }

    /// Copy complete dependency graphs, including opaque OLE/package parts
    /// and charts' own relationships. Fork changed graphs before writing so
    /// body content and other stories can keep sharing their original assets.
    pub(in crate::word_document) fn import_story_assets(
        &mut self,
        destination: &str,
        relationships: &mut [Relationship],
        files: &HashMap<String, Vec<u8>>,
    ) -> Result<bool, String> {
        fn collect(
            document: &WordDocument,
            path: &str,
            files: &HashMap<String, Vec<u8>>,
            visited: &mut HashSet<String>,
        ) -> Result<(), String> {
            if !files.contains_key(path) || !visited.insert(path.to_string()) {
                return Ok(());
            }
            let rels_path = document.get_relationships_path(path);
            if let Some(bytes) = files.get(&rels_path) {
                for relationship in parse_relationships_xml(&String::from_utf8_lossy(bytes))? {
                    if relationship.target_mode.as_deref() != Some("External") {
                        let target = WordDocument::resolve_target_path(path, &relationship.target);
                        collect(document, &target, files, visited)?;
                    }
                }
            }
            Ok(())
        }

        // Plain text and external-link-only stories need no package scan.
        if !relationships.iter().any(|relationship| {
            relationship.target_mode.as_deref() != Some("External")
                && files.contains_key(&Self::resolve_target_path(
                    destination,
                    &relationship.target,
                ))
        }) {
            return Ok(false);
        }
        // Only compared with `files`, which a save wrote as well.
        let current = read_zip(&self.export_docx().map_err(|error| error.to_string())?)?;
        let mut changed = HashSet::new();
        for relationship in relationships.iter() {
            if relationship.target_mode.as_deref() == Some("External") {
                continue;
            }
            let path = Self::resolve_target_path(destination, &relationship.target);
            let mut graph = HashSet::new();
            collect(self, &path, files, &mut graph)?;
            if graph.iter().any(|path| {
                let rels_path = self.get_relationships_path(path);
                current.get(path) != files.get(path)
                    || current.get(&rels_path) != files.get(&rels_path)
            }) {
                changed.extend(graph);
            }
        }
        if changed.is_empty() {
            return Ok(false);
        }

        // Allocate every destination before rewriting relationships, including
        // cyclic graphs and multiple references to the same asset.
        let mut paths: Vec<_> = changed.into_iter().collect();
        paths.sort();
        let mut imported = HashMap::new();
        let mut reserved: HashSet<_> = current.keys().chain(files.keys()).cloned().collect();
        for path in &paths {
            let target = if current.contains_key(path) {
                let (directory, filename) = path.rsplit_once('/').unwrap_or(("", path));
                let extension = filename.rsplit_once('.').map(|(_, ext)| ext);
                let prefix = if directory == "word/media" {
                    "jade-story-image"
                } else {
                    "jade-story-part"
                };
                let mut index = 1usize;
                loop {
                    let name = match extension {
                        Some(ext) => format!("{prefix}{index}.{ext}"),
                        None => format!("{prefix}{index}"),
                    };
                    let candidate = if directory.is_empty() {
                        name
                    } else {
                        format!("{directory}/{name}")
                    };
                    if reserved.insert(candidate.clone()) {
                        break candidate;
                    }
                    index += 1;
                }
            } else {
                path.clone()
            };
            imported.insert(path.clone(), target);
        }
        let content_types = files
            .get("[Content_Types].xml")
            .map(|bytes| DocxXmlDocument::parse(&String::from_utf8_lossy(bytes)))
            .transpose()
            .map_err(|error| error.to_string())?;
        for path in &paths {
            let target = &imported[path];
            if let Some(types) = &content_types {
                let part_name = format!("/{path}");
                let extension = path.rsplit_once('.').map(|(_, ext)| ext).unwrap_or("");
                let attribute = |element: &XmlElement, name: &str| {
                    element
                        .attributes
                        .iter()
                        .find(|attr| attr.name == name)
                        .map(|attr| attr.value.clone())
                };
                let mut default = None;
                let mut override_type = None;
                for node in &types.root().children {
                    if let XmlNode::Element(element) = node {
                        if element.name == "Override"
                            && attribute(element, "PartName").as_deref() == Some(&part_name)
                        {
                            override_type = attribute(element, "ContentType");
                        } else if element.name == "Default"
                            && attribute(element, "Extension")
                                .is_some_and(|value| value.eq_ignore_ascii_case(extension))
                        {
                            default = attribute(element, "ContentType");
                        }
                    }
                }
                if let Some(content_type) = override_type.or(default) {
                    self.ensure_content_types_has_override(target, &content_type)?;
                }
            }
            self.removed_parts.remove(target);
            self.binary_parts
                .insert(target.clone(), files[path].clone());
            let rels_path = self.get_relationships_path(path);
            if let Some(bytes) = files.get(&rels_path) {
                let mut dependencies = parse_relationships_xml(&String::from_utf8_lossy(bytes))?;
                for dependency in &mut dependencies {
                    if dependency.target_mode.as_deref() != Some("External") {
                        let source = Self::resolve_target_path(path, &dependency.target);
                        // Unchanged dependencies still need a stable base if
                        // the parent moved or the target used a relative path.
                        dependency.target =
                            format!("/{}", imported.get(&source).unwrap_or(&source));
                    }
                }
                let target_rels = self.get_relationships_path(target);
                self.removed_parts.remove(&target_rels);
                self.upsert_xml_part_content(&target_rels, relationships_xml(&dependencies)?);
            }
        }
        for relationship in relationships {
            if relationship.target_mode.as_deref() != Some("External") {
                let source = Self::resolve_target_path(destination, &relationship.target);
                if let Some(target) = imported.get(&source) {
                    relationship.target = format!("/{target}");
                }
            }
        }
        Ok(true)
    }

    #[allow(clippy::too_many_arguments)]
    fn write_story_part(
        &mut self,
        section: usize,
        role: HeaderFooterRole,
        variant: HeaderFooterVariant,
        content: String,
        relationships: Vec<Relationship>,
        files: &HashMap<String, Vec<u8>>,
        formatting_changed: bool,
    ) -> Result<bool, String> {
        let existing = self.story_part_path(section, role, variant);
        let destination = existing
            .clone()
            .unwrap_or_else(|| self.next_header_footer_part_path(role));
        let mut relationships =
            rebase_story_relationships("word/document.xml", &destination, relationships);
        let assets_changed = self.import_story_assets(&destination, &mut relationships, files)?;
        if let Some(path) = existing.as_deref() {
            let unchanged_relationships = self.parts.get(path).is_some_and(|part| {
                let key = |relationship: &Relationship| {
                    (
                        relationship.id.clone(),
                        relationship.r#type.clone(),
                        relationship.target.clone(),
                        relationship.target_mode.clone(),
                    )
                };
                part.relationships
                    .iter()
                    .map(key)
                    .eq(relationships.iter().map(key))
            });
            let unchanged_content = self
                .read_xml_part_content(path)
                .and_then(|old| DocxXmlDocument::parse(&old).ok())
                .and_then(|old| old.to_string().ok())
                .is_some_and(|old| old == content);
            if unchanged_content
                && unchanged_relationships
                && !assets_changed
                && !formatting_changed
            {
                return Ok(false);
            }
        }

        match existing {
            Some(path) => {
                self.upsert_xml_part_content(&path, content);
                self.set_story_relationships(&path, relationships)?;
                self.refresh_story(role, variant, &path)?;
            }
            None => {
                self.create_story_part(role, variant, content, relationships)?;
            }
        }
        Ok(true)
    }
}

/// Gives the pictures of a re-read story the bytes the package does not have
/// yet, by relationship id.
fn fill_story_images(
    elements: &mut [crate::document::BodyElement],
    media: &HashMap<String, String>,
) {
    use crate::document::BodyElement;
    for element in elements {
        match element {
            BodyElement::Paragraph(paragraph) => {
                for run in &mut paragraph.runs {
                    if let Some(image) = run.image.as_mut() {
                        if image.data_uri.is_none() {
                            if let Some(uri) = image
                                .relationship_id
                                .as_deref()
                                .and_then(|id| media.get(id))
                            {
                                image.data_uri = Some(uri.clone());
                            }
                        }
                    }
                }
            }
            BodyElement::Table(table) => {
                for row in &mut table.rows {
                    for cell in &mut row.cells {
                        fill_story_images(&mut cell.blocks, media);
                    }
                }
            }
            _ => {}
        }
    }
}
