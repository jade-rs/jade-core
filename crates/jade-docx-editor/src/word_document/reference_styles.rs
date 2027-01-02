//! The built-in styles 参考資料 sets its results in — tables of contents
//! and of figures, captions, indexes, tables of authorities and links.
//!
//! Word knows them by `w:name`: the id is whatever the authoring Word's
//! language made it (`11` for `toc 1` in a Japanese document), and a
//! document that has never used one does not define it. So the document's
//! own style is found by name, and a missing one is added with the
//! definition Word gives it.

use super::*;

/// A built-in style of the 参考資料 tools.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReferenceStyle {
    /// `toc 1`–`toc 9`.
    Toc(u8),
    TocHeading,
    TableOfFigures,
    Caption,
    /// `index 1`–`index 9`.
    Index(u8),
    IndexHeading,
    ToaHeading,
    TableOfAuthorities,
    /// The character style of links.
    Hyperlink,
}

impl ReferenceStyle {
    /// `w:name`, which Word finds the style by in every language.
    pub fn name(self) -> String {
        match self {
            Self::Toc(level) => format!("toc {}", level.clamp(1, 9)),
            Self::TocHeading => "TOC Heading".to_string(),
            Self::TableOfFigures => "table of figures".to_string(),
            Self::Caption => "caption".to_string(),
            Self::Index(level) => format!("index {}", level.clamp(1, 9)),
            Self::IndexHeading => "index heading".to_string(),
            Self::ToaHeading => "toa heading".to_string(),
            Self::TableOfAuthorities => "table of authorities".to_string(),
            Self::Hyperlink => "Hyperlink".to_string(),
        }
    }

    /// The id Western Word gives the style.
    pub fn western_id(self) -> String {
        match self {
            Self::Toc(level) => format!("TOC{}", level.clamp(1, 9)),
            Self::TocHeading => "TOCHeading".to_string(),
            Self::TableOfFigures => "TableofFigures".to_string(),
            Self::Caption => "Caption".to_string(),
            Self::Index(level) => format!("Index{}", level.clamp(1, 9)),
            Self::IndexHeading => "IndexHeading".to_string(),
            Self::ToaHeading => "TOAHeading".to_string(),
            Self::TableOfAuthorities => "TableofAuthorities".to_string(),
            Self::Hyperlink => "Hyperlink".to_string(),
        }
    }

    fn is_character(self) -> bool {
        self == Self::Hyperlink
    }
}

/// What a new definition depends on in the document it goes into.
struct StyleContext {
    japanese: bool,
    /// One character of the body text, in twips: what Word's indents of one
    /// character come to.
    character: i64,
    /// The document's defaults put space after every paragraph.
    spaced: bool,
    default_paragraph: Option<String>,
    default_character: Option<String>,
    heading: Option<String>,
    heading_is_numbered: bool,
    index_1: Option<String>,
    /// The theme's `accent1` darkened as headings are, and its link colour.
    accent: Option<String>,
    link: Option<String>,
}

impl StyleContext {
    fn value(tag: &str, value: &Option<String>) -> String {
        value
            .as_deref()
            .map(|id| format!("<{tag} w:val=\"{}\"/>", xml_escape_attr(id)))
            .unwrap_or_default()
    }

    fn color(theme: &str, themed: &Option<String>, plain: &str) -> String {
        match themed {
            Some(color) => format!(
                "<w:color w:val=\"{}\" {theme}/>",
                color.trim_start_matches('#')
            ),
            None => format!("<w:color w:val=\"{plain}\"/>"),
        }
    }

    /// `w:ind` of `left` characters, and `hanging` more for the lines after
    /// the first. Japanese Word measures both in characters, the left one
    /// without the hanging part.
    fn indent(&self, left: i64, hanging: i64) -> String {
        if left == 0 && hanging == 0 {
            return String::new();
        }
        let mut attributes = String::new();
        if self.japanese && left > 0 {
            attributes.push_str(&format!(" w:leftChars=\"{}\"", left * 100));
        }
        attributes.push_str(&format!(
            " w:left=\"{}\"",
            (left + hanging) * self.character
        ));
        if hanging > 0 {
            if self.japanese {
                attributes.push_str(&format!(" w:hangingChars=\"{}\"", hanging * 100));
            }
            attributes.push_str(&format!(" w:hanging=\"{}\"", hanging * self.character));
        }
        format!("<w:ind{attributes}/>")
    }

