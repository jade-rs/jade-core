use crate::document::{
    BorderEdge, EastAsianLayout, EastAsianLineBreakingSettings, FontHint, Indent, Numbering,
    ParagraphBorders, ParagraphProperties, RunFitText, RunFonts, RunProperties, Spacing, TabStop,
    TableBorders, TableCellMargins, TableStyleCellFormat, TableStyleCondition,
    TableStyleConditionalFormat, TableStyleDisplay, TableStyleFirstRow, TableStyleIndentation,
    TableStyleIndentationType, TableStyleTextFormat,
};
use crate::numbering::NumberingPart;
use crate::parser::{parse_character_spacing_points, parse_text_position_points, DocumentParser};
use quick_xml::events::{BytesStart, Event};
use quick_xml::Reader;
use serde::{Deserialize, Serialize};
use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

type ParseResult<T> = Result<T, Box<dyn std::error::Error>>;

#[derive(Default)]
struct StyleParseState {
    in_supported_style: bool,
    in_paragraph_style: bool,
    in_custom_style: bool,
    in_character_style: bool,
    /// Inside a `w:style w:type="table"`, whose own `w:pPr` cell paragraphs
    /// inherit.
    in_table_style: bool,
    /// Inside a table style's `w:tblStylePr`, which applies to some cells only.
    in_table_style_conditional: bool,
    /// Inside a paragraph style's `w:pPr`, or a table style's own one.
    in_paragraph_properties: bool,
    in_numbering_properties: bool,
    in_paragraph_border: bool,
    in_tabs: bool,
    in_style_run_properties: bool,
    in_stylistic_sets: bool,
    in_doc_defaults: bool,
    in_doc_default_run_properties: bool,
    in_doc_default_paragraph_properties: bool,
}

/// Parsed representation of `word/styles.xml`. This structure currently
/// focuses on paragraph styles so that numbering inherited from styles is
/// preserved even when a paragraph omits `<w:numPr>`.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct StylesPart {
    paragraph_styles: HashMap<String, StyleDefinition>,
    /// Paragraph styles in XML order, for last-declared default precedence.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    paragraph_style_order: Vec<String>,
    #[serde(skip)]
    default_paragraph_style_id_cache: std::sync::OnceLock<Option<String>>,
    #[serde(skip)]
    default_cell_runs_are_plain_cache: std::sync::OnceLock<bool>,
    #[serde(skip)]
    hides_text_cache: std::sync::OnceLock<bool>,
    character_styles: HashMap<String, StyleDefinition>,
    /// Table styles, for the paragraph properties they give cell paragraphs.
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    table_paragraph_styles: HashMap<String, StyleDefinition>,
    #[serde(skip)]
    table_cell_margin_styles: HashMap<String, TableCellMarginStyleDefinition>,
    table_styles: HashMap<String, TableStyleDefinition>,
    table_style_order: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    doc_default_run_properties: Option<RunProperties>,
    /// `w:docDefaults/w:pPrDefault/w:pPr`: document-wide paragraph defaults
    /// (indent / spacing / alignment). Applied below every named style.
    #[serde(skip_serializing_if = "Option::is_none")]
    doc_default_paragraph_properties: Option<ParagraphProperties>,
    /// Numbering instances' levels that have no `w:ind`.
    #[serde(skip)]
    levels_without_indent: HashSet<(String, u32)>,
    /// Ids of the paragraph styles named `Normal`, in document order.
    #[serde(skip)]
    normal_named_paragraph_styles: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq)]
struct TableCellMarginStyleDefinition {
    based_on: Option<String>,
    margins: Option<TableCellMargins>,
}

/// Public gallery entry for one package-local table style.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct TableStyleInfo {
    pub style_id: String,
    pub name: String,
    pub display: TableStyleDisplay,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
struct TableStyleDefinition {
    style_id: String,
    name: Option<String>,
    #[serde(default)]
    is_custom: bool,
    based_on: Option<String>,
    /// `w:default="1"`: the style Word applies to tables without `w:tblStyle`.
    is_default: bool,
    display: TableStyleDisplay,
}

fn is_word_normal_table_style(style: &TableStyleDefinition) -> bool {
    if crate::word_platform::word_layout_platform()
        == crate::word_platform::WordLayoutPlatform::Windows
    {
        // Word recognizes the built-in by its name and customStyle flag;
        // the package-local style id alone does not select its behavior.
        return !style.is_custom
            && style
                .name
                .as_deref()
                .is_some_and(|name| normalize_style_lookup_key(name) == "normaltable");
    }
    std::iter::once(style.style_id.as_str())
        .chain(style.name.as_deref())
        .map(normalize_style_lookup_key)
        .any(|key| matches!(key.as_str(), "tablenormal" | "normaltable"))
}

/// Word's size for text no level of the style cascade sizes.
const WORD_UNSET_FONT_SIZE_PT: f32 = 10.0;

#[allow(clippy::too_many_arguments)]
/// See [`StylesPart::word_default`].
const WORD_DEFAULT_STYLES_XML: &str = r#"<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:docDefaults><w:rPrDefault><w:rPr><w:rFonts w:ascii="游明朝" w:eastAsia="游明朝" w:hAnsi="游明朝" w:cs="Times New Roman"/><w:kern w:val="2"/><w:sz w:val="21"/><w:szCs w:val="22"/><w:lang w:val="en-US" w:eastAsia="ja-JP" w:bidi="ar-SA"/></w:rPr></w:rPrDefault><w:pPrDefault/></w:docDefaults><w:style w:type="paragraph" w:default="1" w:styleId="a"><w:name w:val="Normal"/><w:qFormat/><w:pPr><w:widowControl w:val="0"/><w:jc w:val="both"/></w:pPr></w:style><w:style w:type="character" w:default="1" w:styleId="a0"><w:name w:val="Default Paragraph Font"/><w:uiPriority w:val="1"/><w:semiHidden/><w:unhideWhenUsed/></w:style><w:style w:type="table" w:default="1" w:styleId="a1"><w:name w:val="Normal Table"/><w:uiPriority w:val="99"/><w:semiHidden/><w:unhideWhenUsed/><w:tblPr><w:tblInd w:w="0" w:type="dxa"/><w:tblCellMar><w:top w:w="0" w:type="dxa"/><w:left w:w="108" w:type="dxa"/><w:bottom w:w="0" w:type="dxa"/><w:right w:w="108" w:type="dxa"/></w:tblCellMar></w:tblPr></w:style></w:styles>"#;

/// Compares the parsed cascade. The lazily filled default-style lookup is a
/// cache of the other fields, so it takes no part.
impl PartialEq for StylesPart {
    fn eq(&self, other: &Self) -> bool {
        let Self {
            paragraph_styles,
            paragraph_style_order,
            default_paragraph_style_id_cache: _,
            default_cell_runs_are_plain_cache: _,
            hides_text_cache: _,
            character_styles,
            table_paragraph_styles,
            table_cell_margin_styles,
            table_styles,
            table_style_order,
            doc_default_run_properties,
            doc_default_paragraph_properties,
            levels_without_indent,
            normal_named_paragraph_styles,
        } = self;
        *paragraph_styles == other.paragraph_styles
            && *paragraph_style_order == other.paragraph_style_order
            && *character_styles == other.character_styles
            && *table_paragraph_styles == other.table_paragraph_styles
            && *table_cell_margin_styles == other.table_cell_margin_styles
            && *table_styles == other.table_styles
            && *table_style_order == other.table_style_order
            && *doc_default_run_properties == other.doc_default_run_properties
            && *doc_default_paragraph_properties == other.doc_default_paragraph_properties
            && *levels_without_indent == other.levels_without_indent
            && *normal_named_paragraph_styles == other.normal_named_paragraph_styles
    }
}

/// Adds `id` at the end of document order. Reading a part again, as an edit
/// that adds a style does, lists each id once.
fn push_last(order: &mut Vec<String>, id: &str) {
    order.retain(|other| other != id);
    order.push(id.to_owned());
}

impl StylesPart {
    /// Whether this part is `base` with zero or more styles added: every
    /// style of `base` is defined as it was there, and the document defaults
    /// and the default paragraph style are the same.
    pub fn only_adds_styles_to(&self, base: &Self) -> bool {
        fn holds<V: PartialEq>(all: &HashMap<String, V>, some: &HashMap<String, V>) -> bool {
            some.iter().all(|(id, style)| all.get(id) == Some(style))
        }
        fn in_order(all: &[String], some: &[String]) -> bool {
            let mut all = all.iter();
            some.iter().all(|id| all.any(|other| other == id))
        }
        holds(&self.paragraph_styles, &base.paragraph_styles)
            && holds(&self.character_styles, &base.character_styles)
            && holds(&self.table_paragraph_styles, &base.table_paragraph_styles)
            && holds(
                &self.table_cell_margin_styles,
                &base.table_cell_margin_styles,
            )
            && holds(&self.table_styles, &base.table_styles)
            && in_order(&self.paragraph_style_order, &base.paragraph_style_order)
            && in_order(&self.table_style_order, &base.table_style_order)
            && self.doc_default_run_properties == base.doc_default_run_properties
            && self.doc_default_paragraph_properties == base.doc_default_paragraph_properties
            && self.levels_without_indent == base.levels_without_indent
            && self.normal_named_paragraph_styles == base.normal_named_paragraph_styles
            && self.default_paragraph_style_id() == base.default_paragraph_style_id()
    }

    /// Creates an empty `StylesPart`. Useful when the package omits
    /// `word/styles.xml` but we still want a neutral default to avoid
    /// conditional logic downstream.
    pub fn new() -> Self {
        Self::default()
    }

    /// Parses a style definition part from raw XML text.
    /// The styles Word uses for a package without `styles.xml`: Japanese
    /// Word's built-in Normal. Every script runs in 游明朝 10.5 pt with
    /// kerning, and the Normal paragraph is justified without widow control.
    /// Word for Mac sets the text of underline-kinds.docx and
    /// header-footer-sections.docx, which have no styles part, this way; the
    /// spec's Times New Roman 10 pt fallback measured every line wider.
    pub fn word_default() -> Self {
        Self::from_xml(WORD_DEFAULT_STYLES_XML).expect("built-in styles parse")
    }

    /// Windows Word 16.0.19127 leaves unstyled paragraphs left aligned.
    /// Keep the Mac Normal defaults separate: importing its justification
    /// stretches wrapped CJK lines in packages that have no styles part.
    pub fn word_default_windows() -> Self {
        let mut styles = Self::word_default();
        // With neither styles part present, Windows keeps an omitted table
        // indentation. An authored Normal Table definition instead selects
        // the built-in zero; do not invent that authored declaration here.
        for style in styles.table_styles.values_mut() {
            if is_word_normal_table_style(style) {
                style.display.indentation = None;
            }
        }
        for style in styles
            .paragraph_styles
            .values_mut()
            .filter(|style| style.is_default)
        {
            if let Some(properties) = style.paragraph_properties.as_mut() {
                properties.alignment = Some("left".into());
            }
        }
        styles
    }

    /// Apply Word's built-in run defaults when a present styles part omits
    /// `rPrDefault`, and `w:sz`'s own 10pt default (§17.3.2.38) when it has one
    /// without a size. This is a load-time fallback, not authored formatting:
    /// what the defaults do set and all paragraph styles stay intact.
    pub fn inherit_missing_word_run_defaults(&mut self) {
        match self.doc_default_run_properties.as_mut() {
            Some(defaults) => {
                defaults.font_size.get_or_insert(WORD_UNSET_FONT_SIZE_PT);
            }
            None => {
                self.doc_default_run_properties = Self::word_default().doc_default_run_properties;
            }
        }
    }