    /// Word's definition of `style` under `id`.
    fn definition(&self, style: ReferenceStyle, id: &str) -> String {
        let normal = &self.default_paragraph;
        let based = Self::value("w:basedOn", normal);
        let next = Self::value("w:next", normal);
        let single_spaced = "<w:spacing w:after=\"0\" w:line=\"240\" w:lineRule=\"auto\"/>";
        let (relations, paragraph, run) = match style {
            ReferenceStyle::Toc(level) => {
                // Japanese Word adds the space only where the document's
                // defaults have some to replace (public/fixtures/toc.docx).
                let spacing = if self.japanese && !self.spaced {
                    ""
                } else {
                    "<w:spacing w:after=\"100\"/>"
                };
                (
                    format!("{based}{next}<w:autoRedefine/><w:uiPriority w:val=\"39\"/><w:unhideWhenUsed/>"),
                    format!(
                        "{spacing}{}",
                        self.indent(i64::from(level.clamp(1, 9)) - 1, 0)
                    ),
                    String::new(),
                )
            }
            ReferenceStyle::TocHeading => {
                let based = Self::value(
                    "w:basedOn",
                    if self.heading.is_some() {
                        &self.heading
                    } else {
                        normal
                    },
                );
                // The heading's own number would number the contents too.
                let unnumbered = if self.heading_is_numbered {
                    "<w:numPr><w:numId w:val=\"0\"/></w:numPr>"
                } else {
                    ""
                };
                let japanese = if self.japanese { "<w:widowControl/>" } else { "" };
                let alignment = if self.japanese {
                    "<w:jc w:val=\"left\"/>"
                } else {
                    ""
                };
                let color = Self::color(
                    "w:themeColor=\"accent1\" w:themeShade=\"BF\"",
                    &self.accent,
                    "2F5496",
                );
                (
                    format!("{based}{next}<w:uiPriority w:val=\"39\"/><w:unhideWhenUsed/><w:qFormat/>"),
                    format!(
                        "<w:keepNext/><w:keepLines/>{japanese}{unnumbered}\
                         <w:spacing w:before=\"240\" w:after=\"0\" w:line=\"259\" w:lineRule=\"auto\"/>\
                         {alignment}<w:outlineLvl w:val=\"9\"/>"
                    ),
                    format!("{color}<w:kern w:val=\"0\"/><w:sz w:val=\"32\"/><w:szCs w:val=\"32\"/>"),
                )
            }
            ReferenceStyle::TableOfFigures => (
                format!("{based}{next}<w:uiPriority w:val=\"99\"/><w:unhideWhenUsed/>"),
                if self.japanese {
                    self.indent(2, 2)
                } else {
                    "<w:spacing w:after=\"0\"/>".to_string()
                },
                String::new(),
            ),
            ReferenceStyle::Caption => (
                format!("{based}{next}<w:uiPriority w:val=\"35\"/><w:unhideWhenUsed/><w:qFormat/>"),
                if self.japanese {
                    String::new()
                } else {
                    "<w:spacing w:after=\"200\" w:line=\"240\" w:lineRule=\"auto\"/>".to_string()
                },
                if self.japanese {
                    "<w:b/><w:bCs/><w:szCs w:val=\"21\"/>".to_string()
                } else {
                    "<w:i/><w:iCs/><w:color w:val=\"44546A\"/><w:sz w:val=\"18\"/><w:szCs w:val=\"18\"/>"
                        .to_string()
                },
            ),
            ReferenceStyle::Index(level) => (
                format!("{based}{next}<w:autoRedefine/><w:uiPriority w:val=\"99\"/><w:semiHidden/><w:unhideWhenUsed/>"),
                format!(
                    "{}{}",
                    if self.japanese { "" } else { single_spaced },
                    self.indent(i64::from(level.clamp(1, 9)) - 1, 1)
                ),
                String::new(),
            ),
            ReferenceStyle::IndexHeading => {
                let next = Self::value(
                    "w:next",
                    if self.index_1.is_some() {
                        &self.index_1
                    } else {
                        normal
                    },
                );
                (
                    format!("{based}{next}<w:uiPriority w:val=\"99\"/><w:semiHidden/><w:unhideWhenUsed/>"),
                    String::new(),
                    "<w:b/><w:bCs/>".to_string(),
                )
            }
            ReferenceStyle::ToaHeading => (
                format!("{based}{next}<w:uiPriority w:val=\"99\"/><w:semiHidden/><w:unhideWhenUsed/>"),
                format!(
                    "<w:spacing w:before=\"{}\"/>",
                    if self.japanese { 180 } else { 120 }
                ),
                format!(
                    "{}<w:sz w:val=\"24\"/><w:szCs w:val=\"24\"/>",
                    if self.japanese { "" } else { "<w:b/><w:bCs/>" }
                ),
            ),
            ReferenceStyle::TableOfAuthorities => (
                format!("{based}{next}<w:uiPriority w:val=\"99\"/><w:semiHidden/><w:unhideWhenUsed/>"),
                format!(
                    "{}{}",
                    if self.japanese {
                        ""
                    } else {
                        "<w:spacing w:after=\"0\"/>"
                    },
                    self.indent(0, 1)
                ),
                String::new(),
            ),
            ReferenceStyle::Hyperlink => (
                format!(
                    "{}<w:uiPriority w:val=\"99\"/><w:unhideWhenUsed/>",
                    Self::value("w:basedOn", &self.default_character)
                ),
                String::new(),
                format!(
                    "{}<w:u w:val=\"single\"/>",
                    Self::color("w:themeColor=\"hyperlink\"", &self.link, "0563C1")
                ),
            ),
        };
        let wrapped = |tag: &str, properties: String| {
            if properties.is_empty() {
                properties
            } else {
                format!("<{tag}>{properties}</{tag}>")
            }
        };
        format!(
            "<w:style w:type=\"{kind}\" w:styleId=\"{id}\"><w:name w:val=\"{name}\"/>{relations}{paragraph}{run}</w:style>",
            kind = if style.is_character() { "character" } else { "paragraph" },
            id = xml_escape_attr(id),
            name = style.name(),
            paragraph = wrapped("w:pPr", paragraph),
            run = wrapped("w:rPr", run),
        )
    }
}

pub(super) fn child_element<'a>(element: &'a XmlElement, name: &str) -> Option<&'a XmlElement> {
    element.children.iter().find_map(|node| match node {
        XmlNode::Element(element) if element.name == name => Some(element),
        _ => None,
    })
}

fn descend<'a>(element: &'a XmlElement, path: &[&str]) -> Option<&'a XmlElement> {
    path.iter()
        .try_fold(element, |element, name| child_element(element, name))
}

fn attribute<'a>(element: &'a XmlElement, name: &str) -> Option<&'a str> {
    element
        .attributes
        .iter()
        .find(|attribute| attribute.name == name)
        .map(|attribute| attribute.value.as_str())
}

/// A face named in Japanese, or one of Japanese Word's by its Latin name.
fn is_japanese_face(name: &str) -> bool {
    name.chars()
        .any(|ch| matches!(ch, '\u{3040}'..='\u{30FF}' | '明' | '游'))
        || name.contains("ゴシック")
        || [
            "ms mincho",
            "ms gothic",
            "ms pmincho",
            "ms pgothic",
            "yu mincho",
            "yu gothic",
            "meiryo",
        ]
        .iter()
        .any(|face| name.to_ascii_lowercase().starts_with(face))
}

impl WordDocument {
    /// Whether Japanese Word's definitions suit the document: its defaults
    /// (or its theme) set East Asian text in Japanese, or name no language
    /// and a Japanese face.
    pub(crate) fn uses_japanese_styles(&self) -> bool {
        let part = |path: Option<String>| {
            path.and_then(|path| self.read_xml_part_content(&path))
                .and_then(|content| DocxXmlDocument::parse(&content).ok())
        };
        let styles = part(self.styles_part_path());
        let defaults = styles
            .as_ref()
            .and_then(|styles| descend(styles.root(), &["w:docDefaults", "w:rPrDefault", "w:rPr"]));
        let is_japanese = |language: &str| language.to_ascii_lowercase().starts_with("ja");
        if let Some(language) = defaults
            .and_then(|defaults| child_element(defaults, "w:lang"))
            .and_then(|language| attribute(language, "w:eastAsia"))
        {
            return is_japanese(language);
        }
        if let Some(language) = self
            .loaded_related_part(RelationshipTypes::Settings)
            .and_then(|content| DocxXmlDocument::parse(content).ok())
            .as_ref()
            .and_then(|settings| child_element(settings.root(), "w:themeFontLang"))
            .and_then(|language| attribute(language, "w:eastAsia"))
        {
            return is_japanese(language);
        }
        defaults
            .and_then(|defaults| child_element(defaults, "w:rFonts"))
            .and_then(|fonts| attribute(fonts, "w:eastAsia"))
            .is_some_and(is_japanese_face)
    }

    /// The id of the document's own `style`, found by its name.
    pub fn reference_style_id(&self, style: ReferenceStyle) -> Option<String> {
        let styles = self.styles_part.as_ref()?;
        let name = style.name();
        let named = |definition: &&jade_docx_reader::styles::StyleDefinition| {
            definition
                .name
                .as_deref()
                .is_some_and(|candidate| candidate.trim().eq_ignore_ascii_case(&name))
        };
        // Several can share a name in a damaged file; the choice is the
        // same every time.
        if style.is_character() {
            styles
                .character_style_definitions()
                .filter(named)
                .min_by(|a, b| a.style_id.cmp(&b.style_id))
        } else {
            styles
                .paragraph_style_definitions()
                .filter(named)
                .min_by(|a, b| a.style_id.cmp(&b.style_id))
        }
        .map(|definition| definition.style_id.clone())
    }