    /// XML for the implicit styles used when a package has no styles part.
    /// Editors creating that part must retain these defaults for existing text.
    pub fn word_default_xml() -> &'static str {
        WORD_DEFAULT_STYLES_XML
    }

    /// XML matching the implicit Normal used by the active Word platform.
    pub fn word_default_xml_for_platform() -> String {
        if crate::word_platform::word_layout_platform()
            == crate::word_platform::WordLayoutPlatform::Windows
        {
            WORD_DEFAULT_STYLES_XML.replace("<w:jc w:val=\"both\"/>", "<w:jc w:val=\"left\"/>")
        } else {
            WORD_DEFAULT_STYLES_XML.to_owned()
        }
    }

    pub fn from_xml(xml: &str) -> ParseResult<Self> {
        let mut part = Self::new();
        part.parse(xml)?;
        Ok(part)
    }

    /// Windows retains the built-in default table style from the effects
    /// part if the primary part does not define it. Custom table styles in
    /// that copy are not substituted for missing primary definitions.
    /// Keep ordinary parse/reparse replacement semantics unchanged.
    pub fn parse_with_windows_table_fallback(&mut self, xml: &str) -> ParseResult<()> {
        let fallback = self
            .table_style_order
            .iter()
            .filter_map(|id| self.table_styles.get(id))
            .find(|style| is_word_normal_table_style(style))
            .cloned();
        let fallback_margins = fallback
            .as_ref()
            .and_then(|style| self.table_cell_margin_styles.get(&style.style_id).cloned());
        self.parse(xml)?;
        if let Some(style) = fallback {
            let primary_is_authoritative = crate::word_platform::word_layout_platform()
                == crate::word_platform::WordLayoutPlatform::Windows
                && self.table_styles.contains_key(&style.style_id);
            if !primary_is_authoritative
                && !self.table_styles.values().any(is_word_normal_table_style)
            {
                if let Some(margins) = fallback_margins {
                    self.table_cell_margin_styles
                        .insert(style.style_id.clone(), margins);
                }
                // An authored custom default must precede the fallback.
                self.table_style_order.push(style.style_id.clone());
                self.table_styles.insert(style.style_id.clone(), style);
            }
        }
        Ok(())
    }

    /// Parses style information and stores the result in `self`.
    pub fn parse(&mut self, xml: &str) -> ParseResult<()> {
        self.default_paragraph_style_id_cache.take();
        self.default_cell_runs_are_plain_cache.take();
        self.hides_text_cache.take();
        let mut reader = Reader::from_str(xml);
        reader.config_mut().trim_text(true);

        let mut current_style: Option<StyleDefinition> = None;
        let mut state = StyleParseState::default();
        let mut current_table_margins = None;
        let mut in_cell_margins = false;
        let mut table_cell_margin_styles = HashMap::new();
        let mut table_state = TableStyleParseState::default();
        let mut table_styles = HashMap::new();
        let mut table_style_order = Vec::new();

        loop {
            match reader.read_event() {
                Ok(Event::Start(ref e)) => {
                    if matches!(e.name().as_ref(), b"w14:glow" | b"w14:textOutline")
                        && (state.in_style_run_properties || state.in_doc_default_run_properties)
                    {
                        let (color, alpha, _) =
                            DocumentParser::parse_text_effect(&mut reader, e.name().as_ref())?;
                        apply_to_active_run_properties(self, &mut current_style, &state, |props| {
                            DocumentParser::apply_visual_text_effect(
                                props,
                                e,
                                color.as_deref(),
                                alpha,
                            );
                        });
                        continue;
                    }
                    self.handle_start_event(e, &mut current_style, &mut state);
                    if e.name().as_ref() == b"w:style" {
                        initialize_table_style_metadata(
                            current_style.as_ref().filter(|_| state.in_table_style),
                            state.in_custom_style,
                            &mut current_table_margins,
                            &mut in_cell_margins,
                            &mut table_state,
                        );
                    }
                    handle_table_cell_margin_style_start(
                        e,
                        &mut current_table_margins,
                        &mut in_cell_margins,
                    );
                    handle_table_style_start(e, &mut table_state);
                    table_state
                        .path
                        .push(TableStyleAncestor::from_name(e.name().as_ref()));
                }
                Ok(Event::Empty(ref e)) => {
                    self.handle_start_event(e, &mut current_style, &mut state);
                    if e.name().as_ref() == b"w:style" {
                        initialize_table_style_metadata(
                            current_style.as_ref().filter(|_| state.in_table_style),
                            state.in_custom_style,
                            &mut current_table_margins,
                            &mut in_cell_margins,
                            &mut table_state,
                        );
                    }
                    self.handle_end_event(e.name().as_ref(), &mut current_style, &mut state);
                    handle_table_cell_margin_style_start(
                        e,
                        &mut current_table_margins,
                        &mut in_cell_margins,
                    );
                    handle_table_style_start(e, &mut table_state);
                    finish_table_style_element(
                        e.name().as_ref(),
                        &mut table_state,
                        &mut table_styles,
                        &mut table_style_order,
                    );
                }
                Ok(Event::End(ref e)) => {
                    self.handle_end_event(e.name().as_ref(), &mut current_style, &mut state);
                    match e.name().as_ref() {
                        b"w:tblCellMar" => in_cell_margins = false,
                        b"w:style" => {
                            if let Some((style_id, definition)) = current_table_margins.take() {
                                table_cell_margin_styles.insert(style_id, definition);
                            }
                            in_cell_margins = false;
                        }
                        _ => {}
                    }
                    finish_table_style_element(
                        e.name().as_ref(),
                        &mut table_state,
                        &mut table_styles,
                        &mut table_style_order,
                    );
                    table_state.path.pop();
                }
                Ok(Event::Eof) => break,
                Err(err) => return Err(format!("Styles XML parsing error: {err}").into()),
                _ => {}
            }
        }

        self.merge_duplicate_normal_styles();
        // Previously the table passes only ran after the main parse succeeded.
        // Keep their old values on XML errors, including when reusing this part.
        self.table_cell_margin_styles = table_cell_margin_styles;
        self.table_styles = table_styles;
        self.table_style_order = table_style_order;
        Ok(())
    }

    /// Word keys its built-in Normal style by name: when several paragraph
    /// styles are named `Normal`, the last definition is the one Word uses,
    /// for paragraphs without a style and for every one of those style ids.
    fn merge_duplicate_normal_styles(&mut self) {
        let Some((last_id, earlier_ids)) = self.normal_named_paragraph_styles.split_last() else {
            return;
        };
        let Some(last) = self.paragraph_styles.get(last_id).cloned() else {
            return;
        };
        for id in earlier_ids.iter().filter(|id| *id != last_id) {
            let Some(style) = self.paragraph_styles.get_mut(id) else {
                continue;
            };
            *style = StyleDefinition {
                style_id: style.style_id.clone(),
                is_default: style.is_default,
                based_on: last.based_on.clone().filter(|based_on| based_on != id),
                ..last.clone()
            };
        }
    }

    /// Resolves `w:tblCellMar` through a table style's `w:basedOn` chain.
    /// Direct table formatting is applied later by `WordDocument`, after the
    /// package-local style has been materialized onto the parsed table model.
    pub fn resolve_table_cell_margins(&self, style_id: &str) -> Option<TableCellMargins> {
        self.resolve_table_cell_margins_by_id(style_id, &mut HashSet::new())
    }

    fn resolve_table_cell_margins_by_id(
        &self,
        style_id: &str,
        visited: &mut HashSet<String>,
    ) -> Option<TableCellMargins> {
        if !visited.insert(style_id.to_string()) {
            return None;
        }
        let definition = self.table_cell_margin_styles.get(style_id)?;
        let inherited = definition
            .based_on
            .as_deref()
            .and_then(|parent| self.resolve_table_cell_margins_by_id(parent, visited));
        match (inherited, definition.margins.clone()) {
            (Some(parent), Some(child)) => Some(merge_table_cell_margins(parent, child)),
            (parent, child) => child.or(parent),
        }
    }

    /// Resolves a table style token by exact id and then normalized display
    /// name. The returned id is always the package-local `w:styleId`.
    pub fn resolve_table_style_id<'a>(&'a self, requested: &'a str) -> Option<&'a str> {
        let trimmed = requested.trim();
        if trimmed.is_empty() {
            return None;
        }
        if let Some(style) = self.table_styles.get(trimmed) {
            return Some(style.style_id.as_str());
        }
        let requested_key = normalize_style_lookup_key(trimmed);
        self.table_style_order
            .iter()
            .filter_map(|style_id| self.table_styles.get(style_id))
            .find(|style| {
                normalize_style_lookup_key(&style.style_id) == requested_key
                    || style
                        .name
                        .as_deref()
                        .map(normalize_style_lookup_key)
                        .as_deref()
                        == Some(requested_key.as_str())
            })
            .map(|style| style.style_id.as_str())
    }

    /// The id of the style a table whose `w:tblStyle` is `named` shows: the
    /// style with exactly that id, or the package's default table style. Word
    /// does not look a `w:tblStyle` up by the style's name.
    pub fn table_style_id_in_use(&self, named: Option<&str>) -> Option<&str> {
        named
            .and_then(|id| self.table_styles.get(id.trim()))
            .map(|style| style.style_id.as_str())
            .or_else(|| self.default_table_style_id())
    }

    /// What [`Self::table_style_id_in_use`] shows.
    pub fn table_style_in_use(&self, named: Option<&str>) -> Option<TableStyleDisplay> {
        named
            .filter(|id| self.table_styles.contains_key(id.trim()))
            .and_then(|id| self.resolve_table_style(id))
            .or_else(|| self.default_table_style())
    }

    /// Returns the id of the table style marked `w:default="1"` ("Normal
    /// Table" in Word's own packages). Word applies it to every table that
    /// carries no `w:tblStyle`; its `w:tblCellMar` (0 / 108 / 0 / 108 dxa) is
    /// what gives a Word-inserted table zero vertical cell padding.
    pub fn default_table_style_id(&self) -> Option<&str> {
        self.table_style_order
            .iter()
            .filter_map(|style_id| self.table_styles.get(style_id))
            .find(|style| style.is_default)
            .map(|style| style.style_id.as_str())
    }

    /// Returns the basedOn-resolved display values of the default table style.
    pub fn default_table_style(&self) -> Option<TableStyleDisplay> {
        let style_id = self.default_table_style_id()?;
        self.resolve_table_style_by_id(style_id, &mut HashSet::new())
            .map(|(_, display)| display)
    }

    /// Returns the basedOn-resolved display values for a table style.
    pub fn resolve_table_style(&self, requested: &str) -> Option<TableStyleDisplay> {
        let style_id = self.resolve_table_style_id(requested)?;
        self.resolve_table_style_by_id(style_id, &mut HashSet::new())
            .map(|(_, display)| display)
    }

    /// Enumerates table styles in styles.xml document order for a host gallery.
    /// Normal Table stays resolvable and the default for unstyled tables, but
    /// is not offered as a gallery entry.
    pub fn table_style_infos(&self) -> Vec<TableStyleInfo> {
        self.table_style_order
            .iter()
            .filter_map(|style_id| {
                let definition = self.table_styles.get(style_id)?;
                // Japanese Word localizes the built-in id (`a1`) but keeps the
                // English built-in name in `w:name`, so check both.
                let is_normal_table = std::iter::once(style_id.as_str())
                    .chain(definition.name.as_deref())
                    .map(normalize_style_lookup_key)
                    .any(|key| matches!(key.as_str(), "tablenormal" | "normaltable"));
                if is_normal_table {
                    return None;
                }
                let (_, display) = self.resolve_table_style_by_id(style_id, &mut HashSet::new())?;
                Some(TableStyleInfo {
                    style_id: style_id.clone(),
                    name: definition.name.clone().unwrap_or_else(|| style_id.clone()),
                    display,
                })
            })
            .collect()
    }

    fn resolve_table_style_by_id(
        &self,
        style_id: &str,
        visited: &mut HashSet<String>,
    ) -> Option<(String, TableStyleDisplay)> {
        if !visited.insert(style_id.to_string()) {
            return None;
        }
        let definition = self.table_styles.get(style_id)?;
        let mut display = definition.display.clone();
        if let Some(parent_id) = definition.based_on.as_deref() {
            if let Some((_, parent)) = self.resolve_table_style_by_id(parent_id, visited) {
                display = merge_table_style_display(parent, display);
            }
        }
        if crate::word_platform::word_layout_platform()
            == crate::word_platform::WordLayoutPlatform::Windows
            && is_word_normal_table_style(definition)
        {
            let margins = display
                .cell_margins
                .get_or_insert_with(TableCellMargins::default);
            if margins.left.is_none() && margins.start.is_none() {
                margins.left = Some(5.4);
            }
            if margins.right.is_none() && margins.end.is_none() {
                margins.right = Some(5.4);
            }
        }
        Some((style_id.to_string(), display))
    }

    /// Looks up numbering metadata attached to a paragraph style, following
    /// `basedOn` links until a numbering definition is found or the chain
    /// terminates.
    pub fn resolve_numbering(&self, style_id: &str) -> Option<Numbering> {
        let mut current = Some(self.paragraph_style_or_default(style_id));
        // A basedOn chain can visit at most this many distinct definitions.
        // Bound cycles without allocating a visited set for every paragraph.
        for _ in 0..self.paragraph_styles.len() {
            let Some(id) = current else { break };

            if let Some(style) = self.paragraph_styles.get(id) {
                if let Some(numbering) = style.numbering.as_ref() {
                    // Word treats an empty numPr as absent, so basedOn still
                    // supplies numbering. A nonempty numPr remains an override.
                    if numbering.id.is_some() || numbering.level.is_some() {
                        return Some(numbering.clone());
                    }
                }
                current = style.based_on.as_deref();
            } else {
                break;
            }
        }

        None
    }

    /// Whether the list level `numbering` names sets an indent.
    pub fn numbering_sets_indent(&self, numbering: &Numbering) -> bool {
        numbering.id.as_ref().is_none_or(|id| {
            !self
                .levels_without_indent
                .contains(&(id.clone(), numbering.level.unwrap_or(0)))
        })
    }

    /// The indent of the list level a style numbers its paragraphs with
    /// replaces the one the style inherits: Word for Mac 16.118 sets a style
    /// with `w:numPr`, based on one with a `w:left`, at the level's
    /// `w:left`. An indent the style or one based on it sets stays.
    pub fn drop_indent_the_style_numbering_replaces(&self, style_id: &str, indent: &mut Indent) {
        if self
            .resolve_numbering(style_id)
            .is_none_or(|numbering| !self.numbering_sets_indent(&numbering))
        {
            return;
        }
        let (mut left, mut first_line) = (false, false);
        let mut current = Some(self.paragraph_style_or_default(style_id));
        for _ in 0..self.paragraph_styles.len() {
            let Some(style) = current.and_then(|id| self.paragraph_styles.get(id)) else {
                return;
            };
            if let Some(own) = style
                .paragraph_properties
                .as_ref()
                .and_then(|props| props.indent.as_ref())
            {
                left |= own.left.is_some()
                    || own.start.is_some()
                    || own.left_chars.is_some()
                    || own.start_chars.is_some();
                first_line |= own.first_line.is_some()
                    || own.hanging.is_some()
                    || own.first_line_chars.is_some()
                    || own.hanging_chars.is_some();
            }
            if style
                .numbering
                .as_ref()
                .is_some_and(|numbering| numbering.id.is_some() || numbering.level.is_some())
            {
                break;
            }
            current = style.based_on.as_deref();
        }
        if !left {
            indent.left = None;
            indent.start = None;
            indent.left_chars = None;
            indent.start_chars = None;
        }
        if !first_line {
            indent.first_line = None;
            indent.hanging = None;
            indent.first_line_chars = None;
            indent.hanging_chars = None;
        }
    }

    /// `style_id` when the document defines it as a paragraph style, else
    /// the default paragraph style: a `w:pStyle` naming a style that does
    /// not exist formats the paragraph with the default paragraph style
    /// (ECMA-376 §17.3.1.27), as Word does. Resolved as no style, such a
    /// paragraph lost the default style's alignment and spacing on reload
    /// while the editor, applying it, gave them.
    fn paragraph_style_or_default<'a>(&'a self, style_id: &'a str) -> &'a str {
        if self.paragraph_styles.contains_key(style_id) {
            return style_id;
        }
        self.default_paragraph_style_id().unwrap_or(style_id)
    }

    /// Returns the paragraph style id Word treats as the default style.
    pub fn default_paragraph_style_id(&self) -> Option<&str> {
        self.default_paragraph_style_id_cache
            .get_or_init(|| {
                self.paragraph_style_order
                    .iter()
                    .rev()
                    .filter_map(|id| self.paragraph_styles.get(id))
                    .find(|style| style.is_default)
                    .map(|style| style.style_id.as_str())
                    // Older serialized metadata has no XML order. Retain its default
                    // rather than dropping all default formatting on restoration.
                    .or_else(|| {
                        self.paragraph_styles
                            .values()
                            .find(|style| style.is_default)
                            .map(|style| style.style_id.as_str())
                    })
                    .or_else(|| {
                        self.paragraph_styles
                            .get("Normal")
                            .map(|style| style.style_id.as_str())
                    })
                    .map(str::to_owned)
            })
            .as_deref()
    }

    /// Resolves a paragraph style token supplied by UI/API callers to the
    /// actual `w:styleId` used by the document. Word's localized built-in
    /// styles can use compact IDs such as `1` while their `<w:name>` remains
    /// `heading 1`, so callers should not have to know the package-local ID.
    pub fn resolve_paragraph_style_id<'a>(&'a self, requested: &'a str) -> Option<&'a str> {
        let trimmed = requested.trim();
        if trimmed.is_empty() {
            return None;
        }
        if let Some(style) = self.paragraph_styles.get(trimmed) {
            return Some(style.style_id.as_str());
        }

        let requested_key = normalize_style_lookup_key(trimmed);
        if requested_key.is_empty() {
            return None;
        }
        self.paragraph_styles
            .values()
            .find(|style| {
                normalize_style_lookup_key(&style.style_id) == requested_key
                    || style
                        .name
                        .as_deref()
                        .map(normalize_style_lookup_key)
                        .as_deref()
                        == Some(requested_key.as_str())
            })
            .map(|style| style.style_id.as_str())
    }

    /// Resolves a character style the same way [`Self::resolve_paragraph_style_id`]
    /// resolves a paragraph one: by `w:styleId` first, then by the normalized
    /// `w:name`.
    ///
    /// Callers usually hold what the gallery showed them, which is the display
    /// name; `w:styleId` is frequently an opaque token (`a3`).
    pub fn resolve_character_style_id<'a>(&'a self, requested: &'a str) -> Option<&'a str> {
        let trimmed = requested.trim();
        if trimmed.is_empty() {
            return None;
        }
        if let Some(style) = self.character_styles.get(trimmed) {
            return Some(style.style_id.as_str());
        }

        let requested_key = normalize_style_lookup_key(trimmed);
        if requested_key.is_empty() {
            return None;
        }
        self.character_styles
            .values()
            .find(|style| {
                normalize_style_lookup_key(&style.style_id) == requested_key
                    || style
                        .name
                        .as_deref()
                        .map(normalize_style_lookup_key)
                        .as_deref()
                        == Some(requested_key.as_str())
            })
            .map(|style| style.style_id.as_str())
    }

    pub fn doc_default_font_size(&self) -> Option<f32> {
        self.doc_default_run_properties
            .as_ref()
            .and_then(|props| props.font_size)
    }

    pub fn doc_default_paragraph_properties(&self) -> Option<&ParagraphProperties> {
        self.doc_default_paragraph_properties.as_ref()
    }

    pub fn doc_default_run_properties(&self) -> Option<&RunProperties> {
        self.doc_default_run_properties.as_ref()
    }

    pub fn resolve_paragraph_properties(&self, style_id: &str) -> Option<ParagraphProperties> {
        Self::resolve_style_paragraph_properties(
            &self.paragraph_styles,
            self.paragraph_style_or_default(style_id),
        )
    }

    /// The paragraph properties (`w:pPr`, outside any `w:tblStylePr`) a table
    /// style gives the paragraphs in its cells, `w:basedOn` chain included.
    pub fn resolve_table_paragraph_properties(
        &self,
        style_id: &str,
    ) -> Option<ParagraphProperties> {
        Self::resolve_style_paragraph_properties(&self.table_paragraph_styles, style_id)
    }

    fn resolve_style_paragraph_properties(
        styles: &HashMap<String, StyleDefinition>,
        style_id: &str,
    ) -> Option<ParagraphProperties> {
        let mut current = Some(style_id);
        // Most styles have only a few ancestors. Keep those chains on the
        // stack, and retain hash-based cycle detection for longer chains.
        let mut inline_chain: [Option<&StyleDefinition>; 8] = [None; 8];
        let mut inline_len = 0;

        while let Some(id) = current {
            if inline_len == inline_chain.len() {
                return Self::resolve_long_style_paragraph_properties(styles, id, &inline_chain);
            }
            let Some(style) = styles.get(id) else {
                break;
            };
            // Map entries have stable, distinct addresses while borrowed,
            // regardless of their `style_id` metadata or the lookup key's owner.
            if inline_chain[..inline_len]
                .iter()
                .flatten()
                .any(|seen| std::ptr::eq(*seen, style))
            {
                break;
            }
            inline_chain[inline_len] = Some(style);
            inline_len += 1;
            current = style.based_on.as_deref();
        }

        Self::merge_paragraph_style_chain(
            inline_chain[..inline_len].iter().rev().flatten().copied(),
        )
    }

    fn resolve_long_style_paragraph_properties<'a>(
        styles: &'a HashMap<String, StyleDefinition>,
        style_id: &'a str,
        prefix: &[Option<&'a StyleDefinition>],
    ) -> Option<ParagraphProperties> {
        // Hash entry identities rather than style names, using the same
        // stable-entry invariant as the inline cycle check. Never dereference
        // these pointers; the borrowed map owns every entry for the whole call.
        let mut visited: HashSet<*const StyleDefinition> = prefix
            .iter()
            .flatten()
            .map(|style| *style as *const StyleDefinition)
            .collect();
        let mut chain: Vec<&StyleDefinition> = prefix.iter().flatten().copied().collect();
        let mut current = Some(style_id);
        while let Some(id) = current {
            let Some(style) = styles.get(id) else {
                break;
            };
            if !visited.insert(style as *const StyleDefinition) {
                break;
            }
            chain.push(style);
            current = style.based_on.as_deref();
        }
        Self::merge_paragraph_style_chain(chain.into_iter().rev())
    }

    fn merge_paragraph_style_chain<'a>(
        chain: impl Iterator<Item = &'a StyleDefinition>,
    ) -> Option<ParagraphProperties> {
        let mut resolved = ParagraphProperties::default();
        let mut has_any = false;
        for style in chain {
            if let Some(paragraph_props) = style.paragraph_properties.as_ref() {
                merge_paragraph_properties_override(&mut resolved, paragraph_props);
                has_any = true;
            }
        }
        if has_any {
            Some(resolved)
        } else {
            None
        }
    }

    /// How many styles the part defines; a command that adds one changes it.
    pub fn style_count(&self) -> usize {
        self.paragraph_styles.len() + self.character_styles.len() + self.table_styles.len()
    }

    /// Composes a paragraph style's based-on chain. Toggle fields represent
    /// parity within that chain; use `resolve_effective_run_properties` for
    /// absolute formatting after defaults, character styles and direct values.
    pub fn resolve_run_properties(&self, style_id: &str) -> Option<RunProperties> {
        self.resolve_style_run_properties(
            self.paragraph_style_or_default(style_id),
            &self.paragraph_styles,
        )
    }

    /// Composes a character style's based-on chain, retaining toggle parity.
    pub fn resolve_character_run_properties(&self, style_id: &str) -> Option<RunProperties> {
        self.resolve_style_run_properties(style_id, &self.character_styles)
    }

    /// Resolves the effective run properties for text in a paragraph using
    /// Word's style cascade: document defaults, paragraph style, character
    /// style, then direct run formatting. Toggle properties declared in styles
    /// invert the inherited state; direct formatting sets an absolute state.
    pub fn resolve_effective_run_properties(
        &self,
        paragraph_style_id: Option<&str>,
        direct: Option<&RunProperties>,
    ) -> Option<RunProperties> {
        let mut resolved = RunProperties::default();
        let mut has_any = false;

        if let Some(defaults) = self.doc_default_run_properties() {
            merge_run_properties_override(&mut resolved, defaults);
            has_any = true;
        }

        let paragraph_style_id = paragraph_style_id.or_else(|| self.default_paragraph_style_id());
        if let Some(paragraph_props) =
            paragraph_style_id.and_then(|style_id| self.resolve_run_properties(style_id))
        {
            merge_style_run_properties(&mut resolved, &paragraph_props);
            self.keep_default_toggles(&mut resolved, &paragraph_props);
            has_any = true;
        }

        if let Some(character_props) = direct
            .and_then(|props| props.style.as_deref())
            .and_then(|style_id| self.resolve_character_run_properties(style_id))
        {
            merge_style_run_properties(&mut resolved, &character_props);
            self.keep_default_toggles(&mut resolved, &character_props);
            has_any = true;
        }

        if let Some(direct) = direct {
            merge_run_properties_override(&mut resolved, direct);
            resolved.style = direct.style.clone();
            has_any = true;
        }

        // Guide runs are not editable paragraph runs, but their rStyle still
        // refers to the same character-style catalogue. Keep ruby's own size
        // fallback: paragraph/doc-default sizes must not overwrite w:hps.
        if let Some(ruby) = resolved.ruby.as_mut() {
            for run in &mut ruby.guide_runs {
                let Some(direct) = run.properties.as_deref() else {
                    continue;
                };
                let Some(mut properties) = direct
                    .style
                    .as_deref()
                    .and_then(|id| self.resolve_character_run_properties(id))
                else {
                    continue;
                };
                merge_run_properties_override(&mut properties, direct);
                properties.style = direct.style.clone();
                run.properties = Some(Box::new(properties));
            }
        }
        has_any.then_some(resolved)
    }

    /// The document default of a toggle property is no level of its own: a style that repeats it changes nothing, and one that
    /// differs from it switches the text. [`merge_style_run_properties`] has
    /// just switched `resolved` by every toggle `style` turns on, so switch it
    /// once more for each toggle the defaults turn on.
    #[inline]
    fn keep_default_toggles(&self, resolved: &mut RunProperties, style: &RunProperties) {
        if let Some(defaults) = self.doc_default_run_properties() {
            if run_toggles_any_on(defaults) {
                switch_default_toggles(resolved, style, defaults);
            }
        }
    }

    /// Whether neither the document defaults nor the default paragraph style
    /// give a table cell's run anything but its font, size, kerning and
    /// language, which loading writes into the run.
    pub fn default_cell_runs_are_plain(&self) -> bool {
        *self.default_cell_runs_are_plain_cache.get_or_init(|| {
            let style = self
                .default_paragraph_style_id()
                .and_then(|id| self.resolve_run_properties(id));
            style.as_ref().is_none_or(run_formatting_is_plain)
                && self
                    .doc_default_run_properties()
                    .is_none_or(run_formatting_is_plain)
        })
    }

    /// Whether the document defaults or any style hide text. Few documents
    /// do, and in the others only a run's own setting hides it.
    pub fn hides_text(&self) -> bool {
        *self.hides_text_cache.get_or_init(|| {
            let says = |properties: Option<&RunProperties>| {
                properties.is_some_and(|it| it.vanish == Some(true) || it.spec_vanish == Some(true))
            };
            says(self.doc_default_run_properties())
                || (self.paragraph_styles.values())
                    .chain(self.character_styles.values())
                    .any(|style| says(style.run_properties.as_ref()))
                || self.table_styles.values().any(|style| {
                    let display = &style.display;
                    display.text.vanish == Some(true)
                        || (display.conditional.values()).any(|it| it.text.vanish == Some(true))
                })
        })
    }

    /// Whether the table style that gives a cell `format` switches the text
    /// that the other styles hide there to shown, and the other way round. As
    /// for them, repeating the document default switches nothing.
    pub fn table_switches_hidden_text(&self, format: &TableStyleCellFormat) -> bool {
        let default = (self.doc_default_run_properties())
            .and_then(|defaults| defaults.vanish)
            .unwrap_or(false);
        (format.text.vanish).is_some_and(|vanish| vanish != default)
    }

    fn resolve_style_run_properties(
        &self,
        style_id: &str,
        styles: &HashMap<String, StyleDefinition>,
    ) -> Option<RunProperties> {
        const INLINE_CHAIN_CAPACITY: usize = 8;

        let mut current = Some(style_id);
        let mut inline_chain: [Option<&StyleDefinition>; INLINE_CHAIN_CAPACITY] =
            [None; INLINE_CHAIN_CAPACITY];
        let mut inline_len = 0;
        let mut overflow_chain = Vec::new();

        while let Some(id) = current {
            // Style inheritance chains are normally only a few entries long.
            // Reuse the inline chain for cycle detection instead of allocating
            // for every run whose formatting is resolved.
            if inline_chain[..inline_len]
                .iter()
                .flatten()
                .copied()
                .chain(overflow_chain.iter().copied())
                .any(|style| style.style_id == id)
            {
                break;
            }
            if let Some(style) = styles.get(id) {
                if inline_len < INLINE_CHAIN_CAPACITY {
                    inline_chain[inline_len] = Some(style);
                    inline_len += 1;
                } else {
                    overflow_chain.push(style);
                }
                current = style.based_on.as_deref();
            } else {
                break;
            }
        }

        if inline_len == 0 {
            return None;
        }

        // Word takes a toggle property from the nearest style of the chain
        // that sets it: a bold style based on a bold one is bold.
        let mut resolved = RunProperties::default();
        let mut has_any = false;
        for style in overflow_chain
            .iter()
            .rev()
            .copied()
            .chain(inline_chain[..inline_len].iter().rev().flatten().copied())
        {
            if let Some(run_props) = style.run_properties.as_ref() {
                merge_run_properties_override(&mut resolved, run_props);
                has_any = true;
            }
        }

        if has_any {
            Some(resolved)
        } else {
            None
        }
    }

    pub fn resolve_font_size(&self, style_id: &str) -> Option<f32> {
        let mut current = Some(style_id);
        let mut visited = HashSet::new();

        while let Some(id) = current {
            if !visited.insert(id) {
                break;
            }
            if let Some(style) = self.paragraph_styles.get(id) {
                if let Some(run_props) = style.run_properties.as_ref() {
                    if let Some(size) = run_props.font_size {
                        return Some(size);
                    }
                }
                current = style.based_on.as_deref();
            } else {
                break;
            }
        }

        None
    }

    /// Returns a style definition for debugging or higher-level inspection.
    pub fn get_style(&self, style_id: &str) -> Option<&StyleDefinition> {
        self.paragraph_styles.get(style_id)
    }

    /// Every paragraph style definition in the part.
    ///
    /// The resolve helpers above answer "what does this style mean"; callers
    /// that have to *name* a style instead — an agent choosing a `style_id` for
    /// `set_paragraph_style`, a UI listing the style gallery — need the
    /// catalogue itself. Order is unspecified (the backing map is unordered),
    /// so sort by whatever key the caller presents.
    pub fn paragraph_style_definitions(&self) -> impl Iterator<Item = &StyleDefinition> {
        self.paragraph_styles.values()
    }

    /// Word looks up a built-in TOC style by its invariant name. Documents
    /// can use numeric IDs or contain duplicate display names, so take the
    /// first matching definition in the package's declaration order.
    pub fn toc_paragraph_style_id(&self, level: u8) -> Option<&str> {
        let name = format!("toc {level}");
        self.paragraph_style_order
            .iter()
            .filter_map(|id| self.paragraph_styles.get(id))
            .find(|style| {
                style
                    .name
                    .as_deref()
                    .is_some_and(|s| s.eq_ignore_ascii_case(&name))
            })
            .map(|style| style.style_id.as_str())
    }

    /// Word keeps the first built-in TOC style's identity but takes a
    /// later definition of its indent when a producer repeats that name.
    /// Numbered entries use both the saved twips and the character count.
    pub fn toc_level_indent(&self, level: u8) -> Option<Indent> {
        let name = format!("toc {level}");
        self.paragraph_style_order.iter().rev().find_map(|id| {
            let style = self.paragraph_styles.get(id)?;
            if !style.name.as_deref()?.eq_ignore_ascii_case(&name) {
                return None;
            }
            Some(
                self.resolve_paragraph_properties(id)
                    .and_then(|p| p.indent)
                    .unwrap_or_default(),
            )
        })
    }

    /// Every character (run) style definition in the part.
    pub fn character_style_definitions(&self) -> impl Iterator<Item = &StyleDefinition> {
        self.character_styles.values()
    }

    /// Character styles that belong in an end-user style gallery. Package
    /// implementation styles remain resolvable by id but are not offered as
    /// ordinary authoring choices.
    pub fn character_style_gallery_definitions(&self) -> impl Iterator<Item = &StyleDefinition> {
        self.character_styles.values().filter(|definition| {
            let gallery_key = normalize_style_lookup_key(&definition.style_id);
            let is_builtin_implementation_style = matches!(
                gallery_key.as_str(),
                "hyperlink" | "followedhyperlink" | "defaultparagraphfont"
            );
            let links_to_paragraph_style = definition
                .linked_style
                .as_deref()
                .is_some_and(|id| self.paragraph_styles.contains_key(id));
            let is_linked_from_paragraph_style = self
                .paragraph_styles
                .values()
                .any(|style| style.linked_style.as_deref() == Some(definition.style_id.as_str()));

            !definition.semi_hidden
                && !is_builtin_implementation_style
                && !links_to_paragraph_style
                && !is_linked_from_paragraph_style
        })
    }

    /// Merges numbering information exposed via `numbering.xml` (`w:pStyle`
    /// entries on numbering levels) into the cached style definitions. This
    /// mirrors docxjs の `prodessNumberings` と同じ役割で、スタイル定義に
    /// `<w:numPr>` が含まれない場合でも段落スタイルに番号付けを付与できる。
    pub fn merge_numbering_from_part(&mut self, numbering_part: &NumberingPart) {
        for instance in numbering_part.numbering_instances.values() {
            let abstract_num = numbering_part.abstract_nums.get(&instance.abstract_num_id);
            {
                for level in (0..9).filter_map(|index| {
                    instance
                        .overrides
                        .get(&index)
                        .and_then(|value| value.level.as_ref())
                        .or_else(|| {
                            abstract_num?
                                .levels
                                .iter()
                                .find(|level| level.ilvl == index)
                        })
                }) {
                    if level.indent.is_none() {
                        self.levels_without_indent
                            .insert((instance.id.clone(), level.ilvl));
                    }
                    if let Some(style_id) = &level.paragraph_style {
                        let style_entry = self
                            .paragraph_styles
                            .entry(style_id.clone())
                            .or_insert_with(|| StyleDefinition {
                                style_id: style_id.clone(),
                                name: None,
                                ..StyleDefinition::default()
                            });
                        let numbering = style_entry.numbering.get_or_insert(Numbering {
                            id: None,
                            level: None,
                        });

                        if numbering.id.is_none() {
                            numbering.id = Some(instance.id.clone());
                        }
                        if numbering.level.is_none() {
                            numbering.level = Some(level.ilvl);
                        }

                        // Numbering 定義側で段落/ランの既定スタイルが指定されている場合、
                        // スタイルに既に情報が無ければ補完しておくと docxjs と同様の見た目になる。
                        if numbering.level.is_some() {
                            if style_entry.paragraph_properties.is_none()
                                && level.paragraph_props.is_some()
                            {
                                style_entry.paragraph_properties = level.paragraph_props.clone();
                            }
                            if style_entry.run_properties.is_none() && level.run_props.is_some() {
                                style_entry.run_properties = level.run_props.clone();
                            }
                        }
                    }
                }
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn handle_start_event(
        &mut self,
        element: &BytesStart,
        current_style: &mut Option<StyleDefinition>,
        state: &mut StyleParseState,
    ) {
        match element.name().as_ref() {
            b"w:style" => {
                let [style_type, style_id, default] =
                    attr_values(element, [b"w:type", b"w:styleId", b"w:default"]);
                let is_default = default.as_deref().map(parse_on_off_value).unwrap_or(false);
                state.in_supported_style = matches!(
                    style_type.as_deref(),
                    Some("paragraph") | Some("character") | Some("table")
                );
                state.in_paragraph_style = matches!(style_type.as_deref(), Some("paragraph"));
                state.in_custom_style = attr_value(element, b"w:customStyle")
                    .as_deref()
                    .map(parse_on_off_value)
                    .unwrap_or(false);
                state.in_character_style = matches!(style_type.as_deref(), Some("character"));
                state.in_table_style = matches!(style_type.as_deref(), Some("table"));
                state.in_table_style_conditional = false;
                state.in_paragraph_properties = false;
                state.in_numbering_properties = false;
                state.in_paragraph_border = false;
                state.in_tabs = false;
                state.in_style_run_properties = false;

                if state.in_supported_style {
                    if let Some(id) = style_id {
                        *current_style = Some(StyleDefinition {
                            style_id: id.into_owned(),
                            name: None,
                            based_on: None,
                            next_style: None,
                            linked_style: None,
                            semi_hidden: false,
                            is_default,
                            numbering: None,
                            paragraph_properties: None,
                            run_properties: None,
                        });
                    } else {
                        *current_style = None;
                        state.in_supported_style = false;
                        state.in_paragraph_style = false;
                        state.in_character_style = false;
                        state.in_table_style = false;
                    }
                } else {
                    *current_style = None;
                }
            }
            b"w:tblStylePr" => {
                state.in_table_style_conditional = state.in_table_style;
            }
            b"w:basedOn" => {
                if state.in_supported_style {
                    if let Some(style) = current_style.as_mut() {
                        style.based_on = attr_value(element, b"w:val").map(Cow::into_owned);
                    }
                }
            }
            b"w:link" => {
                if state.in_supported_style {
                    if let Some(style) = current_style.as_mut() {
                        style.linked_style = attr_value(element, b"w:val").map(Cow::into_owned);
                    }
                }
            }
            b"w:next" => {
                if state.in_supported_style {
                    if let Some(style) = current_style.as_mut() {
                        style.next_style = attr_value(element, b"w:val").map(Cow::into_owned);
                    }
                }
            }
            b"w:semiHidden" => {
                if state.in_supported_style {
                    if let Some(style) = current_style.as_mut() {
                        style.semi_hidden = parse_on_off_attr(element, b"w:val");
                    }
                }
            }
            b"w:name" => {
                if state.in_supported_style {
                    if let Some(style) = current_style.as_mut() {
                        style.name = attr_value(element, b"w:val").map(Cow::into_owned);
                    }
                }
            }
            b"w:pPr" => {
                if state.in_paragraph_style
                    || (state.in_table_style && !state.in_table_style_conditional)
                {
                    state.in_paragraph_properties = true;
                } else if state.in_doc_defaults {
                    state.in_doc_default_paragraph_properties = true;
                    self.doc_default_paragraph_properties
                        .get_or_insert_with(ParagraphProperties::default);
                }
                state.in_tabs = false;
                state.in_style_run_properties = false;
            }
            b"w:rPrDefault" if state.in_doc_defaults => {
                self.doc_default_run_properties
                    .get_or_insert_with(RunProperties::default);
            }
            b"w:rPr" => {
                if state.in_supported_style
                    && !state.in_table_style
                    && !state.in_paragraph_properties
                {
                    state.in_style_run_properties = true;
                    if let Some(style) = current_style.as_mut() {
                        style
                            .run_properties
                            .get_or_insert_with(RunProperties::default);
                    }
                } else if state.in_doc_defaults {
                    state.in_doc_default_run_properties = true;
                    self.doc_default_run_properties
                        .get_or_insert_with(RunProperties::default);
                }
            }
            b"w:numPr" => {
                if state.in_paragraph_properties {
                    if let Some(style) = current_style.as_mut() {
                        ensure_numbering(style);
                    }
                    state.in_numbering_properties = true;
                }
            }
            b"w:numId" => {
                if state.in_numbering_properties {
                    if let Some(style) = current_style.as_mut() {
                        if let Some(numbering) = style.numbering.as_mut() {
                            numbering.id = attr_value(element, b"w:val").map(Cow::into_owned);
                        }
                    }
                }
            }
            b"w:ilvl" => {
                if state.in_numbering_properties {
                    if let Some(style) = current_style.as_mut() {
                        if let Some(numbering) = style.numbering.as_mut() {
                            numbering.level = attr_value(element, b"w:val")
                                .and_then(|value| value.parse::<u32>().ok());
                        }
                    }
                }
            }
            b"w:tabs" => {
                if state.in_paragraph_properties {
                    state.in_tabs = true;
                }
            }
            b"w:jc" => {
                if state.in_paragraph_properties {
                    if let Some(style) = current_style.as_mut() {
                        let props = style
                            .paragraph_properties
                            .get_or_insert_with(ParagraphProperties::default);
                        props.alignment = attr_value(element, b"w:val").map(Into::into);
                    }
                } else if state.in_doc_default_paragraph_properties {
                    if let Some(props) = self.doc_default_paragraph_properties.as_mut() {
                        props.alignment = attr_value(element, b"w:val").map(Into::into);
                    }
                }
            }
            b"w:bidi" => {
                if state.in_paragraph_properties {
                    if let Some(style) = current_style.as_mut() {
                        let props = style
                            .paragraph_properties
                            .get_or_insert_with(ParagraphProperties::default);
                        props.bidi = Some(parse_on_off_attr(element, b"w:val"));
                    }
                }
            }
            b"w14:glow" | b"w14:textOutline" | b"w14:scene3d"
                if state.in_style_run_properties || state.in_doc_default_run_properties =>
            {
                apply_to_active_run_properties(self, current_style, state, |props| {
                    DocumentParser::apply_visual_text_effect(props, element, None, None);
                });
            }
            b"w14:stylisticSets"
                if state.in_style_run_properties || state.in_doc_default_run_properties =>
            {
                state.in_stylistic_sets = true;
                apply_to_active_run_properties(self, current_style, state, |props| {
                    let effects = props.text_effects.get_or_insert_with(Default::default);
                    effects.stylistic_set = None;
                    effects.stylistic_sets = Some(Vec::new());
                });
            }
            b"w14:styleSet" if state.in_stylistic_sets => {
                if let Some(id) = DocumentParser::enabled_stylistic_set(element) {
                    apply_to_active_run_properties(self, current_style, state, |props| {
                        let effects = props.text_effects.get_or_insert_with(Default::default);
                        let sets = effects.stylistic_sets.get_or_insert_with(Default::default);
                        if !sets.contains(&id) {
                            sets.push(id);
                        }
                        effects.stylistic_set = sets.first().copied();
                    });
                }
            }
            b"w14:ligatures" | b"w14:numForm" | b"w14:numSpacing" | b"w14:cntxtAlts"
                if state.in_style_run_properties || state.in_doc_default_run_properties =>
            {
                let value = attr_value(element, b"w14:val");
                let name = element.name();
                apply_to_active_run_properties(self, current_style, state, |props| {
                    let effects = props.text_effects.get_or_insert_with(Default::default);
                    let token = value.as_deref().map(str::trim).map(Rc::from);
                    match name.as_ref() {
                        b"w14:ligatures" => effects.ligatures = token,
                        b"w14:numForm" => effects.number_form = token,
                        b"w14:numSpacing" => effects.number_spacing = token,
                        _ => {
                            effects.contextual_alternates = Some(!matches!(
                                value.as_deref().map(str::trim),
                                Some("0" | "false" | "off")
                            ))
                        }
                    }
                });
            }
            b"w:spacing"
                if state.in_style_run_properties || state.in_doc_default_run_properties =>
            {
                // Character spacing (`w:rPr/w:spacing`, ECMA-376 §17.3.2.35),
                // in twentieths of a point, as direct run formatting reads it.
                if let Some(points) = parse_character_spacing_points(element.attributes()) {
                    apply_to_active_run_properties(self, current_style, state, |props| {
                        props.char_spacing = Some(points);
                    });
                }
            }
            b"w:spacing" => {
                if state.in_paragraph_properties {
                    if let Some(style) = current_style.as_mut() {
                        if let Some(spacing) = parse_spacing_definition(element) {
                            let props = style
                                .paragraph_properties
                                .get_or_insert_with(ParagraphProperties::default);
                            props.spacing = Some(spacing);
                        }
                    }
                } else if state.in_doc_default_paragraph_properties {
                    if let Some(spacing) = parse_spacing_definition(element) {
                        if let Some(props) = self.doc_default_paragraph_properties.as_mut() {
                            props.spacing = Some(spacing);
                        }
                    }
                }
            }
            b"w:ind" => {
                if state.in_paragraph_properties {
                    if let Some(style) = current_style.as_mut() {
                        if let Some(indent) = parse_indent_definition(element) {
                            let props = style
                                .paragraph_properties
                                .get_or_insert_with(ParagraphProperties::default);
                            props.indent = Some(indent);
                        }
                    }
                } else if state.in_doc_default_paragraph_properties {
                    if let Some(indent) = parse_indent_definition(element) {
                        if let Some(props) = self.doc_default_paragraph_properties.as_mut() {
                            props.indent = Some(indent);
                        }
                    }
                }
            }
            b"w:em" => {
                let value = element
                    .attributes()
                    .flatten()
                    .find(|attr| attr.key.as_ref() == b"w:val")
                    .map(|attr| String::from_utf8_lossy(&attr.value).to_string());
                if let Some(mark) = crate::parser::normalize_emphasis_mark(value) {
                    apply_to_active_run_properties(self, current_style, state, |props| {
                        props.emphasis = Some(Rc::from(mark.as_str()));
                    });
                }
            }
            b"w:bdr" => {
                let edge = DocumentParser::build_border_edge(element.attributes());
                apply_to_active_run_properties(self, current_style, state, |props| {
                    props.border = Some(edge.clone());
                });
            }
            b"w:shd" => {
                if state.in_style_run_properties || state.in_doc_default_run_properties {
                    let shading = DocumentParser::parse_shading(element.attributes());
                    apply_to_active_run_properties(self, current_style, state, |props| {
                        props.shading = Some(shading.clone());
                    });
                } else if state.in_paragraph_properties {
                    if let Some(style) = current_style.as_mut() {
                        let props = style
                            .paragraph_properties
                            .get_or_insert_with(ParagraphProperties::default);
                        props.shading = Some(DocumentParser::parse_shading(element.attributes()));
                    }
                }
            }
            b"w:pBdr" => {
                // A default edge participates in inheritance, including "nil":
                // Windows Word still uses it to limit hanging punctuation.
                let props = if state.in_doc_default_paragraph_properties {
                    self.doc_default_paragraph_properties.as_mut()
                } else if state.in_paragraph_properties {
                    current_style
                        .as_mut()
                        .map(|style| style.paragraph_properties.get_or_insert_default())
                } else {
                    None
                };
                state.in_paragraph_border = props.is_some();
                if let Some(props) = props {
                    props.borders.get_or_insert_with(ParagraphBorders::default);
                }
            }
            b"w:top" | b"w:bottom" | b"w:left" | b"w:right" | b"w:between" | b"w:bar"
                if state.in_paragraph_border =>
            {
                let props = if state.in_doc_default_paragraph_properties {
                    self.doc_default_paragraph_properties.as_mut()
                } else {
                    current_style
                        .as_mut()
                        .and_then(|style| style.paragraph_properties.as_mut())
                };
                if let Some(borders) = props.and_then(|p| p.borders.as_mut()) {
                    let edge = DocumentParser::build_border_edge(element.attributes());
                    match element.name().as_ref() {
                        b"w:top" => borders.top = Some(edge),
                        b"w:bottom" => borders.bottom = Some(edge),
                        b"w:left" => borders.left = Some(edge),
                        b"w:right" => borders.right = Some(edge),
                        b"w:between" => borders.between = Some(edge),
                        b"w:bar" => borders.bar = Some(edge),
                        _ => {}
                    }
                }
            }
            b"w:tab" => {
                if state.in_paragraph_properties && state.in_tabs {
                    if let Some(style) = current_style.as_mut() {
                        let props = style
                            .paragraph_properties
                            .get_or_insert_with(ParagraphProperties::default);
                        if let Some(tab) = parse_tab_definition(element) {
                            props.tabs.push(tab);
                        }
                    }
                }
            }
            b"w:autoSpaceDE" | b"w:autoSpaceDN" => {
                let props = if state.in_paragraph_properties {
                    current_style.as_mut().map(|style| {
                        style
                            .paragraph_properties
                            .get_or_insert_with(ParagraphProperties::default)
                    })
                } else if state.in_doc_default_paragraph_properties {
                    self.doc_default_paragraph_properties.as_mut()
                } else {
                    None
                };
                if let Some(props) = props {
                    let east_asian = props
                        .east_asian_settings
                        .get_or_insert_with(EastAsianLineBreakingSettings::default);
                    // Document defaults control the gaps when East Asian layout
                    // applies. They do not turn it on for every paragraph.
                    east_asian.use_east_asian_layout |= state.in_paragraph_properties;
                    let enabled = Some(parse_on_off_attr(element, b"w:val"));
                    if element.name().as_ref() == b"w:autoSpaceDE" {
                        east_asian.auto_space_de = enabled;
                    } else {
                        east_asian.auto_space_dn = enabled;
                    }
                }
            }
            b"w:kinsoku" => {
                if state.in_paragraph_properties {
                    if let Some(style) = current_style.as_mut() {
                        let props = style
                            .paragraph_properties
                            .get_or_insert_with(ParagraphProperties::default);
                        let east_asian = props
                            .east_asian_settings
                            .get_or_insert_with(EastAsianLineBreakingSettings::default);
                        east_asian.use_east_asian_layout = true;
                        east_asian.kinsoku = Some(parse_on_off_attr(element, b"w:val"));
                    }
                }
            }
            b"w:wordWrap" => {
                if state.in_paragraph_properties {
                    if let Some(style) = current_style.as_mut() {
                        let props = style
                            .paragraph_properties
                            .get_or_insert_with(ParagraphProperties::default);
                        let east_asian = props
                            .east_asian_settings
                            .get_or_insert_with(EastAsianLineBreakingSettings::default);
                        east_asian.use_east_asian_layout = true;
                        east_asian.word_wrap = Some(parse_on_off_attr(element, b"w:val"));
                    }
                }
            }
            b"w:overflowPunct" => {
                if state.in_paragraph_properties {
                    if let Some(style) = current_style.as_mut() {
                        let props = style
                            .paragraph_properties
                            .get_or_insert_with(ParagraphProperties::default);
                        let east_asian = props
                            .east_asian_settings
                            .get_or_insert_with(EastAsianLineBreakingSettings::default);
                        east_asian.use_east_asian_layout = true;
                        east_asian.overflow_punctuation =
                            Some(parse_on_off_attr(element, b"w:val"));
                    }
                }
            }
            b"w:topLinePunct" => {
                if state.in_paragraph_properties {
                    if let Some(style) = current_style.as_mut() {
                        let props = style
                            .paragraph_properties
                            .get_or_insert_with(ParagraphProperties::default);
                        let east_asian = props
                            .east_asian_settings
                            .get_or_insert_with(EastAsianLineBreakingSettings::default);
                        east_asian.use_east_asian_layout = true;
                        east_asian.top_line_punctuation =
                            Some(parse_on_off_attr(element, b"w:val"));
                    }
                }
            }
            b"w:adjustRightInd" => {
                if state.in_paragraph_properties {
                    if let Some(style) = current_style.as_mut() {
                        let props = style
                            .paragraph_properties
                            .get_or_insert_with(ParagraphProperties::default);
                        props.adjust_right_indent = Some(parse_on_off_attr(element, b"w:val"));
                    }
                } else if state.in_doc_default_paragraph_properties {
                    if let Some(props) = self.doc_default_paragraph_properties.as_mut() {
                        props.adjust_right_indent = Some(parse_on_off_attr(element, b"w:val"));
                    }
                }
            }
            b"w:snapToGrid" => {
                if state.in_style_run_properties || state.in_doc_default_run_properties {
                    let flag = parse_on_off_attr(element, b"w:val");
                    apply_to_active_run_properties(self, current_style, state, |props| {
                        props.snap_to_grid = Some(flag);
                    });
                } else if state.in_paragraph_properties {
                    if let Some(style) = current_style.as_mut() {
                        let props = style
                            .paragraph_properties
                            .get_or_insert_with(ParagraphProperties::default);
                        props.snap_to_grid = Some(parse_on_off_attr(element, b"w:val"));
                    }
                } else if state.in_doc_default_paragraph_properties {
                    if let Some(props) = self.doc_default_paragraph_properties.as_mut() {
                        props.snap_to_grid = Some(parse_on_off_attr(element, b"w:val"));
                    }
                }
            }
            b"w:widowControl" => {
                if state.in_paragraph_properties {
                    if let Some(style) = current_style.as_mut() {
                        let props = style
                            .paragraph_properties
                            .get_or_insert_with(ParagraphProperties::default);
                        props.widow_control = Some(parse_on_off_attr(element, b"w:val"));
                    }
                } else if state.in_doc_default_paragraph_properties {
                    if let Some(props) = self.doc_default_paragraph_properties.as_mut() {
                        props.widow_control = Some(parse_on_off_attr(element, b"w:val"));
                    }
                }
            }
            b"w:suppressAutoHyphens" => {
                if state.in_paragraph_properties {
                    if let Some(style) = current_style.as_mut() {
                        let props = style
                            .paragraph_properties
                            .get_or_insert_with(ParagraphProperties::default);
                        props.suppress_auto_hyphens = Some(parse_on_off_attr(element, b"w:val"));
                    }
                } else if state.in_doc_default_paragraph_properties {
                    if let Some(props) = self.doc_default_paragraph_properties.as_mut() {
                        props.suppress_auto_hyphens = Some(parse_on_off_attr(element, b"w:val"));
                    }
                }
            }
            b"w:contextualSpacing" => {
                if state.in_paragraph_properties {
                    if let Some(style) = current_style.as_mut() {
                        let props = style
                            .paragraph_properties
                            .get_or_insert_with(ParagraphProperties::default);
                        props.contextual_spacing = Some(parse_on_off_attr(element, b"w:val"));
                    }
                } else if state.in_doc_default_paragraph_properties {
                    if let Some(props) = self.doc_default_paragraph_properties.as_mut() {
                        props.contextual_spacing = Some(parse_on_off_attr(element, b"w:val"));
                    }
                }
            }
            b"w:framePr" => {
                if state.in_paragraph_properties {
                    if let Some(style) = current_style.as_mut() {
                        let attributes = element
                            .attributes()
                            .flatten()
                            .filter_map(|attr| {
                                attr.key.as_ref().strip_prefix(b"w:").map(|local| {
                                    (
                                        String::from_utf8_lossy(local).into_owned(),
                                        String::from_utf8_lossy(&attr.value).into_owned(),
                                    )
                                })
                            })
                            .collect::<Vec<_>>();
                        if let Some(frame) =
                            crate::document::ParagraphFrame::from_attributes(|name| {
                                attributes
                                    .iter()
                                    .find(|(key, _)| key == name)
                                    .map(|(_, value)| value.as_str())
                            })
                        {
                            style
                                .paragraph_properties
                                .get_or_insert_with(ParagraphProperties::default)
                                .frame = Some(frame);
                        }
                    }
                }
            }
            b"w:pageBreakBefore" => {
                if state.in_paragraph_properties {
                    if let Some(style) = current_style.as_mut() {
                        let props = style
                            .paragraph_properties
                            .get_or_insert_with(ParagraphProperties::default);
                        props.page_break_before = Some(parse_on_off_attr(element, b"w:val"));
                    }
                } else if state.in_doc_default_paragraph_properties {
                    if let Some(props) = self.doc_default_paragraph_properties.as_mut() {
                        props.page_break_before = Some(parse_on_off_attr(element, b"w:val"));
                    }
                }
            }
            b"w:suppressLineNumbers" => {
                if state.in_paragraph_properties {
                    if let Some(style) = current_style.as_mut() {
                        let props = style
                            .paragraph_properties
                            .get_or_insert_with(ParagraphProperties::default);
                        props.suppress_line_numbers = Some(parse_on_off_attr(element, b"w:val"));
                    }
                } else if state.in_doc_default_paragraph_properties {
                    if let Some(props) = self.doc_default_paragraph_properties.as_mut() {
                        props.suppress_line_numbers = Some(parse_on_off_attr(element, b"w:val"));
                    }
                }
            }
            b"w:keepLines" => {
                if state.in_paragraph_properties {
                    if let Some(style) = current_style.as_mut() {
                        let props = style
                            .paragraph_properties
                            .get_or_insert_with(ParagraphProperties::default);
                        props.keep_lines = Some(parse_on_off_attr(element, b"w:val"));
                    }
                } else if state.in_doc_default_paragraph_properties {
                    if let Some(props) = self.doc_default_paragraph_properties.as_mut() {
                        props.keep_lines = Some(parse_on_off_attr(element, b"w:val"));
                    }
                }
            }
            b"w:keepNext" => {
                if state.in_paragraph_properties {
                    if let Some(style) = current_style.as_mut() {
                        let props = style
                            .paragraph_properties
                            .get_or_insert_with(ParagraphProperties::default);
                        props.keep_next = Some(parse_on_off_attr(element, b"w:val"));
                    }
                } else if state.in_doc_default_paragraph_properties {
                    if let Some(props) = self.doc_default_paragraph_properties.as_mut() {
                        props.keep_next = Some(parse_on_off_attr(element, b"w:val"));
                    }
                }
            }
            b"w:textAlignment" => {
                if let Some(token) = attr_value(element, b"w:val") {
                    let token = token.trim().to_ascii_lowercase();
                    if !token.is_empty() {
                        if state.in_paragraph_properties {
                            if let Some(style) = current_style.as_mut() {
                                style
                                    .paragraph_properties
                                    .get_or_insert_with(ParagraphProperties::default)
                                    .text_alignment = Some(token.into());
                            }
                        } else if state.in_doc_default_paragraph_properties {
                            if let Some(props) = self.doc_default_paragraph_properties.as_mut() {
                                props.text_alignment = Some(token.into());
                            }
                        }
                    }
                }
            }
            b"w:mirrorIndents" => {
                if state.in_paragraph_properties {
                    if let Some(style) = current_style.as_mut() {
                        let props = style
                            .paragraph_properties
                            .get_or_insert_with(ParagraphProperties::default);
                        props.mirror_indents = Some(parse_on_off_attr(element, b"w:val"));
                    }
                } else if state.in_doc_default_paragraph_properties {
                    if let Some(props) = self.doc_default_paragraph_properties.as_mut() {
                        props.mirror_indents = Some(parse_on_off_attr(element, b"w:val"));
                    }
                }
            }
            b"w:outlineLvl" => {
                if state.in_paragraph_properties {
                    if let Some(style) = current_style.as_mut() {
                        if let Some(level) = attr_value(element, b"w:val")
                            .and_then(|raw| raw.trim().parse::<i64>().ok())
                        {
                            let props = style
                                .paragraph_properties
                                .get_or_insert_with(ParagraphProperties::default);
                            props.outline_level = Some(level.clamp(0, 9) as u8);
                        }
                    }
                }
            }
            b"w:docDefaults" => {
                state.in_doc_defaults = true;
            }
            b"w:rPrDefault" => {
                if state.in_doc_defaults {
                    self.doc_default_run_properties
                        .get_or_insert_with(RunProperties::default);
                }
            }
            b"w:position" => {
                if let Some(points) = parse_text_position_points(element.attributes()) {
                    apply_to_active_run_properties(self, current_style, state, |props| {
                        props.text_position = Some(points);
                    });
                }
            }
            b"w:dstrike" => {
                let value = parse_on_off_attr(element, b"w:val");
                apply_to_active_run_properties(self, current_style, state, |props| {
                    // Unlike strike, double strike is an absolute style value.
                    props.double_strike = Some(value);
                });
            }
            b"w:highlight" | b"w:vertAlign" => {
                if let Some(value) = attr_value(element, b"w:val") {
                    apply_to_active_run_properties(self, current_style, state, |props| {
                        if element.name().as_ref() == b"w:highlight" {
                            props.highlight = Some(value.into());
                        } else {
                            props.baseline = Some(value.to_ascii_lowercase().as_str().into());
                        }
                    });
                }
            }
            b"w:vanish" => {
                let value = parse_on_off_attr(element, b"w:val");
                apply_to_active_run_properties(self, current_style, state, |props| {
                    props.vanish = Some(value);
                });
            }
            b"w:b" | b"w:bCs" | b"w:i" | b"w:iCs" | b"w:strike" | b"w:caps" | b"w:smallCaps"
            | b"w:outline" | b"w:shadow" | b"w:emboss" | b"w:imprint" => {
                let value = parse_on_off_attr(element, b"w:val");
                apply_to_active_run_properties(self, current_style, state, |props| {
                    match element.name().as_ref() {
                        b"w:b" => props.bold = Some(value),
                        b"w:i" => props.italic = Some(value),
                        b"w:strike" => props.strike = Some(value),
                        b"w:bCs" => props.bold_complex = Some(value),
                        b"w:iCs" => props.italic_complex = Some(value),
                        b"w:caps" => props.caps = Some(value),
                        b"w:smallCaps" => props.small_caps = Some(value),
                        b"w:outline" => props.outline = Some(value),
                        b"w:shadow" => props.shadow = Some(value),
                        b"w:emboss" => props.emboss = Some(value),
                        b"w:imprint" => props.imprint = Some(value),
                        _ => unreachable!(),
                    }
                });
            }
            b"w:u" => {
                // [MS-OE376 §2.3.48](https://learn.microsoft.com/openspecs/office_standards/ms-oe376/70728747-cf2d-4393-afb3-f5117faa27d5):
                // when `w:val` is absent Word does not treat `w:u` as shorthand
                // for `single`. It consults the style hierarchy and, if no
                // value is found, renders no underline. Leave the property
                // unspecified so the cascade can do that.
                if let Some(raw) = attr_value(element, b"w:val") {
                    let value = parse_underline_value(&raw);
                    let kind =
                        (value && raw != "single" && raw != "1" && raw != "true" && raw != "on")
                            .then_some(raw);
                    apply_to_active_run_properties(self, current_style, state, |props| {
                        props.underline = Some(value);
                        props.underline_kind = kind.as_deref().map(Into::into);
                    });
                }
                let theme = crate::parser::DocumentParser::run_theme_color(element.attributes());
                let color = theme
                    .as_ref()
                    .and_then(|theme| {
                        crate::theme::underline_theme_color(
                            &theme.name,
                            theme.tint.as_deref(),
                            theme.shade.as_deref(),
                        )
                    })
                    .or_else(|| {
                        attr_value(element, b"w:color")
                            .filter(|value| !value.is_empty())
                            .map(|value| value.into_owned())
                    });
                if color.is_some() || theme.is_some() {
                    apply_to_active_run_properties(self, current_style, state, |props| {
                        props.underline_color = color.as_deref().map(Into::into);
                        props.underline_theme_color = theme.clone().map(Box::new);
                    });
                }
            }
            b"w:color" => {
                // A theme colour in the scheme being read (see
                // `theme::ThemeColorScope`), else the cached value.
                let color = resolve_style_text_color(element);
                let theme = attr_value(element, b"w:themeColor")
                    .filter(|name| !name.is_empty())
                    .map(|name| crate::document::RunThemeColor {
                        name: name.as_ref().into(),
                        tint: attr_value(element, b"w:themeTint").map(|v| v.as_ref().into()),
                        shade: attr_value(element, b"w:themeShade").map(|v| v.as_ref().into()),
                    });
                apply_to_active_run_properties(self, current_style, state, |props| {
                    props.color = color.map(Into::into);
                    props.theme_color = theme.clone().map(Box::new);
                });
            }
            b"w:sz" => {
                if let Some(size) = parse_font_size(element) {
                    if state.in_style_run_properties {
                        if let Some(style) = current_style.as_mut() {
                            if let Some(run_props) = style.run_properties.as_mut() {
                                run_props.font_size = Some(size);
                            }
                        }
                    } else if state.in_doc_default_run_properties {
                        if let Some(defaults) = self.doc_default_run_properties.as_mut() {
                            defaults.font_size = Some(size);
                        }
                    }
                }
            }
            b"w:szCs" => {
                if let Some(size) = parse_font_size(element) {
                    if state.in_style_run_properties {
                        if let Some(style) = current_style.as_mut() {
                            if let Some(run_props) = style.run_properties.as_mut() {
                                run_props.font_size_complex = Some(size);
                            }
                        }
                    } else if state.in_doc_default_run_properties {
                        if let Some(defaults) = self.doc_default_run_properties.as_mut() {
                            defaults.font_size_complex = Some(size);
                        }
                    }
                }
            }
            b"w:kern" => {
                if let Some(points) = parse_kerning_points(element) {
                    if state.in_style_run_properties {
                        if let Some(style) = current_style.as_mut() {
                            if let Some(run_props) = style.run_properties.as_mut() {
                                run_props.kerning = Some(points);
                            }
                        }
                    } else if state.in_doc_default_run_properties {
                        if let Some(defaults) = self.doc_default_run_properties.as_mut() {
                            defaults.kerning = Some(points);
                        }
                    }
                }
            }
            b"w:w" => {
                if let Some(percent) = parse_text_scale_percent(element) {
                    if state.in_style_run_properties {
                        if let Some(style) = current_style.as_mut() {
                            if let Some(run_props) = style.run_properties.as_mut() {
                                run_props.text_scale = Some(percent);
                            }
                        }
                    } else if state.in_doc_default_run_properties {
                        if let Some(defaults) = self.doc_default_run_properties.as_mut() {
                            defaults.text_scale = Some(percent);
                        }
                    }
                }
            }
            b"w:eastAsianLayout" => {
                let names: [&[u8]; 5] = [
                    b"w:id",
                    b"w:combine",
                    b"w:combineBrackets",
                    b"w:vert",
                    b"w:vertCompress",
                ];
                let layout =
                    EastAsianLayout::from_attributes(names.iter().copied().filter_map(|name| {
                        attr_value(element, name).map(|value| (name, value.into_owned()))
                    }));
                apply_to_active_run_properties(self, current_style, state, |props| {
                    props.east_asian_layout = Some(Box::new(layout.clone()));
                });
            }
            b"w:fitText" => {
                if let Some(fit_text) = parse_fit_text(element) {
                    if state.in_style_run_properties {
                        if let Some(style) = current_style.as_mut() {
                            if let Some(run_props) = style.run_properties.as_mut() {
                                run_props.fit_text = Some(fit_text);
                            }
                        }
                    } else if state.in_doc_default_run_properties {
                        if let Some(defaults) = self.doc_default_run_properties.as_mut() {
                            defaults.fit_text = Some(fit_text);
                        }
                    }
                }
            }
            b"w:rFonts" => {
                if state.in_style_run_properties {
                    if let Some(style) = current_style.as_mut() {
                        if let Some(run_props) = style.run_properties.as_mut() {
                            apply_run_fonts(run_props, element);
                        }
                    }
                } else if state.in_doc_default_run_properties {
                    if let Some(defaults) = self.doc_default_run_properties.as_mut() {
                        apply_run_fonts(defaults, element);
                    }
                }
            }
            b"w:lang" => {
                let language = attr_value(element, b"w:val").map(Rc::from);
                let east_asia_language = attr_value(element, b"w:eastAsia")
                    .or_else(|| attr_value(element, b"eastAsia"))
                    .map(Rc::from);
                apply_to_active_run_properties(self, current_style, state, |props| {
                    props.language = language.clone();
                    props.east_asia_language = east_asia_language.clone();
                });
            }
            _ => {}
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn handle_end_event(
        &mut self,
        name: &[u8],
        current_style: &mut Option<StyleDefinition>,
        state: &mut StyleParseState,
    ) {
        match name {
            b"w14:stylisticSets" => state.in_stylistic_sets = false,
            b"w:style" => {
                if let Some(style) = current_style.take() {
                    if !style.style_id.is_empty() {
                        if state.in_paragraph_style {
                            // A user-defined style may share Normal's display
                            // name without redefining the built-in Normal.
                            // In particular, its widow control must not leak
                            // into unstyled paragraphs through this merge.
                            if !state.in_custom_style
                                && style
                                    .name
                                    .as_deref()
                                    .is_some_and(|name| name.eq_ignore_ascii_case("Normal"))
                            {
                                push_last(&mut self.normal_named_paragraph_styles, &style.style_id);
                            }
                            push_last(&mut self.paragraph_style_order, &style.style_id);
                            self.paragraph_styles.insert(style.style_id.clone(), style);
                        } else if state.in_character_style {
                            self.character_styles.insert(style.style_id.clone(), style);
                        } else if state.in_table_style {
                            self.table_paragraph_styles
                                .insert(style.style_id.clone(), style);
                        }
                    }
                }
                state.in_supported_style = false;
                state.in_paragraph_style = false;
                state.in_character_style = false;
                state.in_table_style = false;
                state.in_table_style_conditional = false;
                state.in_paragraph_properties = false;
                state.in_numbering_properties = false;
                state.in_paragraph_border = false;
                state.in_tabs = false;
                state.in_style_run_properties = false;
            }
            b"w:pPr" => {
                state.in_paragraph_properties = false;
                state.in_numbering_properties = false;
                state.in_paragraph_border = false;
                state.in_tabs = false;
                state.in_doc_default_paragraph_properties = false;
            }
            b"w:pBdr" => {
                state.in_paragraph_border = false;
            }
            b"w:tblStylePr" => {
                state.in_table_style_conditional = false;
            }
            b"w:rPr" => {
                state.in_style_run_properties = false;
                state.in_doc_default_run_properties = false;
            }
            b"w:numPr" => {
                state.in_numbering_properties = false;
            }
            b"w:tabs" => {
                state.in_tabs = false;
            }
            b"w:docDefaults" => {
                state.in_doc_defaults = false;
                state.in_doc_default_run_properties = false;
                state.in_doc_default_paragraph_properties = false;
                // Nothing lies below the defaults for an edge turned off here
                // to hide, and a paragraph that carries borders cannot be
                // painted again from its cache.
                if let Some(props) = self.doc_default_paragraph_properties.as_mut() {
                    props.borders.take_if(|borders| !borders.has_visible_edge());
                }
            }
            _ => {}
        }
    }
}

#[derive(Default)]
struct TableStyleParseState {
    current: Option<TableStyleDefinition>,
    condition: Option<String>,
    path: Vec<TableStyleAncestor>,
}

// Only these ancestors affect table styles. Keep an entry for every start tag
// so closing unrelated or repeated containers preserves the XML path depth.
#[derive(Clone, Copy, PartialEq, Eq)]
enum TableStyleAncestor {
    Other,
    TableProperties,
    CellProperties,
    ParagraphProperties,
    RunProperties,
    CellBorders,
    ParagraphBorders,
    ParagraphTabs,
    TableBorders,
    TableCellMargins,
}

impl TableStyleAncestor {
    fn from_name(name: &[u8]) -> Self {
        match name {
            b"w:tblPr" => Self::TableProperties,
            b"w:tcPr" => Self::CellProperties,
            b"w:pPr" => Self::ParagraphProperties,
            b"w:rPr" => Self::RunProperties,
            b"w:tcBorders" => Self::CellBorders,
            b"w:pBdr" => Self::ParagraphBorders,
            b"w:tabs" => Self::ParagraphTabs,
            b"w:tblBorders" => Self::TableBorders,
            b"w:tblCellMar" => Self::TableCellMargins,
            _ => Self::Other,
        }
    }
}

fn resolve_style_text_color(element: &BytesStart) -> Option<String> {
    attr_value(element, b"w:themeColor")
        .and_then(|theme| {
            crate::theme::text_theme_color(
                &theme,
                attr_value(element, b"w:themeTint").as_deref(),
                attr_value(element, b"w:themeShade").as_deref(),
            )
        })
        .or_else(|| {
            attr_value(element, b"w:val").and_then(|value| {
                if value.eq_ignore_ascii_case("auto") {
                    Some("#auto".into())
                } else {
                    normalize_ooxml_color(value)
                }
            })
        })
}

fn normalize_ooxml_color(value: Cow<'_, str>) -> Option<String> {
    if value.eq_ignore_ascii_case("auto") || value.is_empty() {
        None
    } else if value.starts_with('#') {
        let mut color = value.into_owned();
        color.make_ascii_uppercase();
        Some(color)
    } else if value.len() == 6 && value.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        let mut color = String::with_capacity(7);
        color.push('#');
        color.push_str(&value);
        color.make_ascii_uppercase();
        Some(color)
    } else {
        Some(value.into_owned())
    }
}

fn first_row_display(display: &mut TableStyleDisplay) -> &mut TableStyleFirstRow {
    display
        .first_row
        .get_or_insert_with(TableStyleFirstRow::default)
}

/// The conditional format being parsed, when inside a `w:tblStylePr` that
/// Word applies (`wholeTable` and unknown types yield `None`).
fn active_conditional_format(
    state: &mut TableStyleParseState,
) -> Option<&mut TableStyleConditionalFormat> {
    let condition = TableStyleCondition::from_type_token(state.condition.as_deref()?)?;
    Some(
        state
            .current
            .as_mut()?
            .display
            .conditional
            .entry(condition)
            .or_default(),
    )
}

fn set_table_style_fill(state: &mut TableStyleParseState, fill: String) {
    if let Some(format) = active_conditional_format(state) {
        format.fill = Some(fill.clone());
    }
    let Some(style) = state.current.as_mut() else {
        return;
    };
    match state.condition.as_deref() {
        Some("firstRow") => first_row_display(&mut style.display).fill = Some(fill),
        Some("band1Horz") => style.display.band1_fill = Some(fill),
        Some("band2Horz") => style.display.band2_fill = Some(fill),
        Some(_) => {}
        None => style.display.fill = Some(fill),
    }
}

fn set_table_style_border(display: &mut TableStyleDisplay, element: &BytesStart) {
    set_table_borders_edge(
        display.borders.get_or_insert_with(TableBorders::default),
        element,
    );
}

fn set_table_borders_edge(borders: &mut TableBorders, element: &BytesStart) {
    let [val, size, space, color] =
        attr_values(element, [b"w:val", b"w:sz", b"w:space", b"w:color"]);
    let edge = BorderEdge {
        val: val.map(|value| value.to_ascii_lowercase()),
        size_eighths: size.and_then(|value| value.parse().ok()),
        space: space.and_then(|value| value.parse().ok()),
        color: color.and_then(normalize_ooxml_color),
        theme_color: None,
    };
    match element.name().as_ref() {
        b"w:top" => borders.top = Some(edge),
        b"w:bottom" => borders.bottom = Some(edge),
        b"w:left" => borders.left = Some(edge),
        b"w:right" => borders.right = Some(edge),
        b"w:start" => borders.start = Some(edge),
        b"w:end" => borders.end = Some(edge),
        b"w:insideH" => borders.inside_h = Some(edge),
        b"w:insideV" => borders.inside_v = Some(edge),
        _ => {}
    }
}

fn set_table_style_margin(display: &mut TableStyleDisplay, element: &BytesStart) {
    let width_type = attr_value(element, b"w:type").unwrap_or(Cow::Borrowed("dxa"));
    if width_type != "dxa" {
        return;
    }
    let Some(points) = attr_value(element, b"w:w")
        .and_then(|value| value.parse::<f32>().ok())
        .map(|twips| twips / 20.0)
    else {
        return;
    };
    let margins = display
        .cell_margins
        .get_or_insert_with(TableCellMargins::default);
    match element.name().as_ref() {
        b"w:top" => margins.top = Some(points),
        b"w:bottom" => margins.bottom = Some(points),
        b"w:left" => margins.left = Some(points),
        b"w:right" => margins.right = Some(points),
        b"w:start" => margins.start = Some(points),
        b"w:end" => margins.end = Some(points),
        _ => {}
    }
}

// The main style handler already parsed the header. Initialize both table
// views from it before an empty style's end handler consumes the definition.
fn initialize_table_style_metadata(
    style: Option<&StyleDefinition>,
    is_custom: bool,
    current_margins: &mut Option<(String, TableCellMarginStyleDefinition)>,
    in_cell_margins: &mut bool,
    state: &mut TableStyleParseState,
) {
    *in_cell_margins = false;
    *current_margins = style.map(|style| {
        (
            style.style_id.clone(),
            TableCellMarginStyleDefinition::default(),
        )
    });
    state.condition = None;
    state.current = style.map(|style| TableStyleDefinition {
        style_id: style.style_id.clone(),
        is_custom,
        is_default: style.is_default,
        ..TableStyleDefinition::default()
    });
}

fn handle_table_style_start(element: &BytesStart, state: &mut TableStyleParseState) {
    if state.condition.is_some()
        && matches!(
            state.path.last(),
            Some(
                TableStyleAncestor::TableProperties
                    | TableStyleAncestor::CellProperties
                    | TableStyleAncestor::ParagraphProperties
                    | TableStyleAncestor::RunProperties
            )
        )
    {
        // Any property makes the region a defined one, which moves the bands
        // (see `Table::table_style_cell_format`), even one Jade ignores.
        active_conditional_format(state);
    }
    match element.name().as_ref() {
        b"w:tblInd"
            if state.condition.is_none()
                && state.path.last() == Some(&TableStyleAncestor::TableProperties) =>
        {
            if let Some(style) = state.current.as_mut() {
                style.display.indentation = Some(TableStyleIndentation {
                    width_twips: attr_value(element, b"w:w")
                        .and_then(|value| value.trim().parse::<f32>().ok())
                        .filter(|value| value.is_finite()),
                    width_type: attr_value(element, b"w:type").map(|value| {
                        match value.trim().to_ascii_lowercase().as_str() {
                            "dxa" => TableStyleIndentationType::Dxa,
                            "nil" => TableStyleIndentationType::Nil,
                            "auto" => TableStyleIndentationType::Auto,
                            "pct" => TableStyleIndentationType::Pct,
                            _ => TableStyleIndentationType::Other,
                        }
                    }),
                });
            }
        }
        b"w:name" => {
            if let Some(style) = state.current.as_mut() {
                style.name = attr_value(element, b"w:val").map(Cow::into_owned);
            }
        }
        b"w:basedOn" => {
            if let Some(style) = state.current.as_mut() {
                style.based_on = attr_value(element, b"w:val").map(Cow::into_owned);
            }
        }
        b"w:tblStylePr" => {
            if state.current.is_some() {
                state.condition = attr_value(element, b"w:type").map(Cow::into_owned);
            }
        }
        b"w:tab"
            if state.path.ends_with(&[
                TableStyleAncestor::ParagraphProperties,
                TableStyleAncestor::ParagraphTabs,
            ]) =>
        {
            if let Some(tab) = parse_tab_definition(element) {
                if let Some(format) = active_conditional_format(state) {
                    format.paragraph_tabs.push(tab);
                }
            }
        }
        b"w:bidi" if state.path.last() == Some(&TableStyleAncestor::ParagraphProperties) => {
            if let Some(format) = active_conditional_format(state) {
                format.paragraph_bidi = Some(parse_on_off_attr(element, b"w:val"));
            }
        }
        b"w:keepNext" if state.path.last() == Some(&TableStyleAncestor::ParagraphProperties) => {
            if let Some(format) = active_conditional_format(state) {
                format.paragraph_keep_next = Some(parse_on_off_attr(element, b"w:val"));
            }
        }
        b"w:keepLines" if state.path.last() == Some(&TableStyleAncestor::ParagraphProperties) => {
            if let Some(format) = active_conditional_format(state) {
                format.paragraph_keep_lines = Some(parse_on_off_attr(element, b"w:val"));
            }
        }
        b"w:pageBreakBefore"
            if state.path.last() == Some(&TableStyleAncestor::ParagraphProperties) =>
        {
            if let Some(format) = active_conditional_format(state) {
                format.paragraph_page_break_before = Some(parse_on_off_attr(element, b"w:val"));
            }
        }
        b"w:widowControl"
            if state.path.last() == Some(&TableStyleAncestor::ParagraphProperties) =>
        {
            if let Some(format) = active_conditional_format(state) {
                format.paragraph_widow_control = Some(parse_on_off_attr(element, b"w:val"));
            }
        }
        b"w:textAlignment"
            if state.path.last() == Some(&TableStyleAncestor::ParagraphProperties) =>
        {
            if let Some(token) = attr_value(element, b"w:val") {
                let token = token.trim().to_ascii_lowercase();
                if !token.is_empty() {
                    if let Some(format) = active_conditional_format(state) {
                        format.paragraph_text_alignment = Some(token);
                    }
                }
            }
        }
        b"w:contextualSpacing"
            if state.path.last() == Some(&TableStyleAncestor::ParagraphProperties) =>
        {
            if let Some(format) = active_conditional_format(state) {
                format.paragraph_contextual_spacing = Some(parse_on_off_attr(element, b"w:val"));
            }
        }
        b"w:snapToGrid" if state.path.last() == Some(&TableStyleAncestor::ParagraphProperties) => {
            if let Some(format) = active_conditional_format(state) {
                format.paragraph_snap_to_grid = Some(parse_on_off_attr(element, b"w:val"));
            }
        }
        b"w:adjustRightInd"
            if state.path.last() == Some(&TableStyleAncestor::ParagraphProperties) =>
        {
            if let Some(format) = active_conditional_format(state) {
                format.paragraph_adjust_right_indent = Some(parse_on_off_attr(element, b"w:val"));
            }
        }
        b"w:mirrorIndents"
            if state.path.last() == Some(&TableStyleAncestor::ParagraphProperties) =>
        {
            if let Some(format) = active_conditional_format(state) {
                format.paragraph_mirror_indents = Some(parse_on_off_attr(element, b"w:val"));
            }
        }
        b"w:suppressLineNumbers"
            if state.path.last() == Some(&TableStyleAncestor::ParagraphProperties) =>
        {
            if let Some(format) = active_conditional_format(state) {
                format.paragraph_suppress_line_numbers = Some(parse_on_off_attr(element, b"w:val"));
            }
        }
        b"w:suppressAutoHyphens"
            if state.path.last() == Some(&TableStyleAncestor::ParagraphProperties) =>
        {
            if let Some(format) = active_conditional_format(state) {
                format.paragraph_suppress_auto_hyphens = Some(parse_on_off_attr(element, b"w:val"));
            }
        }
        b"w:spacing" if state.path.last() == Some(&TableStyleAncestor::ParagraphProperties) => {
            if let Some(format) = active_conditional_format(state) {
                format.paragraph_spacing = parse_spacing_definition(element);
            }
        }
        b"w:ind" if state.path.last() == Some(&TableStyleAncestor::ParagraphProperties) => {
            if let Some(format) = active_conditional_format(state) {
                format.paragraph_indent = parse_indent_definition(element);
            }
        }
        b"w:jc"
            if state
                .path
                .contains(&TableStyleAncestor::ParagraphProperties) =>
        {
            if let Some(format) = active_conditional_format(state) {
                format.paragraph_alignment = attr_value(element, b"w:val").map(Cow::into_owned);
            }
        }
        b"w:shd" if state.path.last() == Some(&TableStyleAncestor::ParagraphProperties) => {
            if let Some(format) = active_conditional_format(state) {
                format.paragraph_shading =
                    Some(DocumentParser::parse_shading(element.attributes()));
            }
        }
        b"w:pBdr" if state.path.last() == Some(&TableStyleAncestor::ParagraphProperties) => {
            if let Some(format) = active_conditional_format(state) {
                format
                    .paragraph_borders
                    .get_or_insert_with(ParagraphBorders::default);
            }
        }
        b"w:top" | b"w:bottom" | b"w:left" | b"w:right" | b"w:between" | b"w:bar"
            if state.path.ends_with(&[
                TableStyleAncestor::ParagraphProperties,
                TableStyleAncestor::ParagraphBorders,
            ]) =>
        {
            if let Some(format) = active_conditional_format(state) {
                let borders = format
                    .paragraph_borders
                    .get_or_insert_with(ParagraphBorders::default);
                let edge = DocumentParser::build_border_edge(element.attributes());
                match element.name().as_ref() {
                    b"w:top" => borders.top = Some(edge),
                    b"w:bottom" => borders.bottom = Some(edge),
                    b"w:left" => borders.left = Some(edge),
                    b"w:right" => borders.right = Some(edge),
                    b"w:between" => borders.between = Some(edge),
                    b"w:bar" => borders.bar = Some(edge),
                    _ => {}
                }
            }
        }
        b"w:shd" if state.path.contains(&TableStyleAncestor::CellProperties) => {
            let fill = DocumentParser::parse_table_shading_color(element.attributes());
            set_table_style_fill(state, fill);
        }
        b"w:rFonts" if state.path.contains(&TableStyleAncestor::RunProperties) => {
            let mut props = RunProperties::default();
            apply_run_fonts(&mut props, element);
            let fonts = props.fonts.unwrap_or_default();
            if state.condition.is_none() {
                if let Some(style) = state.current.as_mut() {
                    style.display.fonts.merge_from(&fonts);
                }
            }
            if let Some(format) = active_conditional_format(state) {
                format.fonts.merge_from(&fonts);
            }
        }
        b"w:sz" | b"w:szCs" if state.path.contains(&TableStyleAncestor::RunProperties) => {
            if let Some(size) = parse_font_size(element) {
                let complex = element.name().as_ref() == b"w:szCs";
                if state.condition.is_none() {
                    if let Some(style) = state.current.as_mut() {
                        if complex {
                            style.display.font_size_complex = Some(size);
                        } else {
                            style.display.font_size = Some(size);
                        }
                    }
                }
                if let Some(format) = active_conditional_format(state) {
                    if complex {
                        format.font_size_complex = Some(size);
                    } else {
                        format.font_size = Some(size);
                    }
                }
            }
        }
        b"w:b" if state.path.contains(&TableStyleAncestor::RunProperties) => {
            let bold = parse_on_off_attr(element, b"w:val");
            if state.condition.is_none() {
                if let Some(style) = state.current.as_mut() {
                    style.display.bold = Some(bold);
                }
            }
            if let Some(format) = active_conditional_format(state) {
                format.bold = Some(bold);
            }
            if state.condition.as_deref() == Some("firstRow") {
                if let Some(style) = state.current.as_mut() {
                    first_row_display(&mut style.display).bold = Some(bold);
                }
            }
        }
        b"w:i" if state.path.contains(&TableStyleAncestor::RunProperties) => {
            let italic = parse_on_off_attr(element, b"w:val");
            if state.condition.is_none() {
                if let Some(style) = state.current.as_mut() {
                    style.display.italic = Some(italic);
                }
            }
            if let Some(format) = active_conditional_format(state) {
                format.italic = Some(italic);
            }
        }
        b"w:caps" | b"w:smallCaps" | b"w:strike" | b"w:vanish" | b"w:spacing"
            if state.path.last() == Some(&TableStyleAncestor::RunProperties) =>
        {
            let mut text = TableStyleTextFormat::default();
            let on = || Some(parse_on_off_attr(element, b"w:val"));
            match element.name().as_ref() {
                b"w:caps" => text.caps = on(),
                b"w:smallCaps" => text.small_caps = on(),
                b"w:strike" => text.strike = on(),
                b"w:vanish" => text.vanish = on(),
                _ => {
                    text.char_spacing = parse_character_spacing_points(element.attributes());
                }
            }
            if state.condition.is_none() {
                if let Some(style) = state.current.as_mut() {
                    style.display.text = text.or(style.display.text);
                }
            }
            if let Some(format) = active_conditional_format(state) {
                format.text = text.or(format.text);
            }
        }
        b"w:color" if state.path.contains(&TableStyleAncestor::RunProperties) => {
            if let Some(color) = resolve_style_text_color(element) {
                if state.condition.is_none() {
                    if let Some(style) = state.current.as_mut() {
                        style.display.color = Some(color.clone());
                    }
                }
                if let Some(format) = active_conditional_format(state) {
                    format.color = Some(color.clone());
                }
                if state.condition.as_deref() == Some("firstRow") {
                    if let Some(style) = state.current.as_mut() {
                        first_row_display(&mut style.display).color = Some(color);
                    }
                }
            }
        }
        b"w:top" | b"w:bottom" | b"w:left" | b"w:right" | b"w:start" | b"w:end" | b"w:insideH"
        | b"w:insideV"
            if state.condition.is_some()
                && state.path.contains(&TableStyleAncestor::CellBorders) =>
        {
            if let Some(format) = active_conditional_format(state) {
                set_table_borders_edge(
                    format.borders.get_or_insert_with(TableBorders::default),
                    element,
                );
            }
        }
        b"w:tblStyleRowBandSize" | b"w:tblStyleColBandSize" if state.condition.is_none() => {
            let size = attr_value(element, b"w:val").and_then(|value| value.parse::<u32>().ok());
            if let (Some(style), Some(size)) = (state.current.as_mut(), size) {
                if element.name().as_ref() == b"w:tblStyleRowBandSize" {
                    style.display.row_band_size = Some(size);
                } else {
                    style.display.col_band_size = Some(size);
                }
            }
        }
        b"w:top" | b"w:bottom" | b"w:left" | b"w:right" | b"w:start" | b"w:end" | b"w:insideH"
        | b"w:insideV"
            if state.condition.is_none()
                && state.path.contains(&TableStyleAncestor::TableBorders) =>
        {
            if let Some(style) = state.current.as_mut() {
                set_table_style_border(&mut style.display, element);
            }
        }
        b"w:top" | b"w:bottom" | b"w:left" | b"w:right" | b"w:start" | b"w:end"
            if state.condition.is_none()
                && state.path.contains(&TableStyleAncestor::TableCellMargins) =>
        {
            if let Some(style) = state.current.as_mut() {
                set_table_style_margin(&mut style.display, element);
            }
        }
        _ => {}
    }
}

fn finish_table_style_element(
    name: &[u8],
    state: &mut TableStyleParseState,
    styles: &mut HashMap<String, TableStyleDefinition>,
    order: &mut Vec<String>,
) {
    match name {
        b"w:tblStylePr" => state.condition = None,
        b"w:style" => {
            if let Some(mut style) = state.current.take() {
                if crate::word_platform::word_layout_platform()
                    == crate::word_platform::WordLayoutPlatform::Windows
                    && is_word_normal_table_style(&style)
                {
                    // Actual Word controls retain zero for this built-in
                    // style even if its tblInd is positive, nil, auto or pct.
                    style.display.indentation = Some(TableStyleIndentation {
                        width_twips: Some(0.0),
                        width_type: None,
                    });
                }
                if !styles.contains_key(&style.style_id) {
                    order.push(style.style_id.clone());
                }
                styles.insert(style.style_id.clone(), style);
            }
            state.condition = None;
        }
        _ => {}
    }
}

fn merge_table_borders(parent: TableBorders, child: TableBorders) -> TableBorders {
    TableBorders::inherit(parent, child)
}

fn merge_table_margins(parent: TableCellMargins, child: TableCellMargins) -> TableCellMargins {
    TableCellMargins {
        top: child.top.or(parent.top),
        bottom: child.bottom.or(parent.bottom),
        left: child.left.or(parent.left),
        right: child.right.or(parent.right),
        start: child.start.or(parent.start),
        end: child.end.or(parent.end),
    }
}

fn merge_table_style_display(
    parent: TableStyleDisplay,
    child: TableStyleDisplay,
) -> TableStyleDisplay {
    let first_row = match (parent.first_row, child.first_row) {
        (Some(parent), Some(child)) => Some(TableStyleFirstRow {
            fill: child.fill.or(parent.fill),
            bold: child.bold.or(parent.bold),
            color: child.color.or(parent.color),
        }),
        (parent, child) => child.or(parent),
    };
    let mut conditional = parent.conditional;
    for (condition, format) in child.conditional {
        let inherited = match conditional.remove(&condition) {
            Some(parent) => TableStyleConditionalFormat::inherit(parent, format),
            None => format,
        };
        conditional.insert(condition, inherited);
    }
    let mut fonts = parent.fonts;
    fonts.merge_from(&child.fonts);
    TableStyleDisplay {
        indentation: child.indentation.or(parent.indentation),
        fonts,
        font_size: child.font_size.or(parent.font_size),
        font_size_complex: child.font_size_complex.or(parent.font_size_complex),
        bold: child.bold.or(parent.bold),
        italic: child.italic.or(parent.italic),
        text: child.text.or(parent.text),
        color: child.color.or(parent.color),
        conditional,
        row_band_size: child.row_band_size.or(parent.row_band_size),
        col_band_size: child.col_band_size.or(parent.col_band_size),
        fill: child.fill.or(parent.fill),
        first_row,
        band1_fill: child.band1_fill.or(parent.band1_fill),
        band2_fill: child.band2_fill.or(parent.band2_fill),
        borders: match (parent.borders, child.borders) {
            (Some(parent), Some(child)) => Some(merge_table_borders(parent, child)),
            (parent, child) => child.or(parent),
        },
        cell_margins: match (parent.cell_margins, child.cell_margins) {
            (Some(parent), Some(child)) => Some(merge_table_margins(parent, child)),
            (parent, child) => child.or(parent),
        },
    }
}

fn apply_to_active_run_properties(
    styles: &mut StylesPart,
    current_style: &mut Option<StyleDefinition>,
    state: &StyleParseState,
    apply: impl FnOnce(&mut RunProperties),
) {
    if state.in_style_run_properties {
        if let Some(properties) = current_style
            .as_mut()
            .and_then(|style| style.run_properties.as_mut())
        {
            apply(properties);
        }
    } else if state.in_doc_default_run_properties {
        if let Some(properties) = styles.doc_default_run_properties.as_mut() {
            apply(properties);
        }
    }
}

/// Minimal representation of a paragraph style used by the renderer.
#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct StyleDefinition {
    pub style_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    pub based_on: Option<String>,
    /// `w:next`: the style Word gives the paragraph created by Enter at the
    /// end of a paragraph in this style (a heading is followed by Normal).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_style: Option<String>,
    /// The other half of a Word linked paragraph/character style pair.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub linked_style: Option<String>,
    /// `w:semiHidden`; hidden from galleries while remaining addressable by id.
    #[serde(default)]
    pub semi_hidden: bool,
    #[serde(default)]
    pub is_default: bool,
    pub numbering: Option<Numbering>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub paragraph_properties: Option<ParagraphProperties>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub run_properties: Option<RunProperties>,
}

fn handle_table_cell_margin_style_start(
    element: &BytesStart,
    current: &mut Option<(String, TableCellMarginStyleDefinition)>,
    in_cell_margins: &mut bool,
) {
    match element.name().as_ref() {
        b"w:basedOn" => {
            if let Some((_, definition)) = current.as_mut() {
                definition.based_on = attr_value(element, b"w:val").map(Cow::into_owned);
            }
        }
        b"w:tblCellMar" if current.is_some() => *in_cell_margins = true,
        b"w:top" | b"w:bottom" | b"w:left" | b"w:right" | b"w:start" | b"w:end"
            if *in_cell_margins =>
        {
            let width_type = attr_value(element, b"w:type").unwrap_or(Cow::Borrowed("dxa"));
            if width_type != "dxa" {
                return;
            }
            let Some(points) = attr_value(element, b"w:w")
                .and_then(|value| value.parse::<f32>().ok())
                .map(|twips| twips / 20.0)
            else {
                return;
            };
            let Some((_, definition)) = current.as_mut() else {
                return;
            };
            let margins = definition
                .margins
                .get_or_insert_with(TableCellMargins::default);
            match element.name().as_ref() {
                b"w:top" => margins.top = Some(points),
                b"w:bottom" => margins.bottom = Some(points),
                b"w:left" => margins.left = Some(points),
                b"w:right" => margins.right = Some(points),
                b"w:start" => margins.start = Some(points),
                b"w:end" => margins.end = Some(points),
                _ => {}
            }
        }
        _ => {}
    }
}

fn merge_table_cell_margins(parent: TableCellMargins, child: TableCellMargins) -> TableCellMargins {
    TableCellMargins {
        top: child.top.or(parent.top),
        bottom: child.bottom.or(parent.bottom),
        left: child.left.or(parent.left),
        right: child.right.or(parent.right),
        start: child.start.or(parent.start),
        end: child.end.or(parent.end),
    }
}

// Attribute values are usually valid UTF-8 borrowed from the event. Keep them
// borrowed while inspecting tokens or numbers, and own only retained values.
fn attr_value<'a>(element: &'a BytesStart<'_>, key: &[u8]) -> Option<Cow<'a, str>> {
    // Keep short attribute lists on the stack and spill longer ones to the heap.
    // Replay duplicates and invalid syntax with the original checks to preserve
    // quick-xml's error recovery before the requested key.
    let mut seen = [b"".as_slice(); 8];
    let mut seen_len = 0;
    let mut overflow = Vec::new();
    let mut attributes = element.attributes();
    attributes.with_checks(false);
    let attr = loop {
        match attributes.next() {
            Some(Ok(attr))
                if !seen[..seen_len].contains(&attr.key.into_inner())
                    && !overflow.contains(&attr.key.into_inner()) =>
            {
                if attr.key.as_ref() == key {
                    break attr;
                }
                if seen_len < seen.len() {
                    seen[seen_len] = attr.key.into_inner();
                    seen_len += 1;
                } else {
                    overflow.push(attr.key.into_inner());
                }
            }
            Some(_) => {
                break element
                    .attributes()
                    .flatten()
                    .find(|attr| attr.key.as_ref() == key)?;
            }
            None => return None,
        }
    };
    Some(match attr.value {
        Cow::Borrowed(value) => String::from_utf8_lossy(value),
        Cow::Owned(value) => Cow::Owned(String::from_utf8_lossy(&value).into_owned()),
    })
}

// Read several first-match values together. Any duplicate or invalid attribute
// replays the original per-key lookup, including quick-xml's recovery rules.
fn attr_values<'a, const N: usize>(
    element: &'a BytesStart<'_>,
    keys: [&[u8]; N],
) -> [Option<Cow<'a, str>>; N] {
    let mut values: [Option<Cow<'a, [u8]>>; N] = std::array::from_fn(|_| None);
    let mut remaining = N;
    let mut seen = [b"".as_slice(); 8];
    let mut seen_len = 0;
    let mut overflow = Vec::new();
    let mut attributes = element.attributes();
    attributes.with_checks(false);
    while remaining > 0 {
        let attr = match attributes.next() {
            Some(Ok(attr))
                if !seen[..seen_len].contains(&attr.key.into_inner())
                    && !overflow.contains(&attr.key.into_inner()) =>
            {
                attr
            }
            Some(_) => return keys.map(|key| attr_value(element, key)),
            None => break,
        };
        for (value, key) in values.iter_mut().zip(keys) {
            if value.is_none() && attr.key.as_ref() == key {
                *value = Some(attr.value.clone());
                remaining -= 1;
            }
        }
        if remaining == 0 {
            break;
        }
        if seen_len < seen.len() {
            seen[seen_len] = attr.key.into_inner();
            seen_len += 1;
        } else {
            overflow.push(attr.key.into_inner());
        }
    }
    values.map(|value| {
        value.map(|value| match value {
            Cow::Borrowed(value) => String::from_utf8_lossy(value),
            Cow::Owned(value) => Cow::Owned(String::from_utf8_lossy(&value).into_owned()),
        })
    })
}

fn normalize_style_lookup_key(value: &str) -> String {
    value
        .trim()
        .chars()
        .filter_map(|ch| {
            if ch.is_whitespace() || ch == '_' || ch == '-' {
                None
            } else {
                Some(ch.to_ascii_lowercase())
            }
        })
        .collect()
}

fn parse_on_off_value(raw: &str) -> bool {
    let raw = raw.trim();
    raw != "0" && !raw.eq_ignore_ascii_case("false") && !raw.eq_ignore_ascii_case("off")
}

/// Parses `ST_Underline` as an effective on/off value.
///
/// Unlike the generic OOXML on/off type, underline uses the dedicated token
/// `none` to disable the decoration. Other line-style tokens (`single`,
/// `double`, `wave`, and so on) all mean that an underline is present.
fn parse_underline_value(raw: &str) -> bool {
    !raw.trim().eq_ignore_ascii_case("none") && parse_on_off_value(raw)
}

fn parse_on_off_attr(element: &BytesStart, key: &[u8]) -> bool {
    attr_value(element, key)
        .as_deref()
        .map(parse_on_off_value)
        .unwrap_or(true)
}

fn parse_font_size(element: &BytesStart) -> Option<f32> {
    parse_half_points(&attr_value(element, b"w:val")?)
}

/// `w:sz` and `w:szCs` in points. Some producers write a fraction of a half
/// point, which Word drops: it sets `21.12` at 10.5pt and `37.92` at 18.5pt.
pub(crate) fn parse_half_points(value: &str) -> Option<f32> {
    value.parse::<f32>().ok().map(|size| size.trunc() / 2.0)
}

/// A length in twips. Word for Mac 16.118 drops the fraction some producers
/// write, as it does in a font size.
pub(crate) fn parse_twips(value: &str) -> Option<f32> {
    let twips = value.parse::<f32>().ok()?;
    // Nearly every length is a whole number, which `trunc`, a library call on
    // x86-64, need not see.
    if twips as i32 as f32 == twips {
        return Some(twips);
    }
    Some(twips.trunc())
}

fn parse_indent_definition(element: &BytesStart) -> Option<Indent> {
    let mut indent = Indent::default();
    let mut updated = false;

    for attr in element.attributes().flatten() {
        match attr.key.as_ref() {
            b"w:left" => {
                if let Some(value) = parse_twips(&String::from_utf8_lossy(&attr.value)) {
                    indent.left = Some(value / 20.0);
                    updated = true;
                }
            }
            b"w:right" => {
                if let Some(value) = parse_twips(&String::from_utf8_lossy(&attr.value)) {
                    indent.right = Some(value / 20.0);
                    updated = true;
                }
            }
            b"w:start" => {
                if let Some(value) = parse_twips(&String::from_utf8_lossy(&attr.value)) {
                    indent.start = Some(value / 20.0);
                    updated = true;
                }
            }
            b"w:end" => {
                if let Some(value) = parse_twips(&String::from_utf8_lossy(&attr.value)) {
                    indent.end = Some(value / 20.0);
                    updated = true;
                }
            }
            b"w:firstLine" => {
                if let Some(value) = parse_twips(&String::from_utf8_lossy(&attr.value)) {
                    indent.first_line = Some(value / 20.0);
                    updated = true;
                }
            }
            b"w:hanging" => {
                if let Some(value) = parse_twips(&String::from_utf8_lossy(&attr.value)) {
                    indent.hanging = Some(value / 20.0);
                    updated = true;
                }
            }
            b"w:leftChars" => {
                if let Ok(value) = String::from_utf8_lossy(&attr.value).parse::<i32>() {
                    indent.left_chars = Some(value);
                    updated = true;
                }
            }
            b"w:rightChars" => {
                if let Ok(value) = String::from_utf8_lossy(&attr.value).parse::<i32>() {
                    indent.right_chars = Some(value);
                    updated = true;
                }
            }
            b"w:startChars" => {
                if let Ok(value) = String::from_utf8_lossy(&attr.value).parse::<i32>() {
                    indent.start_chars = Some(value);
                    updated = true;
                }
            }
            b"w:endChars" => {
                if let Ok(value) = String::from_utf8_lossy(&attr.value).parse::<i32>() {
                    indent.end_chars = Some(value);
                    updated = true;
                }
            }
            b"w:firstLineChars" => {
                if let Ok(value) = String::from_utf8_lossy(&attr.value).parse::<i32>() {
                    indent.first_line_chars = Some(value);
                    updated = true;
                }
            }
            b"w:hangingChars" => {
                if let Ok(value) = String::from_utf8_lossy(&attr.value).parse::<i32>() {
                    indent.hanging_chars = Some(value);
                    updated = true;
                }
            }
            _ => {}
        }
    }

    updated.then_some(indent)
}

fn parse_spacing_definition(element: &BytesStart) -> Option<Spacing> {
    let mut spacing = Spacing::default();
    let mut line_raw: Option<f32> = None;
    let mut updated = false;
    let (mut before_auto, mut after_auto) = (None, None);

    for attr in element.attributes().flatten() {
        match attr.key.as_ref() {
            b"w:before" => {
                if let Some(value) = parse_twips(&String::from_utf8_lossy(&attr.value)) {
                    spacing.before = Some(value / 20.0);
                    updated = true;
                }
            }
            b"w:after" => {
                if let Some(value) = parse_twips(&String::from_utf8_lossy(&attr.value)) {
                    spacing.after = Some(value / 20.0);
                    updated = true;
                }
            }
            b"w:beforeLines" => {
                if let Ok(value) = String::from_utf8_lossy(&attr.value).parse::<f32>() {
                    spacing.before_lines = Some(value / 100.0);
                    updated = true;
                }
            }
            b"w:afterLines" => {
                if let Ok(value) = String::from_utf8_lossy(&attr.value).parse::<f32>() {
                    spacing.after_lines = Some(value / 100.0);
                    updated = true;
                }
            }
            b"w:line" => {
                if let Some(value) = parse_twips(&String::from_utf8_lossy(&attr.value)) {
                    line_raw = Some(value);
                }
            }
            b"w:lineRule" => {
                let rule = String::from_utf8_lossy(&attr.value);
                spacing.line_rule = Some(match rule.as_ref() {
                    "exactly" => "exact".to_string(),
                    _ => rule.into_owned(),
                });
                updated = true;
            }
            b"w:beforeAutospacing" => {
                before_auto = Some(crate::document::ooxml_on(&attr.value));
            }
            b"w:afterAutospacing" => {
                after_auto = Some(crate::document::ooxml_on(&attr.value));
            }
            _ => {}
        }
    }
    if before_auto.is_some() || after_auto.is_some() {
        spacing.apply_autospacing(before_auto, after_auto);
        updated = true;
    }

    if let Some(raw) = line_raw {
        spacing.set_line_units(raw);
        updated = true;
    }

    updated.then_some(spacing)
}

fn parse_kerning_points(element: &BytesStart) -> Option<f32> {
    for attr in element.attributes().flatten() {
        if attr.key.as_ref() == b"w:val" {
            if let Ok(value) = String::from_utf8_lossy(&attr.value).parse::<f32>() {
                let points = value / 2.0;
                if points.is_finite() && points >= 0.0 {
                    return Some(points);
                }
            }
        }
    }
    None
}

fn parse_text_scale_percent(element: &BytesStart) -> Option<f32> {
    for attr in element.attributes().flatten() {
        if attr.key.as_ref() == b"w:val" {
            if let Ok(value) = String::from_utf8_lossy(&attr.value).parse::<f32>() {
                if value.is_finite() && value > 0.0 {
                    return Some(value);
                }
            }
        }
    }
    None
}

fn parse_fit_text(element: &BytesStart) -> Option<RunFitText> {
    let mut val = None;
    let mut id = None;

    for attr in element.attributes().flatten() {
        match attr.key.as_ref() {
            b"w:val" => {
                val = String::from_utf8_lossy(&attr.value).parse::<u32>().ok();
            }
            b"w:id" => {
                id = String::from_utf8_lossy(&attr.value).parse::<i32>().ok();
            }
            _ => {}
        }
    }

    val.map(|val| RunFitText { val, id })
}

fn apply_run_fonts(props: &mut RunProperties, element: &BytesStart) {
    let fonts = props.fonts.get_or_insert_with(RunFonts::default);
    let mut authored_hint = false;
    let mut authored_name = false;
    // Inspect checked attributes once, and copy only values retained in font slots.
    for attr in element.attributes().flatten() {
        let key = attr.key.as_ref();
        authored_name |= matches!(key, b"w:eastAsia" | b"w:eastAsiaTheme");
        let slot = match key {
            b"w:ascii" => &mut fonts.ascii,
            b"w:hAnsi" => &mut fonts.h_ansi,
            b"w:eastAsia" => &mut fonts.east_asia,
            b"w:cs" => &mut fonts.complex,
            b"w:asciiTheme" => &mut fonts.ascii_theme,
            b"w:hAnsiTheme" => &mut fonts.h_ansi_theme,
            b"w:eastAsiaTheme" => &mut fonts.east_asia_theme,
            b"w:cstheme" => &mut fonts.complex_theme,
            b"w:hint" => {
                let hint = FontHint::from_xml_hint(&String::from_utf8_lossy(&attr.value));
                authored_hint |= hint == Some(FontHint::EastAsia);
                fonts.hint = hint;
                continue;
            }
            _ => continue,
        };
        *slot = Some(Rc::from(String::from_utf8_lossy(&attr.value).as_ref()));
    }
    props.authored_east_asia_font_hint = Some(authored_hint);
    props.authored_east_asia_font_name = Some(authored_name);
    fonts.drop_names_shadowed_by_themes();
    if props.font_family.is_none() {
        if let Some(family) = fonts.preferred_latin() {
            props.font_family = Some(Rc::from(family));
        }
    }
}

// Resolved style toggle values record parity, so a composed style can still
// invert document defaults and the preceding paragraph style. Non-toggle
// properties (including underline and double strike) retain override semantics.
fn merge_style_run_properties(target: &mut RunProperties, source: &RunProperties) {
    let toggles = [
        source
            .bold
            .map(|toggle| target.bold.unwrap_or(false) ^ toggle),
        source
            .bold_complex
            .map(|toggle| target.bold_complex.unwrap_or(false) ^ toggle),
        source
            .italic
            .map(|toggle| target.italic.unwrap_or(false) ^ toggle),
        source
            .italic_complex
            .map(|toggle| target.italic_complex.unwrap_or(false) ^ toggle),
        source
            .caps
            .map(|toggle| target.caps.unwrap_or(false) ^ toggle),
        source
            .small_caps
            .map(|toggle| target.small_caps.unwrap_or(false) ^ toggle),
        source
            .strike
            .map(|toggle| target.strike.unwrap_or(false) ^ toggle),
        source
            .outline
            .map(|toggle| target.outline.unwrap_or(false) ^ toggle),
        source
            .shadow
            .map(|toggle| target.shadow.unwrap_or(false) ^ toggle),
        source
            .emboss
            .map(|toggle| target.emboss.unwrap_or(false) ^ toggle),
        source
            .imprint
            .map(|toggle| target.imprint.unwrap_or(false) ^ toggle),
        source
            .vanish
            .map(|toggle| target.vanish.unwrap_or(false) ^ toggle),
    ];
    merge_run_properties_override(target, source);
    target.bold = toggles[0].or(target.bold);
    target.bold_complex = toggles[1].or(target.bold_complex);
    target.italic = toggles[2].or(target.italic);
    target.italic_complex = toggles[3].or(target.italic_complex);
    target.caps = toggles[4].or(target.caps);
    target.small_caps = toggles[5].or(target.small_caps);
    target.strike = toggles[6].or(target.strike);
    target.outline = toggles[7].or(target.outline);
    target.shadow = toggles[8].or(target.shadow);
    target.emboss = toggles[9].or(target.emboss);
    target.imprint = toggles[10].or(target.imprint);
    target.vanish = toggles[11].or(target.vanish);
}

/// The twelve toggle properties of `$properties`, in one order.
macro_rules! run_toggles {
    ($properties:expr) => {
        [
            $properties.bold,
            $properties.bold_complex,
            $properties.italic,
            $properties.italic_complex,
            $properties.caps,
            $properties.small_caps,
            $properties.strike,
            $properties.outline,
            $properties.shadow,
            $properties.emboss,
            $properties.imprint,
            $properties.vanish,
        ]
    };
}

fn run_toggles_any_on(properties: &RunProperties) -> bool {
    run_toggles!(properties).contains(&Some(true))
}

#[cold]
fn switch_default_toggles(
    resolved: &mut RunProperties,
    style: &RunProperties,
    defaults: &RunProperties,
) {
    let style = run_toggles!(style);
    let defaults = run_toggles!(defaults);
    let toggles = [
        &mut resolved.bold,
        &mut resolved.bold_complex,
        &mut resolved.italic,
        &mut resolved.italic_complex,
        &mut resolved.caps,
        &mut resolved.small_caps,
        &mut resolved.strike,
        &mut resolved.outline,
        &mut resolved.shadow,
        &mut resolved.emboss,
        &mut resolved.imprint,
        &mut resolved.vanish,
    ];
    for (index, toggle) in toggles.into_iter().enumerate() {
        if style[index].is_some() && defaults[index] == Some(true) {
            *toggle = toggle.map(|value| !value);
        }
    }
}

/// Whether `properties` hold nothing that [`StylesPart::default_cell_runs_are_plain`]
/// has to report.
fn run_formatting_is_plain(properties: &RunProperties) -> bool {
    run_toggles!(properties).iter().all(Option::is_none)
        && properties.underline.is_none()
        && properties.double_strike.is_none()
        && properties.baseline.is_none()
        && properties.text_position.is_none()
        && properties.char_spacing.is_none()
        && properties.text_scale.is_none()
        && properties.snap_to_grid.is_none()
        && properties.color.is_none()
}

/// Merges `source` run properties into `target`, with `source` values taking
/// precedence over existing `target` values when both are present.
pub fn merge_run_properties_override(target: &mut RunProperties, source: &RunProperties) {
    if source.bold.is_some() {
        target.bold = source.bold;
    }
    if source.italic.is_some() {
        target.italic = source.italic;
    }
    if source.bold_complex.is_some() {
        target.bold_complex = source.bold_complex;
    }
    if source.rtl.is_some() {
        target.rtl = source.rtl;
    }
    if source.italic_complex.is_some() {
        target.italic_complex = source.italic_complex;
    }
    if source.underline.is_some() {
        target.underline = source.underline;
        target.underline_kind = source.underline_kind.clone();
    }
    // Word inherits missing w:u attributes separately (MS-OI29500 §2.1.100).
    if source.underline_color.is_some() || source.underline_theme_color.is_some() {
        target.underline_color = source.underline_color.clone();
        target.underline_theme_color = source.underline_theme_color.clone();
    }
    if source.strike.is_some() {
        target.strike = source.strike;
    }
    if source.double_strike.is_some() {
        target.double_strike = source.double_strike;
    }
    if source.caps.is_some() {
        target.caps = source.caps;
    }
    if source.small_caps.is_some() {
        target.small_caps = source.small_caps;
    }
    if source.vanish.is_some() {
        target.vanish = source.vanish;
    }
    if source.spec_vanish.is_some() {
        target.spec_vanish = source.spec_vanish;
    }
    if source.shadow.is_some() {
        target.shadow = source.shadow;
    }
    if source.outline.is_some() {
        target.outline = source.outline;
    }
    if source.emboss.is_some() {
        target.emboss = source.emboss;
    }
    if source.imprint.is_some() {
        target.imprint = source.imprint;
    }
    if source.emphasis.is_some() {
        target.emphasis = source.emphasis.clone();
    }
    if source.effect.is_some() {
        target.effect = source.effect.clone();
    }
    if source.baseline.is_some() {
        target.baseline = source.baseline.clone();
    }
    if source.text_position.is_some() {
        target.text_position = source.text_position;
    }
    if source.snap_to_grid.is_some() {
        target.snap_to_grid = source.snap_to_grid;
    }
    if source.char_spacing.is_some() {
        target.char_spacing = source.char_spacing;
    }
    if source.kerning.is_some() {
        target.kerning = source.kerning;
    }
    if source.text_scale.is_some() {
        target.text_scale = source.text_scale;
    }
    if source.fit_text.is_some() {
        target.fit_text = source.fit_text.clone();
    }
    if source.font_size_complex.is_some() {
        target.font_size_complex = source.font_size_complex;
    }
    if source.font_size.is_some() {
        target.font_size = source.font_size;
    }
    if source.font_family.is_some() {
        target.font_family = source.font_family.clone();
    }
    match (&mut target.fonts, source.fonts.as_ref()) {
        (Some(target_fonts), Some(source_fonts)) => {
            target_fonts.merge_from(source_fonts);
        }
        (None, Some(source_fonts)) => {
            target.fonts = Some(source_fonts.clone());
        }
        _ => {}
    }
    if source.language.is_some() {
        target.language = source.language.clone();
    }
    if source.east_asia_language.is_some() {
        target.east_asia_language = source.east_asia_language.clone();
    }
    if source.authored_east_asia_font_hint.is_some() {
        target.authored_east_asia_font_hint = source.authored_east_asia_font_hint;
    }
    if source.authored_east_asia_font_name.is_some() {
        target.authored_east_asia_font_name = source.authored_east_asia_font_name;
    }
    if source.color.is_some() || source.theme_color.is_some() {
        target.color = source.color.clone();
        // Color and its theme reference form one property. A later explicit
        // RGB/automatic color also clears an earlier theme reference.
        target.theme_color = source.theme_color.clone();
    }
    if source.highlight.is_some() {
        target.highlight = source.highlight.clone();
    }
    if source.shading.is_some() {
        target.shading = source.shading.clone();
    }
    if source.border.is_some() {
        target.border = source.border.clone();
    }
    if source.east_asian_layout.is_some() {
        target.east_asian_layout = source.east_asian_layout.clone();
    }
    if source.ruby.is_some() {
        target.ruby = source.ruby.clone();
    }
    // Word 2010 typography and text effects (`w14:ligatures`, `w14:glow`, …)
    // inherit setting by setting, as the other run properties do.
    if let Some(source_effects) = source.text_effects.as_deref() {
        let effects = target.text_effects.get_or_insert_with(Default::default);
        macro_rules! inherit {
            ($($field:ident),*) => {
                $(if source_effects.$field.is_some() {
                    effects.$field = source_effects.$field.clone();
                })*
            };
        }
        if source_effects.stylistic_sets.is_some() || source_effects.stylistic_set.is_some() {
            effects.stylistic_sets = source_effects.stylistic_sets.clone();
            effects.stylistic_set = source_effects.stylistic_set;
        }
        inherit!(
            ligatures,
            number_form,
            number_spacing,
            contextual_alternates,
            scene_3d,
            enclosure
        );
        // An effect element replaces the whole effect. Omitted attributes
        // use its defaults, rather than values from an earlier style.
        if source_effects.glow_color.is_some()
            || source_effects.glow_radius.is_some()
            || source_effects.glow_alpha.is_some()
        {
            effects.glow_color = source_effects.glow_color.clone();
            effects.glow_radius = source_effects.glow_radius;
            effects.glow_alpha = source_effects.glow_alpha;
        }
        if source_effects.outline_color.is_some() || source_effects.outline_width.is_some() {
            effects.outline_color = source_effects.outline_color.clone();
            effects.outline_width = source_effects.outline_width;
        }
    }
}

pub(crate) fn merge_indent_override(target: &mut Indent, source: &Indent) {
    if source.left.is_some() {
        target.left = source.left;
    }
    if source.right.is_some() {
        target.right = source.right;
    }
    if source.start.is_some() {
        target.start = source.start;
    }
    if source.end.is_some() {
        target.end = source.end;
    }
    // A first line and a hanging indent are one property with either sign: the
    // nearest level that sets one, even to zero, replaces the other.
    if source.first_line.is_some() || source.hanging.is_some() {
        target.first_line = source.first_line;
        target.hanging = source.hanging;
    }
    if source.left_chars.is_some() {
        target.left_chars = source.left_chars;
    }
    if source.right_chars.is_some() {
        target.right_chars = source.right_chars;
    }
    if source.start_chars.is_some() {
        target.start_chars = source.start_chars;
    }
    if source.end_chars.is_some() {
        target.end_chars = source.end_chars;
    }
    // Character-based first-line and hanging indents are the two signs
    // of a single property too. An explicit zero on a derived style
    // clears the inherited value even if it uses the opposite sign.
    if source.first_line_chars.is_some() || source.hanging_chars.is_some() {
        target.first_line_chars = source.first_line_chars;
        target.hanging_chars = source.hanging_chars;
    }
}

pub(crate) fn merge_spacing_override(target: &mut Spacing, source: &Spacing) {
    let mut resolved = source.clone();
    resolved.inherit_spacing_sides_from(target);
    target.before = resolved.before;
    target.before_lines = resolved.before_lines;
    target.before_auto = resolved.before_auto;
    target.before_auto_setting = resolved.before_auto_setting;
    target.before_auto_fallback = resolved.before_auto_fallback;
    target.after = resolved.after;
    target.after_lines = resolved.after_lines;
    target.after_auto = resolved.after_auto;
    target.after_auto_setting = resolved.after_auto_setting;
    target.after_auto_fallback = resolved.after_auto_fallback;
    if source.line.is_some() {
        target.line = source.line;
    }
    if source.line_rule.is_some() {
        target.line_rule = source.line_rule.clone();
    }
}

fn merge_east_asian_settings_override(
    target: &mut EastAsianLineBreakingSettings,
    source: &EastAsianLineBreakingSettings,
) {
    target.use_east_asian_layout |= source.use_east_asian_layout;
    if source.kinsoku.is_some() {
        target.kinsoku = source.kinsoku;
    }
    if source.word_wrap.is_some() {
        target.word_wrap = source.word_wrap;
    }
    if source.overflow_punctuation.is_some() {
        target.overflow_punctuation = source.overflow_punctuation;
    }
    if source.top_line_punctuation.is_some() {
        target.top_line_punctuation = source.top_line_punctuation;
    }
    target.balance_single_byte_double_byte_width |= source.balance_single_byte_double_byte_width;
    if source.auto_space_de.is_some() {
        target.auto_space_de = source.auto_space_de;
    }
    if source.auto_space_dn.is_some() {
        target.auto_space_dn = source.auto_space_dn;
    }
    if source.character_spacing_control.is_some() {
        target.character_spacing_control = source.character_spacing_control.clone();
    }
    if !source.no_line_break_before.is_empty() {
        target.no_line_break_before = source.no_line_break_before.clone();
    }
    if !source.no_line_break_after.is_empty() {
        target.no_line_break_after = source.no_line_break_after.clone();
    }
}

/// Merges `source` paragraph properties into `target`, with `source` values
/// taking precedence over existing `target` values when both are present.
pub fn merge_paragraph_properties_override(
    target: &mut ParagraphProperties,
    source: &ParagraphProperties,
) {
    if source.mark_run_properties.is_some() {
        target.mark_run_properties = source.mark_run_properties.clone();
    }
    if source.mark_revision.is_some() {
        target.mark_revision = source.mark_revision.clone();
    }
    if source.alignment.is_some() {
        target.alignment = source.alignment.clone();
    }
    if source.bidi.is_some() {
        target.bidi = source.bidi;
    }
    match (&mut target.spacing, source.spacing.as_ref()) {
        (Some(target_spacing), Some(source_spacing)) => {
            merge_spacing_override(target_spacing, source_spacing);
        }
        (None, Some(source_spacing)) => {
            target.spacing = Some(source_spacing.clone());
        }
        _ => {}
    }
    match (&mut target.indent, source.indent.as_ref()) {
        (Some(target_indent), Some(source_indent)) => {
            merge_indent_override(target_indent, source_indent);
        }
        (None, Some(source_indent)) => {
            target.indent = Some(source_indent.clone());
        }
        _ => {}
    }
    // Tab stops accumulate from parent to child. Keep clears and same-position
    // replacements in cascade order for the layout's tab resolver.
    target.tabs.extend(source.tabs.iter().cloned());
    if source.adjust_right_indent.is_some() {
        target.adjust_right_indent = source.adjust_right_indent;
    }
    if source.snap_to_grid.is_some() {
        target.snap_to_grid = source.snap_to_grid;
    }
    if source.widow_control.is_some() {
        target.widow_control = source.widow_control;
    }
    if source.suppress_auto_hyphens.is_some() {
        target.suppress_auto_hyphens = source.suppress_auto_hyphens;
    }
    if source.page_break_before.is_some() {
        target.page_break_before = source.page_break_before;
    }
    if source.frame.is_some() {
        target.frame = source.frame;
    }
    if source.suppress_line_numbers.is_some() {
        target.suppress_line_numbers = source.suppress_line_numbers;
    }
    if source.keep_lines.is_some() {
        target.keep_lines = source.keep_lines;
    }
    if source.keep_next.is_some() {
        target.keep_next = source.keep_next;
    }
    if source.text_alignment.is_some() {
        target.text_alignment = source.text_alignment.clone();
    }
    if source.mirror_indents.is_some() {
        target.mirror_indents = source.mirror_indents;
    }
    if source.outline_level.is_some() {
        target.outline_level = source.outline_level;
    }
    if source.shading.is_some() {
        target.shading = source.shading.clone();
    }
    if let Some(source_borders) = source.borders.as_ref() {
        let mut borders = source_borders.clone();
        if let Some(inherited) = target.borders.as_ref() {
            borders.inherit_missing_from(inherited);
        }
        target.borders = Some(borders);
    }
    if source.numbering.is_some() {
        target.numbering = source.numbering.clone();
    }
    if source.contextual_spacing.is_some() {
        target.contextual_spacing = source.contextual_spacing;
    }
    match (
        &mut target.east_asian_settings,
        source.east_asian_settings.as_ref(),
    ) {
        (Some(target_settings), Some(source_settings)) => {
            merge_east_asian_settings_override(target_settings, source_settings);
        }
        (None, Some(source_settings)) => {
            target.east_asian_settings = Some(source_settings.clone());
        }
        _ => {}
    }
}

fn ensure_numbering(style: &mut StyleDefinition) {
    if style.numbering.is_none() {
        style.numbering = Some(Numbering {
            id: None,
            level: None,
        });
    }
}

pub(crate) fn parse_tab_definition(element: &BytesStart) -> Option<TabStop> {
    let mut stop = TabStop::default();
    for attr in element.attributes().flatten() {
        match attr.key.as_ref() {
            b"w:val" => {
                stop.kind = Some(String::from_utf8_lossy(&attr.value).into_owned());
            }
            b"w:pos" => {
                if let Ok(value) = String::from_utf8_lossy(&attr.value).parse::<f32>() {
                    stop.position = Some(value / 20.0);
                }
            }
            b"w:leader" => {
                stop.leader = Some(String::from_utf8_lossy(&attr.value).into_owned());
            }
            _ => {}
        }
    }
    if stop.kind.is_none() && stop.position.is_none() && stop.leader.is_none() {
        None
    } else {
        Some(stop)
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn numbering_inheritance_handles_full_chains_and_cycles() {
        let mut part = StylesPart::from_xml(r#"<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
          <w:style w:type="paragraph" w:styleId="A"><w:basedOn w:val="B"/><w:pPr><w:numPr/></w:pPr></w:style>
          <w:style w:type="paragraph" w:styleId="B"><w:basedOn w:val="C"/></w:style>
          <w:style w:type="paragraph" w:styleId="C"><w:pPr><w:numPr><w:numId w:val="7"/></w:numPr></w:pPr></w:style>
        </w:styles>"#).unwrap();
        assert_eq!(
            part.resolve_numbering("A").unwrap().id.as_deref(),
            Some("7")
        );
        let last = part.paragraph_styles.get_mut("C").unwrap();
        last.numbering = None;
        last.based_on = Some("A".into());
        assert!(part.resolve_numbering("A").is_none());
        part.paragraph_styles.get_mut("C").unwrap().based_on = Some("Missing".into());
        assert!(part.resolve_numbering("A").is_none());
        assert!(StylesPart::default().resolve_numbering("Missing").is_none());
    }

    #[test]
    fn windows_unstyled_normal_does_not_inherit_mac_justification() {
        let mac = StylesPart::word_default();
        let windows = StylesPart::word_default_windows();
        assert_eq!(
            mac.resolve_paragraph_properties("a")
                .unwrap()
                .alignment
                .as_deref(),
            Some("both")
        );
        assert_eq!(
            windows
                .resolve_paragraph_properties("a")
                .unwrap()
                .alignment
                .as_deref(),
            Some("left")
        );
        assert_eq!(
            mac.resolve_run_properties("a"),
            windows.resolve_run_properties("a")
        );
    }

    #[test]
    fn missing_word_run_defaults_do_not_replace_style_or_direct_formatting() {
        let mut styles = StylesPart::from_xml(
            r#"<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:style w:type="paragraph" w:default="1" w:styleId="Normal"><w:rPr><w:sz w:val="28"/></w:rPr></w:style></w:styles>"#,
        )
        .unwrap();
        assert!(styles.doc_default_run_properties().is_none());
        styles.inherit_missing_word_run_defaults();
        assert_eq!(styles.doc_default_font_size(), Some(10.5));
        assert!(styles.doc_default_paragraph_properties().is_none());
        let effective = styles.resolve_effective_run_properties(None, None).unwrap();
        assert_eq!(effective.font_size, Some(14.0));
        assert_eq!(effective.fonts.unwrap().ascii.as_deref(), Some("游明朝"));
        let direct = RunProperties {
            font_size: Some(18.0),
            ..Default::default()
        };
        assert_eq!(
            styles
                .resolve_effective_run_properties(None, Some(&direct))
                .unwrap()
                .font_size,
            Some(18.0)
        );
        let before = styles.doc_default_run_properties().cloned();
        styles.inherit_missing_word_run_defaults();
        assert_eq!(styles.doc_default_run_properties(), before.as_ref());
    }

    #[test]
    fn missing_word_run_defaults_preserve_explicit_partial_and_empty_defaults() {
        for defaults in [
            "<w:rPrDefault/>",
            "<w:rPrDefault></w:rPrDefault>",
            "<w:rPrDefault><w:rPr/></w:rPrDefault>",
            "<w:rPrDefault><w:rPr><w:sz w:val=\"24\"/></w:rPr></w:rPrDefault>",
        ] {
            let xml = format!("<w:styles xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\"><w:docDefaults>{defaults}</w:docDefaults></w:styles>");
            let mut styles = StylesPart::from_xml(&xml).unwrap();
            let mut expected = styles
                .doc_default_run_properties()
                .cloned()
                .expect(defaults);
            expected.font_size.get_or_insert(10.0);
            styles.inherit_missing_word_run_defaults();
            assert_eq!(
                styles.doc_default_run_properties(),
                Some(&expected),
                "{defaults}"
            );
        }
    }

    #[test]
    fn a_paragraph_style_the_document_lacks_resolves_as_the_default() {
        let styles = StylesPart::from_xml(
            r#"<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:style w:type="paragraph" w:default="1" w:styleId="Normal"><w:pPr><w:jc w:val="both"/><w:spacing w:after="40"/></w:pPr><w:rPr><w:sz w:val="22"/></w:rPr></w:style></w:styles>"#,
        )
        .expect("styles");
        let paragraph = styles
            .resolve_paragraph_properties("missing")
            .expect("default");
        assert_eq!(paragraph.alignment.as_deref(), Some("both"));
        assert_eq!(
            paragraph.spacing.and_then(|spacing| spacing.after),
            Some(2.0)
        );
        assert_eq!(
            styles
                .resolve_run_properties("missing")
                .and_then(|run| run.font_size),
            Some(11.0)
        );
    }
    use super::*;

    /// `w:szCs` sizes complex-script text only: Word for Mac draws Latin and
    /// Japanese text in a style that declares `w:szCs` alone at the size it
    /// inherits, so the style must not take it as its `w:sz`.
    #[test]
    fn complex_script_size_alone_leaves_the_size_inherited() {
        let xml = r#"<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
<w:docDefaults><w:rPrDefault><w:rPr><w:szCs w:val="40"/></w:rPr></w:rPrDefault></w:docDefaults>
<w:style w:type="paragraph" w:default="1" w:styleId="Normal"><w:rPr><w:sz w:val="20"/></w:rPr></w:style>
<w:style w:type="paragraph" w:styleId="Cs"><w:basedOn w:val="Normal"/><w:rPr><w:szCs w:val="40"/></w:rPr></w:style>
</w:styles>"#;
        let styles = StylesPart::from_xml(xml).expect("styles");
        let defaults = styles.doc_default_run_properties().expect("defaults");
        assert_eq!(defaults.font_size, None);
        assert_eq!(defaults.font_size_complex, Some(20.0));
        let resolved = styles.resolve_run_properties("Cs").expect("style");
        assert_eq!(resolved.font_size, Some(10.0));
        assert_eq!(resolved.font_size_complex, Some(20.0));
    }

    #[test]
    fn auto_spacing_is_fourteen_points_whatever_the_authored_value() {
        // Word's Normal (Web) after an HTML import: `w:before="100"` beside
        // `w:beforeAutospacing="1"` is drawn 14pt, as the paragraph dialog's
        // "auto" says.
        let xml = r#"<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
<w:style w:type="paragraph" w:styleId="Web"><w:pPr><w:spacing w:before="100" w:beforeAutospacing="1" w:after="100" w:afterAutospacing="0"/></w:pPr></w:style>
</w:styles>"#;
        let styles = StylesPart::from_xml(xml).unwrap();
        let spacing = styles
            .resolve_paragraph_properties("Web")
            .unwrap()
            .spacing
            .unwrap();
        assert_eq!(spacing.before, Some(14.0));
        assert_eq!(spacing.after, Some(5.0));
    }

    #[test]
    fn styles_ignore_xml_markup_and_keep_raw_attribute_values() {
        let xml = concat!(
            "\u{feff}<?xml version=\"1.0\"?>",
            "<!DOCTYPE w:styles [<!ENTITY ignored \"unused\">]>",
            "<w:styles><!-- <w:style w:styleId=\"Comment\"/> -->",
            "<![CDATA[<w:style w:styleId=\"Cdata\"/>]]>",
            "<?ignored data?>text &ignored; &#x41;",
            "<w:style w:type=\"paragraph\" w:styleId=\"日本語\">",
            "<w:name w:val=\"A&amp;B > C\"/>",
            "<w:rPr><!-- ignored --><w:b/><![CDATA[</w:rPr>]]></w:rPr>",
            "</w:style></w:styles>",
        );
        let styles = StylesPart::from_xml(xml).unwrap();
        assert_eq!(styles.paragraph_styles.len(), 1);
        let style = styles.get_style("日本語").unwrap();
        assert_eq!(style.name.as_deref(), Some("A&amp;B > C"));
        assert_eq!(style.run_properties.as_ref().unwrap().bold, Some(true));
        assert!(styles.table_styles.is_empty());
    }
    use proptest::prelude::*;

    fn checked_style_attribute_value(element: &BytesStart<'_>, key: &[u8]) -> Option<String> {
        element.attributes().flatten().find_map(|attr| {
            (attr.key.as_ref() == key).then(|| String::from_utf8_lossy(&attr.value).into_owned())
        })
    }

    proptest! {
        #![proptest_config(ProptestConfig { cases: 1024, ..ProptestConfig::default() })]

        #[test]
        fn style_scalar_value_conversions_match_previous_results(
            raw in prop_oneof![
                "[a-fA-F0-9]{6}",
                "#[a-zA-Z0-9]{0,12}",
                "[ \\t]*(0|false|FALSE|off|OFF|auto|AUTO)[ \\t]*",
                prop::collection::vec(any::<char>(), 0..40)
                    .prop_map(|chars| chars.into_iter().collect::<String>()),
            ],
        ) {
            let expected_color = if raw.eq_ignore_ascii_case("auto") || raw.is_empty() {
                None
            } else if raw.starts_with('#') {
                Some(raw.to_ascii_uppercase())
            } else if raw.len() == 6 && raw.chars().all(|ch| ch.is_ascii_hexdigit()) {
                Some(format!("#{}", raw.to_ascii_uppercase()))
            } else {
                Some(raw.clone())
            };
            prop_assert_eq!(normalize_ooxml_color(Cow::Borrowed(&raw)), expected_color.clone());
            prop_assert_eq!(normalize_ooxml_color(Cow::Owned(raw.clone())), expected_color);
            let expected_on_off = !matches!(raw.trim().to_ascii_lowercase().as_str(), "0" | "false" | "off");
            prop_assert_eq!(parse_on_off_value(&raw), expected_on_off);
        }
    }

    #[test]
    fn style_spacing_and_tabs_preserve_raw_and_lossy_values() {
        for (raw, rule, line) in [
            (b"exactly".as_slice(), "exact", 24.0),
            (b"atLeast", "atLeast", 24.0),
            (b"auto", "auto", 2.0),
            (b"EXACTLY", "EXACTLY", 2.0),
            (b"", "", 2.0),
            (b"A&amp;B", "A&amp;B", 2.0),
            (b"exac\xfftly", "exac\u{fffd}tly", 2.0),
        ] {
            let mut event = BytesStart::new("w:spacing");
            event.push_attribute((b"w:lineRule".as_slice(), raw));
            event.push_attribute((b"w:line".as_slice(), b"480".as_slice()));
            let spacing = parse_spacing_definition(&event).unwrap();
            assert_eq!(spacing.line_rule.as_deref(), Some(rule));
            assert_eq!(spacing.line, Some(line));
        }
        for raw in [
            b"720".as_slice(),
            b"NaN",
            b"inf",
            b"-40",
            b" 720 ",
            b"720\xff",
        ] {
            let mut event = BytesStart::new("w:tab");
            event.push_attribute((b"w:val".as_slice(), b"left\xff".as_slice()));
            event.push_attribute((b"w:pos".as_slice(), raw));
            event.push_attribute((b"w:leader".as_slice(), b"A&amp;\xffB".as_slice()));
            let stop = parse_tab_definition(&event).unwrap();
            let expected = String::from_utf8_lossy(raw)
                .to_string()
                .parse::<f32>()
                .ok()
                .map(|value| value / 20.0);
            assert_eq!(stop.position.map(f32::to_bits), expected.map(f32::to_bits));
            assert_eq!(stop.kind.as_deref(), Some("left\u{fffd}"));
            assert_eq!(stop.leader.as_deref(), Some("A&amp;\u{fffd}B"));
        }
    }

    #[test]
    fn style_header_metadata_initializes_all_table_views() {
        for empty in [false, true] {
            for (attributes, id, is_default) in [
                (r#"w:type="table" w:styleId="T" w:default="1""#, "T", true),
                (
                    r#"w:default=" OFF " w:styleId="A&amp;B" w:type="table""#,
                    "A&amp;B",
                    false,
                ),
                (
                    r#"w:type="table" w:type="paragraph" w:default="ON" w:default="0" w:styleId="First" w:styleId="Second""#,
                    "First",
                    true,
                ),
            ] {
                let ending = if empty { "/>" } else { "></w:style>" };
                let xml = format!("<w:styles><w:style {attributes}{ending}</w:styles>");
                let part = StylesPart::from_xml(&xml).unwrap();
                let paragraph = &part.table_paragraph_styles[id];
                let table = &part.table_styles[id];
                assert_eq!(paragraph.style_id, id);
                assert_eq!(table.style_id, id);
                assert_eq!(paragraph.is_default, is_default);
                assert_eq!(table.is_default, is_default);
                assert_eq!(part.default_table_style_id(), is_default.then_some(id));
                // Empty styles never received the separate margin pass's End event.
                assert_eq!(part.table_cell_margin_styles.contains_key(id), !empty);
            }
        }
    }

    #[test]
    fn style_attribute_batch_preserves_raw_values_and_early_matches() {
        let mut event = BytesStart::new("w:style");
        event.push_attribute((b"w:type".as_slice(), b"table\xff".as_slice()));
        event.push_attribute((b"w:styleId".as_slice(), b"A&amp;B".as_slice()));
        event.push_attribute((b"w:default".as_slice(), b"1".as_slice()));
        let keys = [b"w:type".as_slice(), b"w:styleId", b"w:default"];
        assert_eq!(
            attr_values(&event, keys).map(|v| v.map(Cow::into_owned)),
            keys.map(|key| checked_style_attribute_value(&event, key))
        );
        let early = BytesStart::from_content(
            r#"w:style w:type="table" w:styleId="T" w:default="1" broken"#,
            7,
        );
        assert_eq!(
            attr_values(&early, keys).map(|v| v.map(Cow::into_owned)),
            keys.map(|key| checked_style_attribute_value(&early, key))
        );
        assert_eq!(attr_values::<0>(&early, []), []);
    }

    #[test]
    fn style_attribute_lookup_preserves_checked_recovery() {
        for attributes in [
            "",
            r#"w:val="first" w:val="second""#,
            r#"w:val=invalid w:val="second" w:type="paragraph""#,
            r#"w:unused="first" w:unused="two words" w:val="last""#,
            r#"w:unused="first" w:unused="two w:val='inside'" w:val="outside""#,
            r#"broken w:val="value""#,
            r#"w:unused=invalid w:val="value""#,
            r#"w:unused="unterminated w:val='value'"#,
            r#"a="0" b="1" c="2" d="3" e="4" f="5" g="6" h="7" w:val="last""#,
            r#"a="0" b="1" c="2" d="3" e="4" f="5" g="6" h="7" a="two words" w:val="last""#,
            r#"a="0" b="1" c="2" d="3" e="4" f="5" g="6" h="7" i="8" i="two w:val='inside'" w:val="outside""#,
        ] {
            let event = BytesStart::from_content(format!("w:style {attributes}"), 7);
            let keys = [
                b"w:val".as_slice(),
                b"w:type",
                b"w:unused",
                b"missing",
                b"w:val",
            ];
            assert_eq!(
                attr_values(&event, keys).map(|v| v.map(Cow::into_owned)),
                keys.map(|key| checked_style_attribute_value(&event, key))
            );
            for key in keys {
                assert_eq!(
                    attr_value(&event, key).as_deref(),
                    checked_style_attribute_value(&event, key).as_deref(),
                    "{attributes}, key {key:?}",
                );
            }
        }
    }

    proptest! {
        #![proptest_config(ProptestConfig { cases: 1024, ..ProptestConfig::default() })]

        #[test]
        fn style_attribute_lookup_matches_checked_iterator(
            fragments in prop::collection::vec(
                prop_oneof![
                    Just(r#"w:val="value""#.to_owned()),
                    Just(r#"w:val='second'"#.to_owned()),
                    Just(r#"w:type="paragraph""#.to_owned()),
                    Just(r#"x="one w:val='inside'""#.to_owned()),
                    Just("w:val=unquoted".to_owned()),
                    Just("broken".to_owned()),
                    "[a-zA-Z0-9:=\"' &;\t]{0,24}",
                ],
                0..18,
            ),
        ) {
            let event = BytesStart::from_content(format!("w:style {}", fragments.join(" ")), 7);
            let keys = [b"w:val".as_slice(), b"w:type", b"x", b"missing", b"w:val"];
            prop_assert_eq!(attr_values(&event, keys).map(|v| v.map(Cow::into_owned)), keys.map(|key| checked_style_attribute_value(&event, key)));
            for key in keys {
                prop_assert_eq!(
                    attr_value(&event, key).map(Cow::into_owned),
                    checked_style_attribute_value(&event, key),
                );
            }
        }
    }

    #[test]
    fn run_font_attributes_keep_existing_slots_and_raw_values() {
        let mut props = RunProperties {
            font_family: Some("keep family".into()),
            fonts: Some(RunFonts {
                h_ansi: Some("keep hAnsi".into()),
                complex: Some("shadowed".into()),
                ..RunFonts::default()
            }),
            ..RunProperties::default()
        };
        let mut event = BytesStart::new("w:rFonts");
        for (key, value) in [
            ("w:ascii", "A&B"),
            ("w:eastAsia", "East Asian face"),
            ("w:eastAsiaTheme", "minorEastAsia"),
            ("w:cstheme", "minorBidi"),
            ("w:hint", " EASTASIA "),
            ("w:unused", "ignored"),
        ] {
            event.push_attribute((key, value));
        }
        apply_run_fonts(&mut props, &event);
        let fonts = props.fonts.as_ref().unwrap();
        assert_eq!(fonts.ascii.as_deref(), Some("A&amp;B"));
        assert_eq!(fonts.h_ansi.as_deref(), Some("keep hAnsi"));
        assert_eq!(fonts.east_asia, None);
        assert_eq!(fonts.complex, None);
        assert_eq!(fonts.east_asia_theme.as_deref(), Some("minorEastAsia"));
        assert_eq!(fonts.complex_theme.as_deref(), Some("minorBidi"));
        assert_eq!(fonts.hint, Some(FontHint::EastAsia));
        assert_eq!(props.font_family.as_deref(), Some("keep family"));
        assert_eq!(props.authored_east_asia_font_hint, Some(true));
        assert_eq!(props.authored_east_asia_font_name, Some(true));

        let previous_fonts = props.fonts.clone();
        apply_run_fonts(&mut props, &BytesStart::new("w:rFonts"));
        assert_eq!(props.fonts, previous_fonts);
        assert_eq!(props.authored_east_asia_font_hint, Some(false));
        assert_eq!(props.authored_east_asia_font_name, Some(false));
    }

    #[test]
    fn run_font_attributes_keep_duplicate_checks_and_lossy_decoding() {
        let mut event = BytesStart::new("w:rFonts");
        for (key, value) in [
            (b"w:ascii".as_slice(), b"A\xffB".as_slice()),
            (b"w:ascii".as_slice(), b"duplicate".as_slice()),
            (b"w:hAnsi".as_slice(), b"Latin".as_slice()),
            (b"w:hint".as_slice(), b"eastAsia".as_slice()),
            (b"w:hint".as_slice(), b"default".as_slice()),
        ] {
            event.push_attribute((key, value));
        }
        let mut props = RunProperties::default();
        apply_run_fonts(&mut props, &event);
        let fonts = props.fonts.as_ref().unwrap();
        assert_eq!(fonts.ascii.as_deref(), Some("A\u{fffd}B"));
        assert_eq!(fonts.h_ansi.as_deref(), Some("Latin"));
        assert_eq!(fonts.hint, Some(FontHint::EastAsia));
        assert_eq!(props.font_family.as_deref(), Some("A\u{fffd}B"));
        assert_eq!(props.authored_east_asia_font_hint, Some(true));
        assert_eq!(props.authored_east_asia_font_name, Some(false));
    }

    #[test]
    fn style_attribute_values_keep_raw_entities_and_duplicate_handling() {
        let mut event = BytesStart::new("w:style");
        for (key, value) in [
            ("w:val", "A&B"),
            ("w:val", "ignored duplicate"),
            ("w:type", "paragraph"),
            ("w:empty", ""),
        ] {
            event.push_attribute((key, value));
        }
        assert_eq!(attr_value(&event, b"w:val").as_deref(), Some("A&amp;B"));
        assert_eq!(attr_value(&event, b"w:type").as_deref(), Some("paragraph"));
        assert_eq!(attr_value(&event, b"w:empty").as_deref(), Some(""));
        assert_eq!(attr_value(&event, b"w:missing"), None);
    }

    #[test]
    fn style_attribute_values_keep_lossy_decoding_and_color_fallback() {
        let mut event = BytesStart::new("w:color");
        event.push_attribute((b"w:val".as_slice(), b"A\xffB".as_slice()));
        let value = attr_value(&event, b"w:val").unwrap();
        assert_eq!(value, "A\u{fffd}B");
        assert_eq!(value.parse::<u32>().ok(), None);
        assert_eq!(normalize_ooxml_color(value).as_deref(), Some("A\u{fffd}B"));
    }

    #[test]
    fn reused_styles_keep_table_data_on_xml_error_and_replace_it_on_success() {
        let mut styles = StylesPart::from_xml(
            r#"<w:styles><w:style w:type="table" w:styleId="Seed" w:default="1"><w:name w:val="Seed Table"/><w:tblPr><w:tblCellMar><w:left w:w="108"/></w:tblCellMar></w:tblPr></w:style></w:styles>"#,
        )
        .unwrap();
        let old_gallery = serde_json::to_value(styles.table_style_infos()).unwrap();
        let old_margins = styles.resolve_table_cell_margins("Seed").unwrap();
        let new_xml = r#"<w:styles><w:style w:type="paragraph" w:styleId="NewParagraph"><w:pPr><w:jc w:val="center"/></w:pPr></w:style><w:style w:type="table" w:styleId="NewTable"><w:tblPr><w:tblCellMar><w:left w:w="200"/></w:tblCellMar></w:tblPr></w:style>"#;

        assert!(styles.parse(&format!("{new_xml}</wrong>")).is_err());
        assert!(styles.get_style("NewParagraph").is_some());
        assert_eq!(
            serde_json::to_value(styles.table_style_infos()).unwrap(),
            old_gallery
        );
        assert_eq!(
            styles.resolve_table_cell_margins("Seed").unwrap().left,
            old_margins.left
        );
        assert!(styles.resolve_table_cell_margins("NewTable").is_none());
        assert!(styles.resolve_table_style("NewTable").is_none());
        assert_eq!(styles.default_table_style_id(), Some("Seed"));

        styles.parse(&format!("{new_xml}</w:styles>")).unwrap();
        assert!(styles.get_style("NewParagraph").is_some());
        assert!(styles.resolve_table_style("Seed").is_none());
        assert!(styles.resolve_table_cell_margins("Seed").is_none());
        assert_eq!(styles.default_table_style_id(), None);
        assert_eq!(styles.table_style_infos()[0].style_id, "NewTable");
        assert_eq!(
            styles.resolve_table_cell_margins("NewTable").unwrap().left,
            Some(10.0)
        );
    }

    #[test]
    fn empty_table_elements_keep_the_existing_margin_and_display_rules() {
        let styles = StylesPart::from_xml(
            r#"<w:styles><w:style w:type="table" w:styleId="Empty"/><w:style w:type="table" w:styleId="Margins"><w:tblPr><w:tblCellMar/><w:left w:w="100"/></w:tblPr></w:style></w:styles>"#,
        )
        .unwrap();
        assert!(styles.resolve_table_style("Empty").is_some());
        assert!(styles.resolve_table_cell_margins("Empty").is_none());
        assert_eq!(
            styles.resolve_table_cell_margins("Margins").unwrap().left,
            Some(5.0)
        );
        assert!(styles
            .resolve_table_style("Margins")
            .unwrap()
            .cell_margins
            .is_none());
    }

    // The original resolver is the oracle for traversal order, missing parents,
    // and cycles, independently of the inline/overflow chain representation.
    fn resolve_paragraph_properties_reference(
        styles: &HashMap<String, StyleDefinition>,
        style_id: &str,
    ) -> Option<ParagraphProperties> {
        let mut current = Some(style_id);
        let mut visited = HashSet::new();
        let mut chain = Vec::new();
        while let Some(id) = current {
            if !visited.insert(id) {
                break;
            }
            let Some(style) = styles.get(id) else {
                break;
            };
            chain.push(style);
            current = style.based_on.as_deref();
        }
        let mut resolved = ParagraphProperties::default();
        let mut has_any = false;
        for style in chain.iter().rev() {
            if let Some(props) = &style.paragraph_properties {
                merge_paragraph_properties_override(&mut resolved, props);
                has_any = true;
            }
        }
        has_any.then_some(resolved)
    }

    #[test]
    fn paragraph_style_chains_preserve_precedence_and_cycles_across_inline_boundary() {
        for depth in [1, 7, 8, 9, 16, 64] {
            for cycle in [None, Some(0), Some(depth / 2), Some(depth - 1)] {
                let definitions: HashMap<_, _> = (0..depth)
                    .map(|index| {
                        let parent = if index + 1 < depth {
                            Some(index + 1)
                        } else {
                            cycle
                        };
                        (
                            format!("Style{index}"),
                            StyleDefinition {
                                // Lookup keys, rather than metadata IDs, identify cycles.
                                style_id: "shared metadata ID".into(),
                                based_on: parent.map(|index| format!("Style{index}")),
                                paragraph_properties: Some(ParagraphProperties {
                                    alignment: Some(Rc::from(if index == 0 {
                                        "left"
                                    } else {
                                        "right"
                                    })),
                                    spacing: (index == depth - 1).then_some(Spacing {
                                        after: Some(12.0),
                                        ..Default::default()
                                    }),
                                    ..Default::default()
                                }),
                                ..Default::default()
                            },
                        )
                    })
                    .collect();
                let styles = StylesPart {
                    paragraph_styles: definitions.clone(),
                    table_paragraph_styles: definitions,
                    ..Default::default()
                };
                let expected = styles.resolve_paragraph_properties("Style0").unwrap();
                assert_eq!(expected.alignment.as_deref(), Some("left"));
                assert_eq!(expected.spacing.as_ref().unwrap().after, Some(12.0));
                let reference =
                    resolve_paragraph_properties_reference(&styles.paragraph_styles, "Style0");
                assert_eq!(
                    serde_json::to_value(&expected).unwrap(),
                    serde_json::to_value(reference).unwrap()
                );
                assert_eq!(
                    serde_json::to_value(styles.resolve_table_paragraph_properties("Style0"))
                        .unwrap(),
                    serde_json::to_value(expected).unwrap()
                );
            }
        }
    }

    #[test]
    fn paragraph_style_resolution_distinguishes_absent_and_empty_properties() {
        let mut styles = StylesPart::new();
        assert!(styles.resolve_paragraph_properties("missing").is_none());
        styles.paragraph_styles.insert(
            "Leaf".into(),
            StyleDefinition {
                based_on: Some("missing".into()),
                ..Default::default()
            },
        );
        assert!(styles.resolve_paragraph_properties("Leaf").is_none());
        styles
            .paragraph_styles
            .get_mut("Leaf")
            .unwrap()
            .paragraph_properties = Some(ParagraphProperties::default());
        assert!(styles.resolve_paragraph_properties("Leaf").is_some());
        assert!(styles.resolve_paragraph_properties("leaf").is_none());
    }

    proptest! {
        #![proptest_config(ProptestConfig { cases: 256, ..ProptestConfig::default() })]

        #[test]
        fn paragraph_style_resolution_matches_original_for_arbitrary_graphs(
            nodes in prop::collection::vec(
                (prop::option::of(0usize..42), any::<bool>(), prop::option::of(any::<bool>())),
                0..40,
            ),
        ) {
            let styles: HashMap<_, _> = nodes.iter().enumerate().map(|(index, (parent, has_props, bidi))| {
                (format!("Style{index}"), StyleDefinition {
                    style_id: "same ID in every definition".into(),
                    based_on: parent.map(|index| format!("Style{index}")),
                    paragraph_properties: has_props.then(|| ParagraphProperties {
                        alignment: Some(Rc::from(format!("alignment{index}"))),
                        bidi: *bidi,
                        ..Default::default()
                    }),
                    ..Default::default()
                })
            }).collect();
            for index in 0..=nodes.len() {
                let id = format!("Style{index}");
                let expected = resolve_paragraph_properties_reference(&styles, &id);
                let actual = StylesPart::resolve_style_paragraph_properties(&styles, &id);
                prop_assert_eq!(serde_json::to_value(actual).unwrap(), serde_json::to_value(expected).unwrap());
            }
        }
    }

    #[test]
    fn run_grid_switch_inherits_and_overrides_independently_of_paragraph_grid() {
        let xml = r#"<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
    <w:docDefaults><w:rPrDefault><w:rPr><w:snapToGrid w:val="off"/></w:rPr></w:rPrDefault></w:docDefaults>
    <w:style w:type="paragraph" w:styleId="Base"><w:pPr><w:snapToGrid/></w:pPr><w:rPr><w:snapToGrid w:val="0"/></w:rPr></w:style>
    <w:style w:type="paragraph" w:styleId="Inherited"><w:basedOn w:val="Base"/></w:style>
    <w:style w:type="paragraph" w:styleId="On"><w:basedOn w:val="Base"/><w:rPr><w:snapToGrid></w:snapToGrid></w:rPr></w:style>
    <w:style w:type="character" w:styleId="Off"><w:rPr><w:snapToGrid w:val="false"/></w:rPr></w:style>
    </w:styles>"#;
        let styles = StylesPart::from_xml(xml).unwrap();
        assert_eq!(
            styles.doc_default_run_properties().unwrap().snap_to_grid,
            Some(false)
        );
        assert_eq!(
            styles
                .resolve_run_properties("Inherited")
                .unwrap()
                .snap_to_grid,
            Some(false)
        );
        assert_eq!(
            styles.resolve_run_properties("On").unwrap().snap_to_grid,
            Some(true)
        );
        assert_eq!(
            styles
                .resolve_character_run_properties("Off")
                .unwrap()
                .snap_to_grid,
            Some(false)
        );
        assert_eq!(
            styles
                .resolve_paragraph_properties("Base")
                .unwrap()
                .snap_to_grid,
            Some(true)
        );
    }

    #[test]
    fn style_run_properties_read_character_spacing() {
        let xml = r#"<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
<w:style w:type="paragraph" w:styleId="Title"><w:pPr><w:spacing w:after="300"/></w:pPr>
<w:rPr><w:spacing w:val="5"/></w:rPr></w:style></w:styles>"#;
        let styles = StylesPart::from_xml(xml).unwrap();
        assert_eq!(
            styles.resolve_run_properties("Title").unwrap().char_spacing,
            Some(0.25)
        );
    }

    #[test]
    fn theme_attribute_shadows_the_font_name_of_the_same_element() {
        let xml = r#"<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
<w:style w:type="paragraph" w:styleId="Title"><w:rPr>
<w:rFonts w:asciiTheme="majorHAnsi" w:hAnsiTheme="majorHAnsi" w:ascii="Arial" w:hAnsi="Arial" w:eastAsia="MS Mincho"/>
</w:rPr></w:style></w:styles>"#;
        let styles = StylesPart::from_xml(xml).unwrap();
        let fonts = styles
            .resolve_run_properties("Title")
            .unwrap()
            .fonts
            .unwrap();
        assert_eq!(fonts.ascii, None);
        assert_eq!(fonts.h_ansi, None);
        assert_eq!(fonts.ascii_theme.as_deref(), Some("majorHAnsi"));
        assert_eq!(fonts.east_asia.as_deref(), Some("MS Mincho"));
    }

    #[test]
    fn paragraph_style_spacing_uses_hundredths_of_a_line() {
        let xml = r#"<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
          <w:style w:type="paragraph" w:styleId="lineSpacing">
            <w:pPr><w:spacing w:beforeLines="50" w:afterLines="150" w:line="360" w:lineRule="auto"/></w:pPr>
          </w:style></w:styles>"#;
        let part = StylesPart::from_xml(xml).unwrap();
        let spacing = part
            .get_style("lineSpacing")
            .unwrap()
            .paragraph_properties
            .as_ref()
            .unwrap()
            .spacing
            .as_ref()
            .unwrap();
        assert_eq!(spacing.before_lines, Some(0.5));
        assert_eq!(spacing.after_lines, Some(1.5));
        assert_eq!(spacing.line, Some(1.5));
    }

    #[test]
    fn paragraph_override_exposes_direct_numbering_to_caret_consumers() {
        let mut target = ParagraphProperties::default();
        let source = ParagraphProperties {
            numbering: Some(Numbering {
                id: Some("1000".to_string()),
                level: Some(7),
            }),
            ..ParagraphProperties::default()
        };
        merge_paragraph_properties_override(&mut target, &source);
        let numbering = target.numbering.expect("numbering copied");
        assert_eq!(numbering.id.as_deref(), Some("1000"));
        assert_eq!(numbering.level, Some(7));
    }

    #[test]
    fn paragraph_direction_is_inherited_and_can_be_explicitly_overridden() {
        let mut target = ParagraphProperties {
            bidi: Some(true),
            ..ParagraphProperties::default()
        };
        let source = ParagraphProperties {
            bidi: Some(false),
            ..ParagraphProperties::default()
        };
        merge_paragraph_properties_override(&mut target, &source);
        assert_eq!(target.bidi, Some(false));
    }

    #[test]
    fn parses_paragraph_style_direction() {
        let xml = r#"
<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
  <w:style w:type="paragraph" w:styleId="rtlStyle">
    <w:pPr><w:bidi/></w:pPr>
  </w:style>
</w:styles>
"#;
        let part = StylesPart::from_xml(xml).expect("parse styles");
        let bidi = part
            .get_style("rtlStyle")
            .and_then(|style| style.paragraph_properties.as_ref())
            .and_then(|props| props.bidi);
        assert_eq!(bidi, Some(true));
    }

    #[test]
    fn derived_styles_clear_the_opposite_character_indent() {
        let mut indent = Indent {
            left_chars: Some(100),
            hanging_chars: Some(100),
            ..Indent::default()
        };
        merge_indent_override(
            &mut indent,
            &Indent {
                first_line_chars: Some(0),
                hanging: Some(18.0),
                ..Indent::default()
            },
        );
        assert_eq!(indent.left_chars, Some(100));
        assert_eq!(indent.hanging_chars, None);
        assert_eq!(indent.first_line_chars, Some(0));
        assert_eq!(indent.hanging, Some(18.0));
        merge_indent_override(
            &mut indent,
            &Indent {
                hanging_chars: Some(80),
                ..Indent::default()
            },
        );
        assert_eq!(indent.first_line_chars, None);
        assert_eq!(indent.hanging_chars, Some(80));
        assert_eq!(indent.hanging, Some(18.0));
    }

    #[test]
    fn parses_logical_indents_from_paragraph_styles() {
        let xml = r#"
<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
  <w:style w:type="paragraph" w:styleId="logicalIndent">
    <w:pPr><w:ind w:start="720" w:end="360" w:startChars="200" w:endChars="100"/></w:pPr>
  </w:style>
</w:styles>
"#;
        let part = StylesPart::from_xml(xml).expect("parse styles");
        let indent = part
            .get_style("logicalIndent")
            .and_then(|style| style.paragraph_properties.as_ref())
            .and_then(|props| props.indent.as_ref())
            .expect("logical indent");

        assert_eq!(indent.physical_left(false), Some(36.0));
        assert_eq!(indent.physical_right(false), Some(18.0));
        assert_eq!(indent.physical_left(true), Some(18.0));
        assert_eq!(indent.physical_right(true), Some(36.0));
        assert_eq!(indent.physical_left_chars(false), Some(200));
        assert_eq!(indent.physical_right_chars(true), Some(200));
    }

    #[test]
    fn parses_doc_default_paragraph_on_off_properties() {
        // Word for Mac 16.114 leaves a single line of a paragraph at a page
        // top when `w:pPrDefault` turns widow control off, so these defaults
        // must reach the cascade like any style's.
        let xml = r#"
<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
  <w:docDefaults>
    <w:pPrDefault>
      <w:pPr>
        <w:widowControl w:val="0"/>
        <w:keepNext/>
        <w:keepLines/>
        <w:pageBreakBefore w:val="0"/>
        <w:snapToGrid w:val="0"/>
        <w:suppressAutoHyphens/>
        <w:suppressLineNumbers/>
        <w:contextualSpacing/>
      </w:pPr>
    </w:pPrDefault>
  </w:docDefaults>
</w:styles>
"#;
        let part = StylesPart::from_xml(xml).expect("parse styles");
        let defaults = part
            .doc_default_paragraph_properties()
            .expect("pPrDefault parsed");
        assert_eq!(defaults.widow_control, Some(false));
        assert_eq!(defaults.keep_next, Some(true));
        assert_eq!(defaults.keep_lines, Some(true));
        assert_eq!(defaults.page_break_before, Some(false));
        assert_eq!(defaults.snap_to_grid, Some(false));
        assert_eq!(defaults.suppress_auto_hyphens, Some(true));
        assert_eq!(defaults.suppress_line_numbers, Some(true));
        assert_eq!(defaults.contextual_spacing, Some(true));
    }

    #[test]
    fn parses_doc_default_paragraph_properties() {
        // `w:docDefaults/w:pPrDefault/w:pPr` carries the document-wide
        // paragraph defaults (common in Google Docs / LibreOffice exports).
        let xml = r#"
<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
  <w:docDefaults>
    <w:rPrDefault><w:rPr><w:sz w:val="21"/></w:rPr></w:rPrDefault>
    <w:pPrDefault>
      <w:pPr>
        <w:autoSpaceDE w:val="0"/>
        <w:autoSpaceDN w:val="0"/>
        <w:ind w:left="420" w:firstLineChars="100"/>
        <w:spacing w:after="160"/>
        <w:jc w:val="both"/>
      </w:pPr>
    </w:pPrDefault>
  </w:docDefaults>
  <w:style w:type="paragraph" w:styleId="plain">
    <w:pPr><w:jc w:val="center"/></w:pPr>
  </w:style>
</w:styles>
"#;
        let part = StylesPart::from_xml(xml).expect("parse styles");
        let defaults = part
            .doc_default_paragraph_properties()
            .expect("pPrDefault parsed");
        let indent = defaults.indent.as_ref().expect("default indent");
        assert_eq!(indent.left, Some(21.0));
        assert_eq!(indent.first_line_chars, Some(100));
        let spacing = defaults.spacing.as_ref().expect("default spacing");
        assert_eq!(spacing.after, Some(8.0), "160 twips = 8pt");
        assert_eq!(defaults.alignment.as_deref(), Some("both"));
        let east_asian = defaults
            .east_asian_settings
            .as_ref()
            .expect("default autospacing");
        assert_eq!(east_asian.auto_space_de, Some(false));
        assert_eq!(east_asian.auto_space_dn, Some(false));
        assert!(!east_asian.use_east_asian_layout);

        // The defaults must not leak into named styles (and vice versa).
        let style = part
            .get_style("plain")
            .and_then(|style| style.paragraph_properties.as_ref())
            .expect("style props");
        assert_eq!(style.alignment.as_deref(), Some("center"));
        assert!(style.indent.is_none());
        assert!(style.east_asian_settings.is_none());
        assert!(part
            .doc_default_run_properties()
            .and_then(|props| props.font_size)
            .is_some());
    }

    #[test]
    fn parses_paragraph_style_auto_space_flags() {
        let xml = r#"
<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
  <w:style w:type="paragraph" w:styleId="jpStyle">
    <w:pPr>
      <w:autoSpaceDE w:val="0"/>
      <w:autoSpaceDN/>
    </w:pPr>
  </w:style>
</w:styles>
"#;

        let part = StylesPart::from_xml(xml).expect("parse styles");
        let style = part.get_style("jpStyle").expect("style");
        let settings = style
            .paragraph_properties
            .as_ref()
            .and_then(|props| props.east_asian_settings.as_ref())
            .expect("east asian settings");
        assert_eq!(settings.auto_space_de, Some(false));
        assert_eq!(settings.auto_space_dn, Some(true));
    }

    #[test]
    fn parses_paragraph_style_line_break_typography_flags() {
        let xml = r#"
<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
  <w:style w:type="paragraph" w:styleId="jpStyle">
    <w:pPr>
      <w:kinsoku w:val="0"/>
      <w:wordWrap w:val="0"/>
      <w:overflowPunct/>
      <w:topLinePunct w:val="1"/>
    </w:pPr>
  </w:style>
</w:styles>
"#;

        let part = StylesPart::from_xml(xml).expect("parse styles");
        let style = part.get_style("jpStyle").expect("style");
        let settings = style
            .paragraph_properties
            .as_ref()
            .and_then(|props| props.east_asian_settings.as_ref())
            .expect("east asian settings");
        assert_eq!(settings.kinsoku, Some(false));
        assert_eq!(settings.word_wrap, Some(false));
        assert_eq!(settings.overflow_punctuation, Some(true));
        assert_eq!(settings.top_line_punctuation, Some(true));
    }

    #[test]
    fn windows_default_paragraph_borders_keep_nil_and_do_not_leak_into_styles() {
        let styles = StylesPart::from_xml(
            r#"<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
            <w:docDefaults><w:pPrDefault><w:pPr><w:pBdr>
              <w:top w:val="single" w:sz="8"/><w:right w:val="nil"/>
            </w:pBdr></w:pPr></w:pPrDefault></w:docDefaults>
            <w:style w:type="paragraph" w:styleId="WithLeft"><w:pPr>
              <w:pBdr><w:left w:val="double"/></w:pBdr>
            </w:pPr></w:style></w:styles>"#,
        )
        .unwrap();
        let borders = styles
            .doc_default_paragraph_properties()
            .unwrap()
            .borders
            .as_ref()
            .unwrap();
        assert_eq!(borders.top.as_ref().unwrap().size_eighths, Some(8));
        assert_eq!(borders.right.as_ref().unwrap().val.as_deref(), Some("nil"));
        assert!(borders.left.is_none());
        let own = styles
            .get_style("WithLeft")
            .unwrap()
            .paragraph_properties
            .as_ref()
            .unwrap()
            .borders
            .as_ref()
            .unwrap();
        assert_eq!(own.left.as_ref().unwrap().val.as_deref(), Some("double"));
        assert!(own.right.is_none());
    }

    #[test]
    fn default_paragraph_borders_that_are_all_off_count_as_none() {
        let styles = StylesPart::from_xml(
            r#"<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
            <w:docDefaults><w:pPrDefault><w:pPr><w:pBdr>
              <w:top w:val="nil"/><w:left w:val="none"/><w:bar w:val="nil"/>
            </w:pBdr></w:pPr></w:pPrDefault></w:docDefaults>
            <w:style w:type="paragraph" w:styleId="Off"><w:pPr>
              <w:pBdr><w:top w:val="nil"/></w:pBdr>
            </w:pPr></w:style></w:styles>"#,
        )
        .unwrap();
        let defaults = styles.doc_default_paragraph_properties().unwrap();
        assert!(defaults.borders.is_none());
        // A style's edge still hides the one it is based on.
        let own = styles.get_style("Off").unwrap();
        let own = own.paragraph_properties.as_ref().unwrap();
        assert!(own.borders.as_ref().unwrap().top.is_some());
    }

    #[test]
    fn parses_paragraph_style_shading_and_borders() {
        // A style can carry paragraph shading (`w:shd`) and borders (`w:pBdr`),
        // mirroring direct `w:pPr` formatting. ECMA-376 §17.3.5 / §17.3.1.24.
        let xml = r#"
<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
  <w:style w:type="paragraph" w:styleId="boxed">
    <w:pPr>
      <w:shd w:val="clear" w:color="auto" w:fill="FFFF00"/>
      <w:pBdr>
        <w:top w:val="single" w:sz="8" w:space="4" w:color="FF0000"/>
        <w:bottom w:val="dashed" w:sz="12" w:color="auto"/>
      </w:pBdr>
    </w:pPr>
  </w:style>
</w:styles>
"#;

        let part = StylesPart::from_xml(xml).expect("parse styles");
        let props = part
            .get_style("boxed")
            .and_then(|style| style.paragraph_properties.as_ref())
            .expect("paragraph properties");

        let shading = props.shading.as_ref().expect("shading");
        assert_eq!(shading.fill.as_deref(), Some("#FFFF00"));

        let borders = props.borders.as_ref().expect("borders");
        let top = borders.top.as_ref().expect("top edge");
        assert_eq!(top.val.as_deref(), Some("single"));
        assert_eq!(top.size_eighths, Some(8));
        assert_eq!(top.space, Some(4));
        assert_eq!(top.color.as_deref(), Some("#FF0000"));
        let bottom = borders.bottom.as_ref().expect("bottom edge");
        assert_eq!(bottom.val.as_deref(), Some("dashed"));
        // `w:color="auto"` normalizes to None.
        assert_eq!(bottom.color, None);
        // Unspecified edges stay absent.
        assert!(borders.left.is_none());
    }

    #[test]
    fn resolves_style_frame_properties_but_not_drop_caps() {
        let xml = r#"
<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
  <w:style w:type="paragraph" w:styleId="framed">
    <w:pPr><w:framePr w:w="2000" w:wrap="around" w:hAnchor="page" w:x="500"/></w:pPr>
  </w:style>
  <w:style w:type="paragraph" w:styleId="derived"><w:basedOn w:val="framed"/></w:style>
  <w:style w:type="paragraph" w:styleId="cap">
    <w:pPr><w:framePr w:dropCap="drop" w:lines="3"/></w:pPr>
  </w:style>
</w:styles>
"#;
        let part = StylesPart::from_xml(xml).expect("parse styles");
        let frame = part
            .resolve_paragraph_properties("derived")
            .and_then(|props| props.frame)
            .expect("inherited frame");
        assert_eq!(frame.width_twips, Some(2000));
        assert_eq!(frame.x_twips, Some(500));
        assert!(part
            .resolve_paragraph_properties("cap")
            .is_none_or(|props| props.frame.is_none()));
    }

    #[test]
    fn adjust_right_indent_document_defaults_preserve_false_and_style_override() {
        let part = StylesPart::from_xml(r#"<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
            <w:docDefaults><w:pPrDefault><w:pPr><w:adjustRightInd w:val="off"/></w:pPr></w:pPrDefault></w:docDefaults>
            <w:style w:type="paragraph" w:styleId="on"><w:pPr><w:adjustRightInd/></w:pPr></w:style>
        </w:styles>"#).unwrap();
        let mut effective = part.doc_default_paragraph_properties().unwrap().clone();
        assert_eq!(effective.adjust_right_indent, Some(false));
        merge_paragraph_properties_override(&mut effective, &ParagraphProperties::default());
        assert_eq!(effective.adjust_right_indent, Some(false));
        merge_paragraph_properties_override(
            &mut effective,
            &part.resolve_paragraph_properties("on").unwrap(),
        );
        assert_eq!(effective.adjust_right_indent, Some(true));
    }

    #[test]
    fn adjust_right_indent_inherits_and_direct_false_overrides_style_true() {
        let part = StylesPart::from_xml(r#"<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
            <w:style w:type="paragraph" w:styleId="base"><w:pPr><w:adjustRightInd/></w:pPr></w:style>
            <w:style w:type="paragraph" w:styleId="child"><w:basedOn w:val="base"/></w:style>
            <w:style w:type="paragraph" w:styleId="off"><w:basedOn w:val="child"/><w:pPr><w:adjustRightInd w:val="0"/></w:pPr></w:style>
        </w:styles>"#).unwrap();
        let mut child = part.resolve_paragraph_properties("child").unwrap();
        assert_eq!(
            serde_json::to_value(&child).unwrap()["adjust_right_indent"],
            true
        );
        let off = part.resolve_paragraph_properties("off").unwrap();
        assert_eq!(
            serde_json::to_value(&off).unwrap()["adjust_right_indent"],
            false
        );
        merge_paragraph_properties_override(&mut child, &off);
        assert_eq!(
            serde_json::to_value(&child).unwrap()["adjust_right_indent"],
            false
        );
    }

    #[test]
    fn resolves_paragraph_shading_and_borders_across_based_on_chain() {
        // The base style defines shading; the derived style defines borders.
        // Resolution following `basedOn` must surface both.
        let xml = r#"
<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
  <w:style w:type="paragraph" w:styleId="base">
    <w:pPr>
      <w:shd w:val="clear" w:color="auto" w:fill="00FF00"/>
    </w:pPr>
  </w:style>
  <w:style w:type="paragraph" w:styleId="derived">
    <w:basedOn w:val="base"/>
    <w:pPr>
      <w:pBdr>
        <w:top w:val="single" w:sz="4" w:color="000000"/>
      </w:pBdr>
    </w:pPr>
  </w:style>
</w:styles>
"#;

        let part = StylesPart::from_xml(xml).expect("parse styles");
        let resolved = part
            .resolve_paragraph_properties("derived")
            .expect("resolved props");
        assert_eq!(
            resolved.shading.as_ref().and_then(|s| s.fill.as_deref()),
            Some("#00FF00")
        );
        assert!(resolved
            .borders
            .as_ref()
            .and_then(|b| b.top.as_ref())
            .is_some());
    }

    #[test]
    fn ruby_guide_character_styles_keep_chain_toggles_and_direct_overrides() {
        use crate::document::{RubyAnnotation, RubyGuideRun};
        let styles = StylesPart::from_xml(r#"<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
            <w:docDefaults><w:rPrDefault><w:rPr><w:sz w:val="30"/></w:rPr></w:rPrDefault></w:docDefaults>
            <w:style w:type="character" w:styleId="Parent"><w:rPr><w:b/><w:i/><w:color w:val="FF0000"/><w:sz w:val="16"/></w:rPr></w:style>
            <w:style w:type="character" w:styleId="Child"><w:basedOn w:val="Parent"/><w:rPr><w:b/></w:rPr></w:style>
            </w:styles>"#).unwrap();
        let direct = RunProperties {
            ruby: Some(Box::new(RubyAnnotation {
                text: "ABCD".into(),
                size_pt: Some(5.0),
                guide_runs: [Some("Child"), Some("Parent"), None, Some("Missing")]
                    .into_iter()
                    .enumerate()
                    .map(|(i, style)| RubyGuideRun {
                        text: "A".into(),
                        properties: Some(Box::new(RunProperties {
                            style: style.map(Into::into),
                            italic: (i == 1).then_some(false),
                            color: (i == 1).then(|| "#0000FF".into()),
                            font_size: (i == 1).then_some(4.0),
                            ..Default::default()
                        })),
                    })
                    .collect(),
                ..Default::default()
            })),
            ..Default::default()
        };
        let original = direct.clone();
        let resolved = styles
            .resolve_effective_run_properties(None, Some(&direct))
            .unwrap();
        let guide = &resolved.ruby.as_ref().unwrap().guide_runs;
        let first = guide[0].properties.as_deref().unwrap();
        assert_eq!(
            (
                first.bold,
                first.italic,
                first.font_size,
                first.color.as_deref()
            ),
            (Some(true), Some(true), Some(8.0), Some("#FF0000"))
        );
        assert_eq!(first.style.as_deref(), Some("Child"));
        let second = guide[1].properties.as_deref().unwrap();
        assert_eq!(
            (
                second.bold,
                second.italic,
                second.font_size,
                second.color.as_deref()
            ),
            (Some(true), Some(false), Some(4.0), Some("#0000FF"))
        );
        for run in &guide[2..] {
            assert!(run.properties.as_ref().unwrap().font_size.is_none());
        }
        assert_eq!(resolved.ruby.as_ref().unwrap().size_pt, Some(5.0));
        assert_eq!(
            direct, original,
            "authored guide properties remain editable"
        );
        assert_eq!(
            styles.resolve_effective_run_properties(None, Some(&resolved)),
            Some(resolved)
        );
    }

    #[test]
    fn east_asian_layout_inherits_through_styles_and_direct_overrides() {
        let xml = r#"<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
          <w:docDefaults><w:rPrDefault><w:rPr><w:eastAsianLayout w:id="-1" w:combine="1" w:combineBrackets="round"/></w:rPr></w:rPrDefault></w:docDefaults>
          <w:style w:type="paragraph" w:styleId="base"><w:rPr><w:eastAsianLayout w:id="2" w:vert="true"></w:eastAsianLayout></w:rPr></w:style>
          <w:style w:type="paragraph" w:styleId="child"><w:basedOn w:val="base"/></w:style>
          <w:style w:type="character" w:styleId="combined"><w:rPr><w:eastAsianLayout w:id="3" w:combine="on" w:combineBrackets="square"/></w:rPr></w:style>
          <w:style w:type="character" w:styleId="off"><w:basedOn w:val="combined"/><w:rPr><w:eastAsianLayout w:combine="0" w:vert="off"/></w:rPr></w:style>
        </w:styles>"#;
        let part = StylesPart::from_xml(xml).unwrap();
        let defaults = part.resolve_effective_run_properties(None, None).unwrap();
        let layout = defaults.east_asian_layout.unwrap();
        assert!(layout.combine);
        assert_eq!(layout.id, Some(-1));
        assert_eq!(layout.combine_brackets.as_deref(), Some("round"));
        let paragraph = part
            .resolve_effective_run_properties(Some("child"), None)
            .unwrap();
        let layout = paragraph.east_asian_layout.unwrap();
        assert_eq!(layout.id, Some(2));
        assert!(layout.vert);
        assert!(!layout.combine);
        assert_eq!(layout.combine_brackets, None);
        for (style, enabled) in [("combined", true), ("off", false)] {
            let mut direct = RunProperties {
                style: Some(style.into()),
                ..Default::default()
            };
            let effective = part
                .resolve_effective_run_properties(Some("child"), Some(&direct))
                .unwrap();
            let layout = effective.east_asian_layout.unwrap();
            assert_eq!(layout.combine, enabled);
            assert!(!layout.vert);
            direct.east_asian_layout = Some(Box::new(crate::document::EastAsianLayout::default()));
            let effective = part
                .resolve_effective_run_properties(Some("child"), Some(&direct))
                .unwrap();
            assert_eq!(effective.east_asian_layout, direct.east_asian_layout);
        }
    }
    #[test]
    fn fit_text_preserves_signed_group_ids_in_defaults_and_styles() {
        let xml = r#"<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
          <w:docDefaults><w:rPrDefault><w:rPr><w:fitText w:id="-1" w:val="840"/></w:rPr></w:rPrDefault></w:docDefaults>
          <w:style w:type="character" w:styleId="fitted"><w:rPr><w:fitText w:id="-931340544" w:val="840"></w:fitText></w:rPr></w:style>
        </w:styles>"#;
        let part = StylesPart::from_xml(xml).unwrap();
        assert_eq!(
            part.doc_default_run_properties()
                .unwrap()
                .fit_text
                .as_ref()
                .unwrap()
                .id
                .map(i64::from),
            Some(-1)
        );
        assert_eq!(
            part.character_styles
                .get("fitted")
                .unwrap()
                .run_properties
                .as_ref()
                .unwrap()
                .fit_text
                .as_ref()
                .unwrap()
                .id
                .map(i64::from),
            Some(-931340544)
        );
    }

    #[test]
    fn parses_run_kerning_and_text_scale_in_styles() {
        let xml = r#"
<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
  <w:docDefaults>
    <w:rPrDefault>
      <w:rPr>
        <w:kern w:val="24"/>
        <w:w w:val="105"/>
        <w:fitText w:id="10" w:val="480"/>
        <w:lang w:val="en-US" w:eastAsia="ja-JP"/>
      </w:rPr>
    </w:rPrDefault>
  </w:docDefaults>
  <w:style w:type="paragraph" w:styleId="jpStyle">
    <w:rPr>
      <w:kern w:val="28"/>
      <w:w w:val="110"/>
      <w:fitText w:id="20" w:val="720"/>
      <w:lang w:val="en-GB" w:eastAsia="zh-TW"/>
    </w:rPr>
  </w:style>
</w:styles>
"#;

        let part = StylesPart::from_xml(xml).expect("parse styles");
        let defaults = part.doc_default_run_properties().expect("doc defaults");
        assert_eq!(defaults.kerning, Some(12.0));
        assert_eq!(defaults.text_scale, Some(105.0));
        assert_eq!(defaults.language.as_deref(), Some("en-US"));
        assert_eq!(defaults.east_asia_language.as_deref(), Some("ja-JP"));
        assert_eq!(
            defaults
                .fit_text
                .as_ref()
                .map(|fit_text| (fit_text.id, fit_text.val)),
            Some((Some(10), 480))
        );

        let style = part.get_style("jpStyle").expect("style");
        let run_props = style.run_properties.as_ref().expect("run props");
        assert_eq!(run_props.kerning, Some(14.0));
        assert_eq!(run_props.text_scale, Some(110.0));
        assert_eq!(run_props.language.as_deref(), Some("en-GB"));
        assert_eq!(run_props.east_asia_language.as_deref(), Some("zh-TW"));
        assert_eq!(
            run_props
                .fit_text
                .as_ref()
                .map(|fit_text| (fit_text.id, fit_text.val)),
            Some((Some(20), 720))
        );
    }

    #[test]
    fn underline_without_val_does_not_override_style_hierarchy() {
        let xml = r#"
<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
  <w:docDefaults>
    <w:rPrDefault><w:rPr><w:u w:val="none"/></w:rPr></w:rPrDefault>
  </w:docDefaults>
  <w:style w:type="paragraph" w:default="1" w:styleId="Normal">
    <w:rPr><w:u w:color="000000"/></w:rPr>
  </w:style>
  <w:style w:type="character" w:styleId="Hyperlink">
    <w:rPr><w:u w:val="single" w:color="0000FF"/></w:rPr>
  </w:style>
</w:styles>
"#;

        let part = StylesPart::from_xml(xml).expect("parse styles");
        let normal = part
            .resolve_effective_run_properties(Some("Normal"), None)
            .expect("resolve normal style");
        let hyperlink_hint = RunProperties {
            style: Some(Rc::from("Hyperlink")),
            ..Default::default()
        };
        let hyperlink = part
            .resolve_effective_run_properties(Some("Normal"), Some(&hyperlink_hint))
            .expect("resolve hyperlink style");

        assert_eq!(normal.underline, Some(false));
        assert_eq!(hyperlink.underline, Some(true));
    }

    #[test]
    fn shading_theme_colors_cascade_and_direct_rgb_replaces_reference() {
        let mut theme = crate::theme::ThemePart::default();
        theme.colors.insert("accent1".into(), "#4472C4".into());
        let _scope = crate::theme::ThemeColorScope::enter(Some(&theme));
        let part = StylesPart::from_xml(r#"<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
          <w:docDefaults><w:rPrDefault><w:rPr><w:shd w:val="solid" w:themeColor="accent1" w:themeShade="BF"/></w:rPr></w:rPrDefault></w:docDefaults>
          <w:style w:type="paragraph" w:styleId="Base"><w:pPr><w:shd w:val="clear" w:themeFill="accent1" w:themeFillShade="BF"/></w:pPr></w:style>
          <w:style w:type="paragraph" w:styleId="Child"><w:basedOn w:val="Base"/></w:style>
        </w:styles>"#).unwrap();
        let paragraph = part.resolve_paragraph_properties("Child").unwrap();
        let shading = paragraph.shading.unwrap();
        assert_eq!(shading.fill.as_deref(), Some("#2F5496"));
        assert_eq!(shading.theme_fill.unwrap().name.as_ref(), "accent1");
        let inherited = part
            .resolve_effective_run_properties(Some("Child"), None)
            .unwrap();
        assert_eq!(
            inherited.shading.as_ref().unwrap().color.as_deref(),
            Some("#2F5496")
        );
        let direct = RunProperties {
            shading: Some(crate::document::Shading {
                fill: Some("#ABCDEF".into()),
                ..Default::default()
            }),
            ..Default::default()
        };
        let effective = part
            .resolve_effective_run_properties(Some("Child"), Some(&direct))
            .unwrap();
        assert_eq!(effective.shading.unwrap(), direct.shading.unwrap());
    }

    #[test]
    fn underline_theme_color_cascades_and_plain_color_clears_reference() {
        let mut theme = crate::theme::ThemePart::default();
        theme.colors.insert("accent1".into(), "#4472C4".into());
        let _scope = crate::theme::ThemeColorScope::enter(Some(&theme));
        let part = StylesPart::from_xml(r#"<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
          <w:docDefaults><w:rPrDefault><w:rPr><w:u w:val="wave" w:themeColor="accent1" w:themeShade="BF"/></w:rPr></w:rPrDefault></w:docDefaults>
          <w:style w:type="paragraph" w:styleId="Value"><w:rPr><w:u w:val="double"/></w:rPr></w:style>
          <w:style w:type="character" w:styleId="Tint"><w:rPr><w:u w:themeColor="accent1" w:themeTint="00" w:themeShade="00"></w:u></w:rPr></w:style>
        </w:styles>"#).unwrap();
        let effective = part
            .resolve_effective_run_properties(Some("Value"), None)
            .unwrap();
        assert_eq!(effective.underline_kind.as_deref(), Some("double"));
        assert_eq!(effective.underline_color.as_deref(), Some("#2F5496"));
        assert_eq!(
            effective
                .underline_theme_color
                .as_ref()
                .unwrap()
                .shade
                .as_deref(),
            Some("BF")
        );
        let direct = RunProperties {
            style: Some("Tint".into()),
            ..Default::default()
        };
        let effective = part
            .resolve_effective_run_properties(Some("Value"), Some(&direct))
            .unwrap();
        assert_eq!(effective.underline_kind.as_deref(), Some("double"));
        assert_eq!(effective.underline_color.as_deref(), Some("#FFFFFF"));
        for color in ["FF0000", "auto"] {
            let direct = RunProperties {
                underline_color: Some(color.into()),
                ..direct.clone()
            };
            let effective = part
                .resolve_effective_run_properties(Some("Value"), Some(&direct))
                .unwrap();
            assert_eq!(effective.underline_color.as_deref(), Some(color));
            assert!(effective.underline_theme_color.is_none());
        }
    }

    #[test]
    fn underline_style_attributes_inherit_independently() {
        let xml = r#"<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
          <w:docDefaults><w:rPrDefault><w:rPr><w:u w:val="wave" w:color="00B050"/></w:rPr></w:rPrDefault></w:docDefaults>
          <w:style w:type="paragraph" w:styleId="Value"><w:rPr><w:u w:val="double"/></w:rPr></w:style>
          <w:style w:type="paragraph" w:styleId="Color"><w:basedOn w:val="Value"/><w:rPr><w:u w:color="FF0000"/></w:rPr></w:style>
          <w:style w:type="character" w:styleId="Auto"><w:rPr><w:u w:color="auto"></w:u></w:rPr></w:style>
        </w:styles>"#;
        let part = StylesPart::from_xml(xml).unwrap();
        for (style, color) in [("Value", "00B050"), ("Color", "FF0000")] {
            let effective = part
                .resolve_effective_run_properties(Some(style), None)
                .unwrap();
            assert_eq!(effective.underline, Some(true));
            assert_eq!(effective.underline_kind.as_deref(), Some("double"));
            assert_eq!(effective.underline_color.as_deref(), Some(color));
        }
        let direct = RunProperties {
            style: Some(Rc::from("Auto")),
            ..Default::default()
        };
        let effective = part
            .resolve_effective_run_properties(Some("Color"), Some(&direct))
            .unwrap();
        assert_eq!(effective.underline, Some(true));
        assert_eq!(effective.underline_kind.as_deref(), Some("double"));
        assert_eq!(effective.underline_color.as_deref(), Some("auto"));
    }

    /// A style-declared `w:u` carries its kind and color through effective
    /// resolution (§17.3.2.40) — a wave-underlined character style must not
    /// flatten to a plain single rule.
    #[test]
    fn style_underline_kind_and_color_survive_effective_resolution() {
        let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
  <w:style w:type="paragraph" w:default="1" w:styleId="Normal">
    <w:rPr/>
  </w:style>
  <w:style w:type="character" w:styleId="Wavy">
    <w:rPr><w:u w:val="wave" w:color="00B050"/></w:rPr>
  </w:style>
</w:styles>
"#;
        let part = StylesPart::from_xml(xml).expect("parse styles");
        let hint = RunProperties {
            style: Some(Rc::from("Wavy")),
            ..Default::default()
        };
        let resolved = part
            .resolve_effective_run_properties(Some("Normal"), Some(&hint))
            .expect("resolve wavy style");
        assert_eq!(resolved.underline, Some(true));
        assert_eq!(resolved.underline_kind.as_deref(), Some("wave"));
        assert_eq!(resolved.underline_color.as_deref(), Some("00B050"));
    }

    #[test]
    fn resolves_character_style_run_properties_across_based_on_chain() {
        let xml = r#"
<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
  <w:style w:type="character" w:styleId="BaseChar">
    <w:rPr>
      <w:rFonts w:ascii="ＭＳ 明朝" w:hAnsi="ＭＳ 明朝" w:eastAsia="ＭＳ 明朝"/>
      <w:sz w:val="21"/>
    </w:rPr>
  </w:style>
  <w:style w:type="character" w:styleId="Hyperlink.0">
    <w:basedOn w:val="BaseChar"/>
    <w:rPr>
      <w:color w:val="0000FF"/>
    </w:rPr>
  </w:style>
</w:styles>
"#;

        let part = StylesPart::from_xml(xml).expect("parse styles");
        let run_props = part
            .resolve_character_run_properties("Hyperlink.0")
            .expect("resolve character style");
        let fonts = run_props.fonts.as_ref().expect("character style fonts");
        assert_eq!(fonts.ascii.as_deref(), Some("ＭＳ 明朝"));
        assert_eq!(fonts.east_asia.as_deref(), Some("ＭＳ 明朝"));
        assert_eq!(run_props.font_size, Some(10.5));
        assert_eq!(run_props.color.as_deref(), Some("#0000FF"));
    }

    #[test]
    fn normalizes_inherited_style_colors_for_canvas_rendering() {
        let xml = r#"
<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
  <w:docDefaults><w:rPrDefault><w:rPr><w:color w:val="a1b2c3"/></w:rPr></w:rPrDefault></w:docDefaults>
  <w:style w:type="paragraph" w:styleId="Title">
    <w:rPr><w:color w:val="000000"/></w:rPr>
  </w:style>
  <w:style w:type="paragraph" w:styleId="DerivedTitle"><w:basedOn w:val="Title"/></w:style>
  <w:style w:type="character" w:styleId="Automatic"><w:rPr><w:color w:val="auto"/></w:rPr></w:style>
</w:styles>
"#;
        let part = StylesPart::from_xml(xml).expect("parse styles");
        let defaults = part
            .resolve_effective_run_properties(None, None)
            .expect("default run properties");
        assert_eq!(defaults.color.as_deref(), Some("#A1B2C3"));
        let inherited = part
            .resolve_effective_run_properties(Some("DerivedTitle"), None)
            .expect("inherited title properties");
        assert_eq!(inherited.color.as_deref(), Some("#000000"));
        let automatic = part
            .resolve_character_run_properties("Automatic")
            .expect("automatic character properties");
        assert_eq!(automatic.color.as_deref(), Some("#auto"));
        let direct = RunProperties {
            style: Some("Automatic".into()),
            ..Default::default()
        };
        let effective = part
            .resolve_effective_run_properties(None, Some(&direct))
            .unwrap();
        assert_eq!(effective.color.as_deref(), Some("#auto"));
        let direct_rgb = RunProperties {
            color: Some("#112233".into()),
            ..direct
        };
        let effective = part
            .resolve_effective_run_properties(None, Some(&direct_rgb))
            .unwrap();
        assert_eq!(effective.color.as_deref(), Some("#112233"));
    }

    #[test]
    fn color_overrides_replace_theme_metadata_through_the_style_cascade() {
        let xml = r#"<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
          <w:docDefaults><w:rPrDefault><w:rPr><w:color w:val="112233" w:themeColor="accent1" w:themeTint="80"/></w:rPr></w:rPrDefault></w:docDefaults>
          <w:style w:type="paragraph" w:styleId="Inherited"/>
          <w:style w:type="paragraph" w:styleId="Automatic"><w:basedOn w:val="Inherited"/><w:rPr><w:color w:val="AUTO"/></w:rPr></w:style>
          <w:style w:type="character" w:styleId="Fixed"><w:rPr><w:color w:val="445566"/></w:rPr></w:style>
        </w:styles>"#;
        let styles = StylesPart::from_xml(xml).unwrap();
        let inherited = styles
            .resolve_effective_run_properties(Some("Inherited"), None)
            .unwrap();
        let theme = inherited.theme_color.as_ref().unwrap();
        assert_eq!(theme.name.as_ref(), "accent1");
        assert_eq!(theme.tint.as_deref(), Some("80"));
        let automatic = styles
            .resolve_effective_run_properties(Some("Automatic"), None)
            .unwrap();
        assert_eq!(automatic.color.as_deref(), Some("#auto"));
        assert!(automatic.theme_color.is_none());
        let direct = RunProperties {
            style: Some("Fixed".into()),
            ..Default::default()
        };
        let fixed = styles
            .resolve_effective_run_properties(Some("Inherited"), Some(&direct))
            .unwrap();
        assert_eq!(fixed.color.as_deref(), Some("#445566"));
        assert!(fixed.theme_color.is_none());
        let themed_direct = RunProperties {
            color: Some("#778899".into()),
            theme_color: inherited.theme_color.clone(),
            ..direct
        };
        let themed = styles
            .resolve_effective_run_properties(Some("Automatic"), Some(&themed_direct))
            .unwrap();
        assert_eq!(themed.color.as_deref(), Some("#778899"));
        assert_eq!(themed.theme_color, inherited.theme_color);
    }

    #[test]
    fn resolves_character_style_run_properties_until_based_on_cycle() {
        let xml = r#"
<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
  <w:style w:type="character" w:styleId="CycleA">
    <w:basedOn w:val="CycleB"/>
    <w:rPr><w:b/></w:rPr>
  </w:style>
  <w:style w:type="character" w:styleId="CycleB">
    <w:basedOn w:val="CycleA"/>
    <w:rPr><w:i/></w:rPr>
  </w:style>
</w:styles>
"#;

        let part = StylesPart::from_xml(xml).expect("parse styles");
        let run_props = part
            .resolve_character_run_properties("CycleA")
            .expect("resolve character style");
        assert_eq!(run_props.bold, Some(true));
        assert_eq!(run_props.italic, Some(true));
    }

    #[test]
    fn resolves_character_style_run_properties_beyond_inline_chain_capacity() {
        let mut xml = String::from(
            r#"<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">"#,
        );
        for index in 0..10 {
            let based_on = if index < 9 {
                format!(r#"<w:basedOn w:val="Deep{}"/>"#, index + 1)
            } else {
                String::new()
            };
            let run_properties = match index {
                0 => "<w:rPr><w:b/></w:rPr>",
                9 => "<w:rPr><w:i/></w:rPr>",
                _ => "",
            };
            xml.push_str(&format!(
                r#"<w:style w:type="character" w:styleId="Deep{index}">{based_on}{run_properties}</w:style>"#,
            ));
        }
        xml.push_str("</w:styles>");

        let part = StylesPart::from_xml(&xml).expect("parse styles");
        let run_props = part
            .resolve_character_run_properties("Deep0")
            .expect("resolve deep character style");
        assert_eq!(run_props.bold, Some(true));
        assert_eq!(run_props.italic, Some(true));
    }

    #[test]
    fn resolves_effective_run_properties_in_word_cascade_order() {
        let xml = r#"
<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
  <w:docDefaults><w:rPrDefault><w:rPr><w:i/><w:color w:val="111111"/></w:rPr></w:rPrDefault></w:docDefaults>
  <w:style w:type="paragraph" w:default="1" w:styleId="Normal">
    <w:rPr><w:u w:val="single"/><w:color w:val="222222"/></w:rPr>
  </w:style>
  <w:style w:type="character" w:styleId="Strong">
    <w:rPr><w:b/><w:color w:val="333333"/></w:rPr>
  </w:style>
</w:styles>
"#;

        let part = StylesPart::from_xml(xml).expect("parse styles");
        let direct = RunProperties {
            style: Some(Rc::from("Strong")),
            italic: Some(false),
            color: Some(Rc::from("#444444")),
            ..Default::default()
        };
        let resolved = part
            .resolve_effective_run_properties(None, Some(&direct))
            .expect("resolved cascade");

        assert_eq!(resolved.underline, Some(true));
        assert_eq!(resolved.bold, Some(true));
        assert_eq!(resolved.italic, Some(false));
        assert_eq!(resolved.color.as_deref(), Some("#444444"));
        assert_eq!(resolved.style.as_deref(), Some("Strong"));
    }

    #[test]
    fn direct_run_fonts_without_hint_preserve_authored_provenance() {
        let xml = r#"
<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
  <w:docDefaults>
    <w:rPrDefault><w:rPr><w:rFonts w:ascii="Calibri" w:hint="eastAsia"/></w:rPr></w:rPrDefault>
  </w:docDefaults>
</w:styles>
"#;
        let part = StylesPart::from_xml(xml).expect("parse styles");
        let direct_without_hint = RunProperties {
            fonts: Some(RunFonts {
                ascii: Some(Rc::from("Arial")),
                ..RunFonts::default()
            }),
            authored_east_asia_font_hint: Some(false),
            authored_east_asia_font_name: Some(false),
            ..RunProperties::default()
        };
        let inherited = part
            .resolve_effective_run_properties(None, Some(&direct_without_hint))
            .expect("resolved inherited hint");

        assert_eq!(
            inherited
                .fonts
                .as_ref()
                .and_then(|fonts| fonts.hint.clone()),
            Some(FontHint::EastAsia)
        );
        assert_eq!(
            inherited
                .fonts
                .as_ref()
                .and_then(|fonts| fonts.ascii.as_deref()),
            Some("Arial")
        );
        assert_eq!(inherited.authored_east_asia_font_hint, Some(false));
        assert_eq!(inherited.authored_east_asia_font_name, Some(false));

        let explicit_default = RunProperties {
            fonts: Some(RunFonts {
                hint: Some(FontHint::Default),
                ..RunFonts::default()
            }),
            ..RunProperties::default()
        };
        let overridden = part
            .resolve_effective_run_properties(None, Some(&explicit_default))
            .expect("resolved explicit default hint");
        assert_eq!(
            overridden
                .fonts
                .as_ref()
                .and_then(|fonts| fonts.hint.clone()),
            Some(FontHint::Default)
        );

        let explicit_complex = RunProperties {
            fonts: Some(RunFonts {
                hint: Some(FontHint::Complex),
                ..RunFonts::default()
            }),
            authored_east_asia_font_hint: Some(false),
            authored_east_asia_font_name: Some(false),
            ..RunProperties::default()
        };
        let overridden = part
            .resolve_effective_run_properties(None, Some(&explicit_complex))
            .expect("resolved explicit complex hint");
        assert_eq!(
            overridden
                .fonts
                .as_ref()
                .and_then(|fonts| fonts.hint.clone()),
            Some(FontHint::Complex)
        );
    }

    #[test]
    fn last_default_paragraph_style_wins_in_document_order() {
        let style = |id: &str| {
            format!(
                r#"<w:style w:type="paragraph" w:default="1" w:styleId="{id}"><w:name w:val="{id}"/><w:pPr><w:numPr><w:numId w:val="{id}"/></w:numPr></w:pPr></w:style>"#
            )
        };
        // Reparse to expose the old HashMap iteration dependency reliably.
        for (first, last) in [("10", "20"), ("20", "10")] {
            let xml = format!(
                r#"<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">{}{}<w:style w:type="character" w:default="1" w:styleId="Character"/><w:style w:type="paragraph" w:default="0" w:styleId="NotDefault"/></w:styles>"#,
                style(first),
                style(last)
            );
            for _ in 0..32 {
                let part = StylesPart::from_xml(&xml).unwrap();
                assert_eq!(part.default_paragraph_style_id(), Some(last));
                assert_eq!(
                    part.resolve_numbering("Missing").unwrap().id.as_deref(),
                    Some(last)
                );
                // Persisted style metadata must retain the selection order too.
                let restored: StylesPart =
                    serde_json::from_str(&serde_json::to_string(&part).unwrap()).unwrap();
                assert_eq!(restored.default_paragraph_style_id(), Some(last));
            }
        }
    }

    #[test]
    fn reparsing_invalidates_cached_default_paragraph_style() {
        let mut part = StylesPart::from_xml(
            r#"<w:styles><w:style w:type="paragraph" w:default="1" w:styleId="First"/></w:styles>"#,
        )
        .unwrap();
        assert_eq!(part.default_paragraph_style_id(), Some("First"));
        part.parse(r#"<w:styles><w:style w:type="paragraph" w:default="1" w:styleId="Second"/></w:styles>"#).unwrap();
        assert_eq!(part.default_paragraph_style_id(), Some("Second"));
    }

    #[test]
    fn resolves_default_paragraph_style_id_from_flag() {
        let xml = r#"
<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
  <w:style w:type="paragraph" w:styleId="Custom">
    <w:name w:val="Custom"/>
  </w:style>
  <w:style w:type="paragraph" w:default="1" w:styleId="Normal.0">
    <w:name w:val="Normal"/>
  </w:style>
</w:styles>
"#;
        let part = StylesPart::from_xml(xml).expect("parse styles");
        assert_eq!(part.default_paragraph_style_id(), Some("Normal.0"));
        assert!(part
            .get_style("Normal.0")
            .is_some_and(|style| style.is_default));
    }

    #[test]
    fn the_last_style_named_normal_defines_every_normal_style() {
        // yokohama_table: Word for Mac draws an unstyled empty paragraph, and
        // one styled `Normal.0`, in the later Normal (Yu Mincho 10.5pt); with
        // the two definitions swapped, both draw in Times New Roman 12pt.
        let style = |id: &str, default: bool, size: u32| {
            format!(
                r#"<w:style w:type="paragraph"{} w:styleId="{id}"><w:name w:val="Normal"/><w:rPr><w:sz w:val="{size}"/></w:rPr></w:style>"#,
                if default { r#" w:default="1""# } else { "" }
            )
        };
        let styles = |first: String, second: String| {
            let xml = format!(
                r#"<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">{first}{second}</w:styles>"#
            );
            StylesPart::from_xml(&xml).expect("parse styles")
        };
        let size_of = |part: &StylesPart, id: &str| {
            part.get_style(id)
                .and_then(|style| style.run_properties.as_ref())
                .and_then(|props| props.font_size)
        };
        let part = styles(style("Normal", true, 24), style("Normal.0", false, 21));
        assert_eq!(part.default_paragraph_style_id(), Some("Normal"));
        assert_eq!(size_of(&part, "Normal"), Some(10.5));
        assert_eq!(size_of(&part, "Normal.0"), Some(10.5));
        let part = styles(style("Normal.0", false, 21), style("Normal", true, 24));
        assert_eq!(size_of(&part, "Normal"), Some(12.0));
        assert_eq!(size_of(&part, "Normal.0"), Some(12.0));
    }

    #[test]
    fn custom_normal_does_not_replace_builtin_normal_pagination() {
        let xml = r#"<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
          <w:style w:type="paragraph" w:default="1" w:styleId="a">
            <w:name w:val="Normal"/><w:pPr><w:widowControl w:val="0"/></w:pPr>
          </w:style>
          <w:style w:type="paragraph" w:customStyle="1" w:styleId="Normal">
            <w:name w:val="Normal"/><w:basedOn w:val="a"/>
            <w:pPr><w:widowControl/></w:pPr>
          </w:style>
        </w:styles>"#;
        let part = StylesPart::from_xml(xml).expect("parse styles");
        assert_eq!(part.default_paragraph_style_id(), Some("a"));
        assert_eq!(
            part.resolve_paragraph_properties("a")
                .unwrap()
                .widow_control,
            Some(false)
        );
        assert_eq!(
            part.resolve_paragraph_properties("Normal")
                .unwrap()
                .widow_control,
            Some(true)
        );
        // An explicitly false flag still permits the built-in duplicate rule.
        let builtin =
            StylesPart::from_xml(&xml.replace("w:customStyle=\"1\"", "w:customStyle=\"0\""))
                .unwrap();
        assert_eq!(
            builtin
                .resolve_paragraph_properties("a")
                .unwrap()
                .widow_control,
            Some(true)
        );
    }

    #[test]
    fn falls_back_to_named_normal_when_default_flag_missing() {
        let xml = r#"
<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
  <w:style w:type="paragraph" w:styleId="Normal">
    <w:name w:val="Normal"/>
  </w:style>
</w:styles>
"#;
        let part = StylesPart::from_xml(xml).expect("parse styles");
        assert_eq!(part.default_paragraph_style_id(), Some("Normal"));
    }

    #[test]
    fn conditional_table_paragraph_tabs_accumulate_and_stay_in_scope() {
        let xml = r#"<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
          <w:style w:type="table" w:styleId="Base"><w:tblStylePr w:type="firstRow"><w:pPr><w:tabs><w:tab w:val="left" w:pos="720"/></w:tabs></w:pPr></w:tblStylePr></w:style>
          <w:style w:type="table" w:styleId="Child"><w:basedOn w:val="Base"/><w:tblStylePr w:type="firstRow"><w:pPr><w:tabs><w:tab w:val="clear" w:pos="720"/><w:tab w:val="right" w:pos="1440" w:leader="dot"></w:tab></w:tabs><w:rPr><w:tabs><w:tab w:pos="9999"/></w:tabs></w:rPr></w:pPr><w:tcPr><w:tabs><w:tab w:pos="8888"/></w:tabs></w:tcPr></w:tblStylePr></w:style>
        </w:styles>"#;
        let styles = StylesPart::from_xml(xml).unwrap();
        let display = styles.resolve_table_style("Child").unwrap();
        let format = &display.conditional[&TableStyleCondition::FirstRow];
        assert!(!format.is_empty());
        assert_eq!(
            format
                .paragraph_tabs
                .iter()
                .map(|tab| (tab.kind.as_deref(), tab.position, tab.leader.as_deref()))
                .collect::<Vec<_>>(),
            vec![
                (Some("left"), Some(36.0), None),
                (Some("clear"), Some(36.0), None),
                (Some("right"), Some(72.0), Some("dot")),
            ]
        );
        assert!(styles
            .resolve_table_paragraph_properties("Child")
            .is_none_or(|props| props.tabs.is_empty()));
    }

    #[test]
    fn conditional_table_paragraph_decoration_inherits_each_edge_and_stays_in_scope() {
        let xml = r#"<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
          <w:style w:type="table" w:styleId="Base"><w:tblStylePr w:type="firstRow"><w:pPr>
            <w:shd w:fill="112233"/><w:pBdr><w:top w:val="double" w:color="123456"/>
              <w:bottom w:val="single"/><w:left w:val="dashed"/><w:right w:val="dotted"/>
              <w:between w:val="single"/><w:bar w:val="double"/></w:pBdr>
          </w:pPr></w:tblStylePr></w:style>
          <w:style w:type="table" w:styleId="Child"><w:basedOn w:val="Base"/>
            <w:tblStylePr w:type="firstRow"><w:pPr><w:shd w:val="nil"/><w:pBdr><w:top w:val="nil"/></w:pBdr>
              <w:rPr><w:shd w:fill="FFFFFF"/><w:pBdr><w:bottom w:val="nil"/></w:pBdr></w:rPr>
            </w:pPr><w:tcPr><w:shd w:fill="ABCDEF"/><w:tcBorders><w:top w:val="dotted"/></w:tcBorders></w:tcPr></w:tblStylePr>
          </w:style>
        </w:styles>"#;
        let styles = StylesPart::from_xml(xml).unwrap();
        let display = styles.resolve_table_style("Child").unwrap();
        let format = &display.conditional[&TableStyleCondition::FirstRow];
        let shading = format.paragraph_shading.as_ref().unwrap();
        assert_eq!(shading.val.as_deref(), Some("nil"));
        assert!(shading.fill.is_none());
        let borders = format.paragraph_borders.as_ref().unwrap();
        assert_eq!(borders.top.as_ref().unwrap().val.as_deref(), Some("nil"));
        assert_eq!(
            borders.bottom.as_ref().unwrap().val.as_deref(),
            Some("single")
        );
        assert_eq!(
            borders.left.as_ref().unwrap().val.as_deref(),
            Some("dashed")
        );
        assert_eq!(
            borders.right.as_ref().unwrap().val.as_deref(),
            Some("dotted")
        );
        assert_eq!(
            borders.between.as_ref().unwrap().val.as_deref(),
            Some("single")
        );
        assert_eq!(borders.bar.as_ref().unwrap().val.as_deref(), Some("double"));
        assert_eq!(format.fill.as_deref(), Some("#ABCDEF"));
        assert_eq!(
            format
                .borders
                .as_ref()
                .unwrap()
                .top
                .as_ref()
                .unwrap()
                .val
                .as_deref(),
            Some("dotted")
        );
    }

    #[test]
    fn conditional_table_text_alignment_inherits_without_scope_leaks() {
        let xml = r#"<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
          <w:docDefaults><w:pPrDefault><w:pPr><w:textAlignment w:val="bottom"/></w:pPr></w:pPrDefault></w:docDefaults>
          <w:style w:type="table" w:styleId="Base"><w:pPr><w:textAlignment w:val="center"/></w:pPr>
            <w:tblStylePr w:type="firstRow"><w:pPr><w:textAlignment w:val="top"/></w:pPr></w:tblStylePr>
          </w:style>
          <w:style w:type="table" w:styleId="Child"><w:basedOn w:val="Base"/>
            <w:tblStylePr w:type="firstRow"><w:pPr><w:textAlignment w:val="BASELINE"/>
              <w:rPr><w:textAlignment w:val="bottom"/></w:rPr></w:pPr>
              <w:tcPr><w:textAlignment w:val="bottom"/></w:tcPr>
            </w:tblStylePr>
          </w:style>
        </w:styles>"#;
        let styles = StylesPart::from_xml(xml).unwrap();
        assert_eq!(
            styles
                .doc_default_paragraph_properties()
                .unwrap()
                .text_alignment
                .as_deref(),
            Some("bottom")
        );
        assert_eq!(
            styles
                .resolve_table_paragraph_properties("Child")
                .unwrap()
                .text_alignment
                .as_deref(),
            Some("center")
        );
        for (id, expected) in [("Base", "top"), ("Child", "baseline")] {
            let display = styles.resolve_table_style(id).unwrap();
            let format = &display.conditional[&TableStyleCondition::FirstRow];
            assert_eq!(format.paragraph_text_alignment.as_deref(), Some(expected));
            assert!(!format.is_empty());
        }
    }

    #[test]
    fn mirror_indent_document_default_and_explicit_style_override() {
        let xml = r#"<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
          <w:docDefaults><w:pPrDefault><w:pPr><w:mirrorIndents/></w:pPr></w:pPrDefault></w:docDefaults>
          <w:style w:type="paragraph" w:styleId="Base"/>
          <w:style w:type="paragraph" w:styleId="Off"><w:basedOn w:val="Base"/><w:pPr><w:mirrorIndents w:val="0"/></w:pPr></w:style>
        </w:styles>"#;
        let styles = StylesPart::from_xml(xml).unwrap();
        assert_eq!(
            styles
                .doc_default_paragraph_properties()
                .unwrap()
                .mirror_indents,
            Some(true)
        );
        assert_eq!(
            styles
                .resolve_paragraph_properties("Off")
                .unwrap()
                .mirror_indents,
            Some(false)
        );
    }

    #[test]
    fn conditional_table_grid_controls_inherit_explicit_false_and_stay_in_scope() {
        let xml = r#"<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
          <w:style w:type="table" w:styleId="Base"><w:tblStylePr w:type="firstRow"><w:pPr>
            <w:suppressLineNumbers/><w:contextualSpacing/><w:suppressAutoHyphens/><w:snapToGrid/><w:adjustRightInd/><w:mirrorIndents/>
          </w:pPr></w:tblStylePr></w:style>
          <w:style w:type="table" w:styleId="Child"><w:basedOn w:val="Base"/>
            <w:tblStylePr w:type="firstRow"><w:pPr><w:contextualSpacing w:val="off"/><w:suppressAutoHyphens w:val="off"/><w:mirrorIndents w:val="false"/>
              <w:rPr><w:suppressLineNumbers w:val="0"/><w:snapToGrid w:val="0"/></w:rPr>
            </w:pPr><w:tcPr><w:adjustRightInd w:val="0"/></w:tcPr></w:tblStylePr>
          </w:style>
        </w:styles>"#;
        let styles = StylesPart::from_xml(xml).unwrap();
        let display = styles.resolve_table_style("Child").unwrap();
        let format = &display.conditional[&TableStyleCondition::FirstRow];
        assert_eq!(format.paragraph_suppress_line_numbers, Some(true));
        assert_eq!(format.paragraph_contextual_spacing, Some(false));
        assert_eq!(format.paragraph_snap_to_grid, Some(true));
        assert_eq!(format.paragraph_adjust_right_indent, Some(true));
        assert_eq!(format.paragraph_mirror_indents, Some(false));
        assert_eq!(format.paragraph_suppress_auto_hyphens, Some(false));
        assert!(!format.is_empty());
    }

    #[test]
    fn conditional_table_paragraph_controls_inherit_explicit_false_and_stay_in_scope() {
        let xml = r#"<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
          <w:style w:type="table" w:styleId="Base"><w:tblStylePr w:type="firstRow"><w:pPr>
            <w:bidi/><w:keepNext/><w:keepLines/><w:pageBreakBefore/><w:widowControl/>
          </w:pPr></w:tblStylePr></w:style>
          <w:style w:type="table" w:styleId="Child"><w:basedOn w:val="Base"/>
            <w:tblStylePr w:type="firstRow"><w:pPr><w:keepNext w:val="off"/><w:widowControl w:val="false"/>
              <w:rPr><w:bidi w:val="0"/><w:keepLines w:val="0"/></w:rPr>
            </w:pPr><w:tcPr><w:pageBreakBefore w:val="0"/></w:tcPr></w:tblStylePr>
          </w:style>
        </w:styles>"#;
        let styles = StylesPart::from_xml(xml).unwrap();
        let display = styles.resolve_table_style("Child").unwrap();
        let format = &display.conditional[&TableStyleCondition::FirstRow];
        assert_eq!(format.paragraph_bidi, Some(true));
        assert_eq!(format.paragraph_keep_next, Some(false));
        assert_eq!(format.paragraph_keep_lines, Some(true));
        assert_eq!(format.paragraph_page_break_before, Some(true));
        assert_eq!(format.paragraph_widow_control, Some(false));
        assert!(!format.is_empty());
    }

    #[test]
    fn conditional_table_spacing_and_indents_merge_per_attribute() {
        let xml = r#"<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
          <w:style w:type="table" w:styleId="Base">
            <w:tblStylePr w:type="firstRow"><w:pPr>
              <w:spacing w:before="120" w:after="240" w:line="360"/>
              <w:ind w:start="200" w:end="400" w:firstLineChars="100"/>
            </w:pPr></w:tblStylePr>
          </w:style>
          <w:style w:type="table" w:styleId="Child"><w:basedOn w:val="Base"/>
            <w:tblStylePr w:type="firstRow"><w:pPr>
              <w:spacing w:after="0" w:beforeAutospacing="1"/>
              <w:ind w:end="0"/>
              <w:rPr><w:spacing w:val="900"/><w:ind w:start="9999"/></w:rPr>
            </w:pPr><w:tcPr><w:spacing w:after="9999"/><w:ind w:start="9999"/></w:tcPr></w:tblStylePr>
          </w:style>
        </w:styles>"#;
        let styles = StylesPart::from_xml(xml).unwrap();
        let display = styles.resolve_table_style("Child").unwrap();
        let format = &display.conditional[&TableStyleCondition::FirstRow];
        let spacing = format.paragraph_spacing.as_ref().unwrap();
        assert_eq!(spacing.after, Some(0.0));
        assert_eq!(spacing.line, Some(1.5));
        assert!(spacing.before_auto);
        assert_eq!(spacing.before_auto_fallback.unwrap().points, Some(6.0));
        let indent = format.paragraph_indent.as_ref().unwrap();
        assert_eq!(indent.start, Some(10.0));
        assert_eq!(indent.end, Some(0.0));
        assert_eq!(indent.first_line_chars, Some(100));
        assert!(!format.is_empty());
    }

    #[test]
    fn table_style_indentation_inherits_and_ignored_child_types_reset_the_parent() {
        let styles = StylesPart::from_xml(r#"<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
          <w:style w:type="table" w:styleId="Parent"><w:tblPr><w:tblInd w:w="240" w:type="dxa"/></w:tblPr></w:style>
          <w:style w:type="table" w:styleId="Inherited"><w:basedOn w:val="Parent"/><w:tblStylePr w:type="firstRow"><w:tblPr><w:tblInd w:w="999" w:type="dxa"/></w:tblPr></w:tblStylePr></w:style>
          <w:style w:type="table" w:styleId="Zero"><w:basedOn w:val="Parent"/><w:tblPr><w:tblInd w:w="0" w:type="dxa"/></w:tblPr></w:style>
          <w:style w:type="table" w:styleId="Nil"><w:basedOn w:val="Parent"/><w:tblPr><w:tblInd w:w="800" w:type="nil"/></w:tblPr></w:style>
          <w:style w:type="table" w:styleId="Auto"><w:basedOn w:val="Parent"/><w:tblPr><w:tblInd w:w="800" w:type="auto"/></w:tblPr></w:style>
          <w:style w:type="table" w:styleId="Percent"><w:basedOn w:val="Parent"/><w:tblPr><w:tblInd w:w="800" w:type="pct"/></w:tblPr></w:style>
        </w:styles>"#).unwrap();
        for (name, width, kind) in [
            ("Inherited", 240.0, TableStyleIndentationType::Dxa),
            ("Zero", 0.0, TableStyleIndentationType::Dxa),
            ("Nil", 800.0, TableStyleIndentationType::Nil),
            ("Auto", 800.0, TableStyleIndentationType::Auto),
            ("Percent", 800.0, TableStyleIndentationType::Pct),
        ] {
            let indent = styles
                .resolve_table_style(name)
                .unwrap()
                .indentation
                .unwrap();
            assert_eq!(indent.width_twips, Some(width), "{name}");
            assert_eq!(indent.width_type, Some(kind), "{name}");
        }
    }

    #[test]
    fn normal_table_implicit_indent_does_not_create_a_missing_default_style() {
        let absent = StylesPart::from_xml(r#"<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:style w:type="paragraph" w:styleId="Normal"/></w:styles>"#).unwrap();
        assert!(absent.default_table_style().is_none());
        let normal = StylesPart::from_xml(r#"<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:style w:type="table" w:default="1" w:styleId="TableNormal"><w:name w:val="Normal Table"/></w:style><w:style w:type="table" w:styleId="Child"><w:basedOn w:val="TableNormal"/></w:style></w:styles>"#).unwrap();
        assert_eq!(
            normal
                .default_table_style()
                .unwrap()
                .indentation
                .unwrap()
                .width_twips,
            Some(0.0)
        );
        assert_eq!(
            normal
                .resolve_table_style("Child")
                .unwrap()
                .indentation
                .unwrap()
                .width_twips,
            Some(0.0)
        );
    }

    #[test]
    fn windows_builtin_table_identity_uses_name_and_custom_flag_without_changing_mac() {
        use crate::word_platform::{
            set_word_layout_platform, word_layout_platform, WordLayoutPlatform,
        };
        let previous = word_layout_platform();
        for platform in [WordLayoutPlatform::Windows, WordLayoutPlatform::Mac] {
            set_word_layout_platform(platform);
            for id in ["TableNormal", "ProbeIdentity"] {
                for name in [None, Some("Normal Table"), Some("Probe Named Table")] {
                    for custom in [None, Some("0"), Some("1")] {
                        let name_xml = name
                            .map(|name| format!(r#"<w:name w:val="{name}"/>"#))
                            .unwrap_or_default();
                        let flag = custom
                            .map(|value| format!(r#" w:customStyle="{value}""#))
                            .unwrap_or_default();
                        let xml = format!(
                            r#"<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:style w:type="table" w:default="1" w:styleId="{id}"{flag}>{name_xml}<w:tblPr><w:tblInd w:w="240" w:type="dxa"/></w:tblPr></w:style></w:styles>"#
                        );
                        let style = StylesPart::from_xml(&xml)
                            .unwrap()
                            .default_table_style()
                            .unwrap();
                        let builtin = platform == WordLayoutPlatform::Windows
                            && name == Some("Normal Table")
                            && custom != Some("1");
                        assert_eq!(
                            style.indentation.unwrap().width_twips,
                            Some(if builtin { 0.0 } else { 240.0 }),
                            "{platform:?}/{id}/{name:?}/{custom:?}"
                        );
                    }
                }
            }
        }
        set_word_layout_platform(previous);
    }

    #[test]
    fn windows_normal_table_zero_is_distinct_from_implicit_missing_styles() {
        use crate::word_platform::{
            set_word_layout_platform, word_layout_platform, WordLayoutPlatform,
        };
        let previous = word_layout_platform();
        set_word_layout_platform(WordLayoutPlatform::Windows);
        for kind in ["dxa", "nil", "auto", "pct"] {
            let xml = format!(
                r#"<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:style w:type="table" w:default="1" w:styleId="TableNormal"><w:name w:val="Normal Table"/><w:tblPr><w:tblInd w:w="240" w:type="{kind}"/></w:tblPr></w:style></w:styles>"#
            );
            let styles = StylesPart::from_xml(&xml).unwrap();
            assert_eq!(
                styles
                    .default_table_style()
                    .unwrap()
                    .indentation
                    .unwrap()
                    .width_twips,
                Some(0.0),
                "{kind}"
            );
        }
        assert!(StylesPart::word_default_windows()
            .default_table_style()
            .unwrap()
            .indentation
            .is_none());
        set_word_layout_platform(WordLayoutPlatform::Mac);
        let styles = StylesPart::from_xml(r#"<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:style w:type="table" w:styleId="TableNormal"><w:tblPr><w:tblInd w:w="240" w:type="dxa"/></w:tblPr></w:style></w:styles>"#).unwrap();
        assert_eq!(
            styles
                .resolve_table_style("TableNormal")
                .unwrap()
                .indentation
                .unwrap()
                .width_twips,
            Some(240.0)
        );
        set_word_layout_platform(previous);
    }

    #[test]
    fn windows_effects_fallback_does_not_replace_a_primary_style_with_the_same_id() {
        use crate::word_platform::{
            set_word_layout_platform, word_layout_platform, WordLayoutPlatform,
        };
        let previous = word_layout_platform();
        // The localized package id is deliberately not a built-in name.
        // Mac keeps the pre-existing fallback behavior even for this collision.
        let effects = r#"<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:style w:type="table" w:default="1" w:styleId="a1"><w:name w:val="Normal Table"/><w:tblPr><w:tblInd w:w="480" w:type="dxa"/></w:tblPr></w:style></w:styles>"#;
        let primary = r#"<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:style w:type="table" w:default="1" w:customStyle="1" w:styleId="a1"><w:name w:val="Probe Table"/><w:tblPr><w:tblInd w:w="240" w:type="dxa"/></w:tblPr></w:style></w:styles>"#;
        for platform in [WordLayoutPlatform::Windows, WordLayoutPlatform::Mac] {
            set_word_layout_platform(platform);
            let mut styles = StylesPart::from_xml(effects).unwrap();
            styles.parse_with_windows_table_fallback(primary).unwrap();
            assert_eq!(
                styles
                    .resolve_table_style("a1")
                    .unwrap()
                    .indentation
                    .unwrap()
                    .width_twips,
                Some(if platform == WordLayoutPlatform::Windows {
                    240.0
                } else {
                    480.0
                })
            );
        }
        set_word_layout_platform(previous);
    }

    #[test]
    fn windows_effects_fallback_keeps_normal_table_and_primary_default_precedence() {
        use crate::word_platform::{
            set_word_layout_platform, word_layout_platform, WordLayoutPlatform,
        };
        let previous = word_layout_platform();
        set_word_layout_platform(WordLayoutPlatform::Windows);
        let effects = r#"<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:style w:type="table" w:default="1" w:styleId="TableNormal"><w:name w:val="Normal Table"/><w:tblPr><w:tblInd w:w="480" w:type="dxa"/></w:tblPr></w:style><w:style w:type="table" w:styleId="EffectsOnly"><w:tblPr><w:tblInd w:w="480" w:type="dxa"/></w:tblPr></w:style></w:styles>"#;
        let mut styles = StylesPart::from_xml(effects).unwrap();
        styles.parse_with_windows_table_fallback(r#"<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:style w:type="table" w:default="1" w:styleId="CustomDefault"><w:tblPr><w:tblInd w:w="240" w:type="dxa"/></w:tblPr></w:style></w:styles>"#).unwrap();
        assert_eq!(styles.default_table_style_id(), Some("CustomDefault"));
        assert_eq!(
            styles
                .default_table_style()
                .unwrap()
                .indentation
                .unwrap()
                .width_twips,
            Some(240.0)
        );
        assert!(styles.resolve_table_style("EffectsOnly").is_none());
        assert_eq!(
            styles
                .resolve_table_style("TableNormal")
                .unwrap()
                .indentation
                .unwrap()
                .width_twips,
            Some(0.0)
        );
        let mut styles = StylesPart::from_xml(effects).unwrap();
        styles.parse_with_windows_table_fallback(r#"<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"/>"#).unwrap();
        assert_eq!(styles.default_table_style_id(), Some("TableNormal"));
        // Ordinary reparsing still replaces removed styles during editing.
        styles.parse(r#"<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"/>"#).unwrap();
        assert!(styles.default_table_style().is_none());
        set_word_layout_platform(previous);
    }

    #[test]
    fn table_style_paragraph_properties_skip_conditional_formats() {
        let xml = r#"
<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
  <w:style w:type="table" w:styleId="TableNormal"><w:name w:val="Normal Table"/></w:style>
  <w:style w:type="table" w:styleId="TableGrid">
    <w:basedOn w:val="TableNormal"/>
    <w:pPr><w:spacing w:after="0" w:line="240" w:lineRule="auto"/></w:pPr>
    <w:rPr><w:sz w:val="40"/></w:rPr>
    <w:tblStylePr w:type="firstRow"><w:pPr><w:spacing w:before="480"/></w:pPr></w:tblStylePr>
  </w:style>
</w:styles>"#;
        let styles = StylesPart::from_xml(xml).expect("styles");
        let spacing = styles
            .resolve_table_paragraph_properties("TableGrid")
            .and_then(|properties| properties.spacing)
            .expect("table style spacing");
        assert_eq!(spacing.after, Some(0.0));
        assert_eq!(spacing.line, Some(1.0));
        assert_eq!(spacing.before, None);
        assert!(styles.resolve_paragraph_properties("TableGrid").is_none());
        assert!(styles
            .resolve_table_paragraph_properties("TableNormal")
            .is_none());
    }

    #[test]
    fn table_style_ancestors_survive_nested_and_unknown_containers() {
        let xml = r#"
<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:x="other">
  <w:style w:type="table" w:styleId="T">
    <w:tblBorders><x:wrapper><w:tblBorders></w:tblBorders>
      <w:top w:val="single"/>
    </x:wrapper></w:tblBorders>
    <w:top w:val="double"/>
    <w:tblCellMar><w:tblCellMar/><x:wrapper/><w:left w:w="120"/></w:tblCellMar>
    <w:left w:w="240"/>
    <w:tcPr><w:tcPr></w:tcPr><x:wrapper><w:shd w:fill="112233"/></x:wrapper></w:tcPr>
    <w:shd w:fill="FFFFFF"/>
    <w:tblStylePr w:type="firstRow">
      <w:rPr><w:rPr></w:rPr><x:wrapper><w:b/><w:i/><w:color w:val="445566"/></x:wrapper></w:rPr>
      <x:rPr><w:b w:val="0"/><w:i w:val="0"/><w:color w:val="FFFFFF"/></x:rPr>
      <w:rPr/><w:color w:val="FFFFFF"/>
      <w:tcBorders><w:tcBorders></w:tcBorders><x:wrapper><w:top w:val="dashed"/></x:wrapper></w:tcBorders>
      <w:tcBorders/><w:top w:val="double"/>
    </w:tblStylePr>
  </w:style>
</w:styles>"#;
        let part = StylesPart::from_xml(xml).expect("parse nested table style");
        let style = part.resolve_table_style("T").expect("table style");
        assert_eq!(style.fill.as_deref(), Some("#112233"));
        assert_eq!(style.cell_margins.unwrap().left, Some(6.0));
        assert_eq!(
            style.borders.unwrap().top.unwrap().val.as_deref(),
            Some("single")
        );
        let first_row = &style.conditional[&TableStyleCondition::FirstRow];
        assert_eq!(first_row.bold, Some(true));
        assert_eq!(first_row.italic, Some(true));
        assert_eq!(first_row.color.as_deref(), Some("#445566"));
        assert_eq!(
            first_row
                .borders
                .as_ref()
                .unwrap()
                .top
                .as_ref()
                .unwrap()
                .val
                .as_deref(),
            Some("dashed")
        );
    }

    #[test]
    fn explicit_clear_table_style_shading_overrides_base_and_conditions() {
        let xml = r#"<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
          <w:style w:type="table" w:styleId="Base"><w:tcPr><w:shd w:val="clear" w:fill="123456"/></w:tcPr><w:tblStylePr w:type="firstRow"><w:tcPr><w:shd w:val="clear" w:fill="ABCDEF"/></w:tcPr></w:tblStylePr></w:style>
          <w:style w:type="table" w:styleId="Child"><w:basedOn w:val="Base"/><w:tcPr><w:shd w:val="clear" w:fill="auto"/></w:tcPr><w:tblStylePr w:type="firstRow"><w:tcPr><w:shd w:val="clear"></w:shd></w:tcPr></w:tblStylePr><w:tblStylePr w:type="band1Horz"><w:tcPr><w:shd w:val="clear" w:fill="auto"/></w:tcPr></w:tblStylePr></w:style>
          <w:style w:type="table" w:styleId="Omitted"><w:basedOn w:val="Base"/></w:style>
        </w:styles>"#;
        let styles = StylesPart::from_xml(xml).unwrap();
        let child = styles.resolve_table_style("Child").unwrap();
        assert_eq!(child.fill.as_deref(), Some("transparent"));
        assert_eq!(
            child.first_row.unwrap().fill.as_deref(),
            Some("transparent")
        );
        assert_eq!(child.band1_fill.as_deref(), Some("transparent"));
        assert!(child
            .conditional
            .values()
            .all(|format| format.fill.as_deref() == Some("transparent")));
        let omitted = styles.resolve_table_style("Omitted").unwrap();
        assert_eq!(omitted.fill.as_deref(), Some("#123456"));
        assert_eq!(omitted.first_row.unwrap().fill.as_deref(), Some("#ABCDEF"));
    }

    #[test]
    fn table_style_shading_resolves_themes_patterns_and_inheritance() {
        let mut theme = crate::theme::ThemePart::default();
        theme.colors.insert("accent1".into(), "#4472C4".into());
        let _scope = crate::theme::ThemeColorScope::enter(Some(&theme));
        let xml = r#"<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
          <w:style w:type="table" w:styleId="Base">
            <w:tcPr><w:shd w:val="clear" w:fill="FF0000" w:themeFill="accent1" w:themeFillShade="BF"/></w:tcPr>
            <w:tblStylePr w:type="firstRow"><w:tcPr><w:shd w:val="solid" w:themeColor="accent1" w:themeShade="BF"></w:shd></w:tcPr></w:tblStylePr>
            <w:tblStylePr w:type="band1Horz"><w:tcPr><w:shd w:val="pct12" w:color="000000" w:fill="FFFFFF"/></w:tcPr></w:tblStylePr>
          </w:style>
          <w:style w:type="table" w:styleId="Child"><w:basedOn w:val="Base"/></w:style>
        </w:styles>"#;
        let part = StylesPart::from_xml(xml).unwrap();
        let child = part.resolve_table_style("Child").unwrap();
        assert_eq!(child.fill.as_deref(), Some("#2F5496"));
        assert_eq!(child.first_row.unwrap().fill.as_deref(), Some("#2F5496"));
        assert_eq!(child.band1_fill.as_deref(), Some("#DFDFDF"));
    }

    #[test]
    fn parses_and_resolves_document_table_style_gallery() {
        let xml = r#"
<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
  <w:style w:type="table" w:default="1" w:styleId="TableNormal">
    <w:name w:val="Normal Table"/>
  </w:style>
  <w:style w:type="table" w:styleId="GridBase">
    <w:name w:val="Grid Base"/>
    <w:tblPr>
      <w:tblBorders>
        <w:top w:val="single" w:sz="8" w:color="102030"/>
        <w:insideH w:val="dashed" w:sz="4" w:color="auto"/>
      </w:tblBorders>
      <w:tblCellMar>
        <w:top w:w="40" w:type="dxa"/>
        <w:start w:w="120" w:type="dxa"/>
      </w:tblCellMar>
    </w:tblPr>
    <w:tcPr><w:shd w:fill="F0F0F0"/></w:tcPr>
    <w:tblStylePr w:type="firstRow">
      <w:rPr><w:b/><w:color w:val="FFFFFF"/></w:rPr>
      <w:tcPr><w:shd w:fill="112233"/></w:tcPr>
    </w:tblStylePr>
    <w:tblStylePr w:type="band1Horz">
      <w:tcPr><w:shd w:fill="DDEEFF"/></w:tcPr>
    </w:tblStylePr>
  </w:style>
  <w:style w:type="table" w:styleId="GridChild">
    <w:name w:val="Grid Child"/>
    <w:basedOn w:val="GridBase"/>
    <w:tblPr>
      <w:tblBorders><w:bottom w:val="double" w:sz="12" w:color="445566"/></w:tblBorders>
      <w:tblCellMar><w:end w:w="80" w:type="dxa"/></w:tblCellMar>
    </w:tblPr>
    <w:tblStylePr w:type="firstRow">
      <w:rPr><w:b w:val="0"/></w:rPr>
    </w:tblStylePr>
    <w:tblStylePr w:type="band2Horz">
      <w:tcPr><w:shd w:fill="CCDDEE"/></w:tcPr>
    </w:tblStylePr>
  </w:style>
</w:styles>
"#;

        let part = StylesPart::from_xml(xml).expect("parse table styles");
        assert_eq!(part.resolve_table_style_id("GridChild"), Some("GridChild"));
        assert_eq!(
            part.resolve_table_style_id(" grid child "),
            Some("GridChild")
        );

        let gallery = part.table_style_infos();
        assert_eq!(
            gallery
                .iter()
                .map(|style| (style.style_id.as_str(), style.name.as_str()))
                .collect::<Vec<_>>(),
            vec![("GridBase", "Grid Base"), ("GridChild", "Grid Child")],
            "TableNormal is not a selectable gallery entry and source order is stable"
        );

        let child = part
            .resolve_table_style("GridChild")
            .expect("resolve basedOn chain");
        assert_eq!(child.fill.as_deref(), Some("#F0F0F0"));
        assert_eq!(child.band1_fill.as_deref(), Some("#DDEEFF"));
        assert_eq!(child.band2_fill.as_deref(), Some("#CCDDEE"));
        let first = child.first_row.expect("first-row formatting");
        assert_eq!(first.fill.as_deref(), Some("#112233"));
        assert_eq!(first.color.as_deref(), Some("#FFFFFF"));
        assert_eq!(
            first.bold,
            Some(false),
            "child explicit off overrides parent on"
        );
        let borders = child.borders.expect("inherited borders");
        assert_eq!(
            borders.top.as_ref().and_then(|edge| edge.color.as_deref()),
            Some("#102030")
        );
        assert_eq!(
            borders.bottom.as_ref().and_then(|edge| edge.val.as_deref()),
            Some("double")
        );
        assert_eq!(
            borders
                .inside_h
                .as_ref()
                .and_then(|edge| edge.color.as_deref()),
            None,
            "auto color remains a downstream fallback"
        );
        let margins = child.cell_margins.expect("inherited margins");
        assert_eq!(margins.top, Some(2.0));
        assert_eq!(margins.start, Some(6.0));
        assert_eq!(margins.end, Some(4.0));
    }

    #[test]
    fn table_style_gallery_omits_normal_table_with_localized_id() {
        // Japanese Word packages give built-in styles opaque ids and keep the
        // English built-in name in `w:name`.
        let xml = r#"
<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
  <w:style w:type="table" w:default="1" w:styleId="a1">
    <w:name w:val="Normal Table"/>
    <w:tblPr>
      <w:tblCellMar>
        <w:top w:w="0" w:type="dxa"/>
        <w:left w:w="108" w:type="dxa"/>
      </w:tblCellMar>
    </w:tblPr>
  </w:style>
  <w:style w:type="table" w:styleId="af">
    <w:name w:val="Table Grid"/>
    <w:basedOn w:val="a1"/>
    <w:tblPr>
      <w:tblBorders><w:top w:val="single" w:sz="4" w:color="auto"/></w:tblBorders>
    </w:tblPr>
  </w:style>
</w:styles>
"#;

        let part = StylesPart::from_xml(xml).expect("parse table styles");
        assert_eq!(
            part.table_style_infos()
                .iter()
                .map(|style| (style.style_id.as_str(), style.name.as_str()))
                .collect::<Vec<_>>(),
            vec![("af", "Table Grid")],
            "Normal Table is matched by w:name when its id is localized"
        );
        assert_eq!(part.resolve_table_style_id("a1"), Some("a1"));
        assert_eq!(part.resolve_table_style_id("Normal Table"), Some("a1"));
        assert_eq!(part.default_table_style_id(), Some("a1"));
        let default = part.default_table_style().expect("default table style");
        assert_eq!(
            default.cell_margins.and_then(|margins| margins.top),
            Some(0.0)
        );
        let grid = part
            .resolve_table_style("Table Grid")
            .expect("gallery style still inherits Normal Table");
        assert_eq!(
            grid.cell_margins.and_then(|margins| margins.left),
            Some(5.4)
        );
    }

    #[test]
    fn parses_every_conditional_region_band_sizes_and_inherited_condition_edges() {
        let xml = r#"
<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
  <w:style w:type="table" w:styleId="Base">
    <w:tblPr>
      <w:tblStyleRowBandSize w:val="2"/>
      <w:tblStyleColBandSize w:val="1"/>
    </w:tblPr>
    <w:tblStylePr w:type="wholeTable">
      <w:tcPr><w:shd w:fill="999999"/></w:tcPr>
    </w:tblStylePr>
    <w:tblStylePr w:type="lastCol">
      <w:rPr><w:i/><w:color w:val="00FF00"/></w:rPr>
      <w:tcPr>
        <w:tcBorders>
          <w:left w:val="single" w:sz="8" w:color="AA0000"/>
          <w:insideH w:val="nil"/>
        </w:tcBorders>
        <w:shd w:fill="ABCDEF"/>
      </w:tcPr>
    </w:tblStylePr>
    <w:tblStylePr w:type="seCell">
      <w:tcPr><w:shd w:fill="0000FF"/></w:tcPr>
    </w:tblStylePr>
  </w:style>
  <w:style w:type="table" w:styleId="Derived">
    <w:basedOn w:val="Base"/>
    <w:tblPr><w:tblStyleColBandSize w:val="3"/></w:tblPr>
    <w:tblStylePr w:type="lastCol">
      <w:rPr><w:b/></w:rPr>
      <w:tcPr><w:tcBorders><w:left w:val="double" w:sz="4"/></w:tcBorders></w:tcPr>
    </w:tblStylePr>
  </w:style>
</w:styles>
"#;
        let part = StylesPart::from_xml(xml).expect("parse table styles");
        let style = part.resolve_table_style("Derived").expect("resolve style");
        assert_eq!(style.row_band_size, Some(2));
        assert_eq!(style.col_band_size, Some(3));
        assert!(
            style.fill.is_none(),
            "Word discards wholeTable conditional properties"
        );
        let last_col = &style.conditional[&TableStyleCondition::LastCol];
        assert_eq!(last_col.fill.as_deref(), Some("#ABCDEF"));
        assert_eq!(last_col.italic, Some(true));
        assert_eq!(last_col.bold, Some(true));
        assert_eq!(last_col.color.as_deref(), Some("#00FF00"));
        let borders = last_col.borders.as_ref().expect("conditional borders");
        assert_eq!(
            borders.left.as_ref().and_then(|edge| edge.val.as_deref()),
            Some("double"),
            "the derived style replaces the inherited edge"
        );
        assert_eq!(
            borders
                .inside_h
                .as_ref()
                .and_then(|edge| edge.val.as_deref()),
            Some("nil")
        );
        assert_eq!(
            style.conditional[&TableStyleCondition::SeCell]
                .fill
                .as_deref(),
            Some("#0000FF")
        );
        assert_eq!(style.conditional.len(), 2);
    }

    #[test]
    fn table_style_conditional_text_colors_resolve_auto_and_themes() {
        let mut theme = crate::theme::ThemePart::default();
        theme.colors.insert("accent1".into(), "#4472C4".into());
        let _scope = crate::theme::ThemeColorScope::enter(Some(&theme));
        let xml = r#"<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
          <w:style w:type="table" w:styleId="Base">
            <w:tblStylePr w:type="firstRow"><w:rPr><w:color w:val="FF0000"/></w:rPr></w:tblStylePr>
            <w:tblStylePr w:type="lastCol"><w:rPr><w:color w:val="00FF00"/></w:rPr></w:tblStylePr>
          </w:style>
          <w:style w:type="table" w:styleId="Child"><w:basedOn w:val="Base"/>
            <w:tblStylePr w:type="firstRow"><w:rPr><w:color w:val="auto"/></w:rPr></w:tblStylePr>
            <w:tblStylePr w:type="lastCol"><w:rPr><w:color w:val="FF0000" w:themeColor="accent1" w:themeShade="BF"/></w:rPr></w:tblStylePr>
            <w:tblStylePr w:type="band1Horz"><w:rPr><w:color w:themeColor="accent1" w:themeTint="80"/></w:rPr></w:tblStylePr>
            <w:tblStylePr w:type="seCell"><w:rPr><w:color w:val="123456" w:themeColor="missing"/></w:rPr></w:tblStylePr>
          </w:style>
          <w:style w:type="table" w:styleId="Inherited"><w:basedOn w:val="Child"/></w:style>
        </w:styles>"#;
        let part = StylesPart::from_xml(xml).unwrap();
        for id in ["Child", "Inherited"] {
            let style = part.resolve_table_style(id).unwrap();
            for (condition, expected) in [
                (TableStyleCondition::FirstRow, "#auto"),
                (TableStyleCondition::LastCol, "#2F5496"),
                (TableStyleCondition::Band1Horz, "#A1B8E1"),
                (TableStyleCondition::SeCell, "#123456"),
            ] {
                assert_eq!(
                    style.conditional[&condition].color.as_deref(),
                    Some(expected),
                    "{id}: {condition:?}"
                );
            }
            assert_eq!(
                style.first_row.as_ref().unwrap().color.as_deref(),
                Some("#auto")
            );
        }
        let base = part.resolve_table_style("Base").unwrap();
        assert_eq!(base.first_row.unwrap().color.as_deref(), Some("#FF0000"));
    }
    #[test]
    fn table_style_base_text_format_applies_before_conditional_regions() {
        use crate::document::{Table, TableStyleCellPosition};
        let xml = r#"<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
          <w:style w:type="table" w:styleId="Base"><w:rPr><w:b/><w:i/><w:color w:val="112233"/></w:rPr></w:style>
          <w:style w:type="table" w:styleId="Inherited"><w:basedOn w:val="Base"/></w:style>
          <w:style w:type="table" w:styleId="Child"><w:basedOn w:val="Inherited"/>
            <w:rPr><w:b w:val="0"/><w:color w:val="auto"/></w:rPr>
            <w:tblStylePr w:type="firstRow"><w:rPr><w:b/><w:i w:val="0"/><w:color w:val="445566"/></w:rPr></w:tblStylePr>
            <w:tblStylePr w:type="wholeTable"><w:rPr><w:b/><w:i w:val="0"/><w:color w:val="FF0000"/></w:rPr></w:tblStylePr>
          </w:style>
        </w:styles>"#;
        let styles = StylesPart::from_xml(xml).unwrap();
        let cell_format = |id: &str, row| {
            Table {
                resolved_style: styles.resolve_table_style(id),
                ..Default::default()
            }
            .table_style_cell_format(TableStyleCellPosition {
                row,
                row_count: 3,
                cell: 1,
                cell_count: 3,
            })
        };
        for id in ["Base", "Inherited"] {
            for row in [0, 1, 2] {
                let format = cell_format(id, row);
                assert_eq!(format.bold, Some(true), "{id} row {row}");
                assert_eq!(format.italic, Some(true));
                assert_eq!(format.color.as_deref(), Some("#112233"));
            }
        }
        let header = cell_format("Child", 0);
        assert_eq!(header.bold, Some(true));
        assert_eq!(header.italic, Some(false));
        assert_eq!(header.color.as_deref(), Some("#445566"));
        let body = cell_format("Child", 1);
        assert_eq!(body.bold, Some(false));
        assert_eq!(body.italic, Some(true));
        assert_eq!(body.color.as_deref(), Some("#auto"));
    }
    #[test]
    fn table_style_fonts_inherit_per_slot_and_conditional_region() {
        use crate::document::{Table, TableStyleCellPosition};
        let styles = StylesPart::from_xml(r#"<w:styles xmlns:w="urn:w">
          <w:style w:type="table" w:styleId="Base"><w:rPr><w:rFonts w:ascii="Base Latin" w:hAnsi="Base ANSI" w:eastAsia="Base EA" w:cs="Base CS" w:hint="eastAsia"/></w:rPr>
            <w:tblStylePr w:type="firstRow"><w:rPr><w:rFonts w:cs="Header CS"/></w:rPr></w:tblStylePr></w:style>
          <w:style w:type="table" w:styleId="Child"><w:basedOn w:val="Base"/><w:rPr><w:rFonts w:ascii="Ignored" w:asciiTheme="majorHAnsi" w:eastAsia="Child EA"/></w:rPr>
            <w:tblStylePr w:type="firstRow"><w:rPr><w:rFonts w:hAnsiTheme="minorHAnsi"/></w:rPr></w:tblStylePr>
            <w:tblStylePr w:type="wholeTable"><w:rPr><w:rFonts w:ascii="Ignored Whole"/></w:rPr></w:tblStylePr></w:style>
          <w:style w:type="table" w:styleId="Grandchild"><w:basedOn w:val="Child"/></w:style>
          <w:style w:type="table" w:styleId="Named"><w:basedOn w:val="Child"/><w:rPr><w:rFonts w:ascii="Named Latin"/></w:rPr></w:style>
        </w:styles>"#).unwrap();
        for id in ["Child", "Grandchild", "Named"] {
            let table = Table {
                resolved_style: styles.resolve_table_style(id),
                ..Default::default()
            };
            for row in [0, 1] {
                let format = table.table_style_cell_format(TableStyleCellPosition {
                    row,
                    row_count: 2,
                    cell: 1,
                    cell_count: 3,
                });
                let fonts = format.fonts;
                assert_eq!(fonts.east_asia.as_deref(), Some("Child EA"));
                assert_eq!(
                    fonts.complex.as_deref(),
                    Some(if row == 0 { "Header CS" } else { "Base CS" })
                );
                assert_eq!(fonts.hint, Some(FontHint::EastAsia));
                if id == "Named" {
                    assert_eq!(fonts.ascii.as_deref(), Some("Named Latin"));
                    assert_eq!(fonts.ascii_theme, None);
                } else {
                    assert_eq!(fonts.ascii, None);
                    assert_eq!(fonts.ascii_theme.as_deref(), Some("majorHAnsi"));
                }
                assert_eq!(
                    fonts.h_ansi.as_deref(),
                    if row == 0 { None } else { Some("Base ANSI") }
                );
                assert_eq!(
                    fonts.h_ansi_theme.as_deref(),
                    if row == 0 { Some("minorHAnsi") } else { None }
                );
            }
        }
        let serialized = serde_json::to_string(&TableStyleDisplay::default()).unwrap();
        assert!(!serialized.contains("fonts"));
    }

    #[test]
    fn conditional_paragraph_alignment_inherits_without_leaking_from_other_containers() {
        use crate::document::{Table, TableStyleCellPosition, TableStyleCondition};
        let styles = StylesPart::from_xml(
            r#"<w:styles xmlns:w="urn:w">
          <w:style w:type="table" w:styleId="Base">
            <w:tblStylePr w:type="firstRow"><w:pPr><w:jc w:val="center"/></w:pPr></w:tblStylePr>
            <w:tblStylePr w:type="lastRow"><w:pPr><w:jc w:val="right"/></w:pPr></w:tblStylePr>
          </w:style>
          <w:style w:type="table" w:styleId="Child"><w:basedOn w:val="Base"/>
            <w:tblStylePr w:type="firstRow"><w:rPr><w:b/><w:jc w:val="left"/></w:rPr></w:tblStylePr>
            <w:tblStylePr w:type="lastRow"><w:pPr><w:jc w:val="both"/></w:pPr></w:tblStylePr>
            <w:tblStylePr w:type="wholeTable"><w:pPr><w:jc w:val="end"/></w:pPr></w:tblStylePr>
          </w:style>
        </w:styles>"#,
        )
        .unwrap();
        let display = styles.resolve_table_style("Child").unwrap();
        let header = &display.conditional[&TableStyleCondition::FirstRow];
        assert_eq!(header.paragraph_alignment.as_deref(), Some("center"));
        assert_eq!(header.bold, Some(true));
        assert!(!header.is_empty());
        let table = Table {
            resolved_style: Some(display),
            ..Default::default()
        };
        for (row, expected) in [(0, Some("center")), (1, None), (2, Some("both"))] {
            let mut table = table.clone();
            table.look.last_row = Some(true);
            let format = table.table_style_cell_format(TableStyleCellPosition {
                row,
                row_count: 3,
                cell: 1,
                cell_count: 3,
            });
            assert_eq!(format.paragraph_alignment.as_deref(), expected);
        }
    }

    #[test]
    fn table_style_font_sizes_inherit_and_resolve_per_script_and_region() {
        use crate::document::{Table, TableStyleCellPosition};
        let styles = StylesPart::from_xml(r#"<w:styles xmlns:w="urn:w">
          <w:style w:type="table" w:styleId="Base"><w:rPr><w:sz w:val="18"/><w:szCs w:val="22"/></w:rPr>
            <w:tblStylePr w:type="firstRow"><w:rPr><w:sz w:val="28"/></w:rPr></w:tblStylePr>
          </w:style>
          <w:style w:type="table" w:styleId="Child"><w:basedOn w:val="Base"/>
            <w:rPr><w:szCs w:val="25"/></w:rPr>
            <w:tblStylePr w:type="firstRow"><w:rPr><w:szCs w:val="32"/></w:rPr></w:tblStylePr>
            <w:tblStylePr w:type="wholeTable"><w:rPr><w:sz w:val="90"/><w:szCs w:val="92"/></w:rPr></w:tblStylePr>
          </w:style>
          <w:style w:type="table" w:styleId="Grandchild"><w:basedOn w:val="Child"/></w:style>
        </w:styles>"#).unwrap();
        for id in ["Base", "Child", "Grandchild"] {
            let table = Table {
                resolved_style: styles.resolve_table_style(id),
                ..Default::default()
            };
            for row in [0, 1] {
                let format = table.table_style_cell_format(TableStyleCellPosition {
                    row,
                    row_count: 3,
                    cell: 1,
                    cell_count: 3,
                });
                assert_eq!(format.font_size, Some(if row == 0 { 14.0 } else { 9.0 }));
                assert_eq!(
                    format.font_size_complex,
                    Some(if id == "Base" {
                        11.0
                    } else if row == 0 {
                        16.0
                    } else {
                        12.5
                    })
                );
            }
        }
    }

    #[test]
    fn table_style_cycles_are_finite_and_keep_local_properties() {
        let xml = r#"
<w:styles xmlns:w="urn:w">
  <w:style w:type="table" w:styleId="A">
    <w:basedOn w:val="B"/><w:tcPr><w:shd w:fill="AAAAAA"/></w:tcPr>
  </w:style>
  <w:style w:type="table" w:styleId="B">
    <w:basedOn w:val="A"/>
    <w:tblStylePr w:type="band1Horz"><w:tcPr><w:shd w:fill="BBBBBB"/></w:tcPr></w:tblStylePr>
  </w:style>
</w:styles>
"#;
        let part = StylesPart::from_xml(xml).expect("parse cyclic styles");
        let resolved = part
            .resolve_table_style("A")
            .expect("local style survives cycle");
        assert_eq!(resolved.fill.as_deref(), Some("#AAAAAA"));
        assert_eq!(resolved.band1_fill.as_deref(), Some("#BBBBBB"));
        assert_eq!(part.table_style_infos().len(), 2);
    }

    #[test]
    fn default_table_style_supplies_word_normal_table_cell_margins() {
        let xml = r#"
<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
  <w:style w:type="paragraph" w:default="1" w:styleId="a">
    <w:name w:val="Normal"/>
  </w:style>
  <w:style w:type="table" w:default="1" w:styleId="a1">
    <w:name w:val="Normal Table"/>
    <w:tblPr>
      <w:tblInd w:w="0" w:type="dxa"/>
      <w:tblCellMar>
        <w:top w:w="0" w:type="dxa"/>
        <w:left w:w="108" w:type="dxa"/>
        <w:bottom w:w="0" w:type="dxa"/>
        <w:right w:w="108" w:type="dxa"/>
      </w:tblCellMar>
    </w:tblPr>
  </w:style>
  <w:style w:type="table" w:styleId="Grid">
    <w:name w:val="Table Grid"/>
  </w:style>
</w:styles>
"#;

        let part = StylesPart::from_xml(xml).expect("parse styles");
        assert_eq!(part.default_table_style_id(), Some("a1"));
        let display = part.default_table_style().expect("default table style");
        let margins = display
            .cell_margins
            .expect("Normal Table declares tblCellMar");
        assert_eq!(margins.top, Some(0.0));
        assert_eq!(margins.bottom, Some(0.0));
        assert_eq!(margins.left, Some(5.4));
        assert_eq!(margins.right, Some(5.4));
    }

    #[test]
    fn default_table_style_requires_the_default_marker() {
        let xml = r#"
<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
  <w:style w:type="table" w:styleId="Grid">
    <w:name w:val="Table Grid"/>
    <w:tblPr>
      <w:tblCellMar><w:top w:w="40" w:type="dxa"/></w:tblCellMar>
    </w:tblPr>
  </w:style>
</w:styles>
"#;

        let part = StylesPart::from_xml(xml).expect("parse styles");
        assert_eq!(part.default_table_style_id(), None);
        assert!(part.default_table_style().is_none());
    }

    #[test]
    fn paragraph_lengths_drop_the_fraction_of_a_twip() {
        let element = |xml: &'static str| BytesStart::from_content(xml, xml.find(' ').unwrap());
        let spacing =
            parse_spacing_definition(&element("w:spacing w:before=\"100.9\" w:after=\"60.9\""))
                .unwrap();
        assert_eq!((spacing.before, spacing.after), (Some(5.0), Some(3.0)));
        let indent =
            parse_indent_definition(&element("w:ind w:left=\"220.9\" w:hanging=\"-40.9\""))
                .unwrap();
        assert_eq!((indent.left, indent.hanging), (Some(11.0), Some(-2.0)));
    }

    #[test]
    fn a_font_size_drops_the_fraction_of_a_half_point() {
        assert_eq!(super::parse_half_points("21.12"), Some(10.5));
        assert_eq!(super::parse_half_points("37.92"), Some(18.5));
        assert_eq!(super::parse_half_points("21"), Some(10.5));
        assert_eq!(super::parse_half_points("x"), None);
    }
}