    /// The id of the document's `style`, adding Word's definition of it
    /// first when the document has none. `None` for a package without a
    /// styles part.
    pub fn ensure_reference_style(&mut self, style: ReferenceStyle) -> Option<String> {
        if let Some(id) = self.reference_style_id(style) {
            return Some(id);
        }
        let index_1 = (style == ReferenceStyle::IndexHeading)
            .then(|| self.ensure_reference_style(ReferenceStyle::Index(1)))
            .flatten();
        let path = self.styles_part_path()?;
        let mut xml = DocxXmlDocument::parse(&self.read_xml_part_content(&path)?).ok()?;
        let taken: HashSet<String> = xml
            .root()
            .children
            .iter()
            .filter_map(|node| match node {
                XmlNode::Element(element) if element.name == "w:style" => {
                    attribute(element, "w:styleId").map(str::to_ascii_lowercase)
                }
                _ => None,
            })
            .collect();
        let context = self.reference_style_context(xml.root(), index_1)?;
        let id = new_style_id(style, context.default_paragraph.as_deref(), &taken)?;
        let definition = Self::parse_single_element(&context.definition(style, &id)).ok()?;
        let root = xml.root().id;
        let end = xml.root().children.len();
        xml.insert_node(root, end, definition).ok()??;
        let serialized = xml.to_string().ok()?;
        self.upsert_xml_part_content(&path, serialized.clone());
        if !self.reparse_styles_part(&serialized) {
            return None;
        }
        self.reference_style_id(style)
    }

    fn reference_style_context(
        &self,
        styles_xml: &XmlElement,
        index_1: Option<String>,
    ) -> Option<StyleContext> {
        let styles = self.styles_part.as_ref()?;
        let default_paragraph = styles.default_paragraph_style_id().map(str::to_string);
        let size = default_paragraph
            .as_deref()
            .and_then(|id| styles.resolve_font_size(id))
            .or_else(|| styles.doc_default_font_size())
            .unwrap_or(10.0);
        let default_character = styles_xml.children.iter().find_map(|node| match node {
            XmlNode::Element(element)
                if element.name == "w:style"
                    && attribute(element, "w:type") == Some("character")
                    && matches!(attribute(element, "w:default"), Some("1" | "true" | "on")) =>
            {
                attribute(element, "w:styleId").map(str::to_string)
            }
            _ => None,
        });
        let heading = styles
            .resolve_paragraph_style_id("heading 1")
            .map(str::to_string);
        let heading_is_numbered = heading.as_deref().is_some_and(|id| {
            styles
                .resolve_numbering(id)
                .is_some_and(|numbering| numbering.list_id().is_some())
        });
        let theme = self.loaded_theme_part();
        let (accent, link) = {
            let _colors = jade_docx_reader::theme::ThemeColorScope::enter_with_mapping(
                theme.as_ref(),
                &self.loaded_document_settings().color_scheme_mapping,
            );
            (
                jade_docx_reader::theme::text_theme_color("accent1", None, Some("BF")),
                jade_docx_reader::theme::text_theme_color("hyperlink", None, None),
            )
        };
        Some(StyleContext {
            japanese: self.uses_japanese_styles(),
            character: (size * 20.0).round() as i64,
            spaced: styles
                .doc_default_paragraph_properties()
                .and_then(|properties| properties.spacing.as_ref())
                .and_then(|spacing| spacing.after)
                .is_some_and(|after| after > 0.0),
            default_paragraph,
            default_character,
            heading,
            heading_is_numbered,
            index_1,
            accent,
            link,
        })
    }
}

/// An id no style of the document has. A document whose ids come from
/// Japanese Word (`a` for Normal) gets one of the kind it would add: what is
/// left of the localized name in ASCII — `11` for 目次 1 beside 見出し 1's
/// `1` — or the next of `a3`, `a4`, … Other documents get the Western id.
fn new_style_id(
    style: ReferenceStyle,
    default_paragraph: Option<&str>,
    taken: &HashSet<String>,
) -> Option<String> {
    let free = |id: &String| !taken.contains(&id.to_ascii_lowercase());
    if default_paragraph == Some("a") {
        return match style {
            ReferenceStyle::Toc(level) | ReferenceStyle::Index(level) => {
                let level = level.clamp(1, 9);
                (1u32..).map(|n| format!("{level}{n}")).find(free)
            }
            _ => (3u32..).map(|n| format!("a{n:x}")).find(free),
        };
    }
    let id = style.western_id();
    if free(&id) {
        return Some(id);
    }
    (1u32..).map(|n| format!("{id}{n}")).find(free)
}
