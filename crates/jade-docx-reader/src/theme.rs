use crate::color::{
    apply_color_transforms, parse_color_transform, parse_explicit_color, parse_hsl_color,
    parse_linear_rgb,
};
use crate::document::ThemeColorTransform;
use quick_xml::escape::unescape;
use quick_xml::events::{BytesStart, Event};
use quick_xml::Reader;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

type ParseResult<T> = Result<T, Box<dyn std::error::Error>>;

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
pub struct ThemeFonts {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub latin: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub east_asia: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub complex: Option<String>,
    #[serde(default)]
    pub script_fonts: HashMap<String, String>,
}

impl ThemeFonts {
    fn set_latin(&mut self, value: Option<String>) {
        self.latin = normalize_typeface(value);
    }

    fn set_east_asia(&mut self, value: Option<String>) {
        self.east_asia = normalize_typeface(value);
    }

    fn set_complex(&mut self, value: Option<String>) {
        self.complex = normalize_typeface(value);
    }

    fn insert_script_font(&mut self, script: &str, value: Option<String>) {
        if let Some(normalized) = normalize_typeface(value) {
            self.script_fonts.insert(script.to_string(), normalized);
        }
    }

    fn preferred_latin(&self) -> Option<&str> {
        self.latin.as_deref().filter(|value| !value.is_empty())
    }

    fn preferred_complex(&self) -> Option<&str> {
        self.complex.as_deref().filter(|value| !value.is_empty())
    }

    fn preferred_east_asia(&self) -> Option<&str> {
        if let Some(value) = self.east_asia.as_deref().filter(|value| !value.is_empty()) {
            return Some(value);
        }

        for script in ["Jpan", "Hans", "Hant", "Hang"] {
            if let Some(value) = self.script_fonts.get(script) {
                if !value.is_empty() {
                    return Some(value.as_str());
                }
            }
        }

        self.script_fonts
            .values()
            .find(|value| !value.is_empty())
            .map(|value| value.as_str())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
pub struct ThemePart {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    pub major: ThemeFonts,
    pub minor: ThemeFonts,
    /// DrawingML color scheme keyed by semantic slots such as `accent1`,
    /// `dk1`, and `hlink`, with each palette value's ordered transforms resolved.
    #[serde(default)]
    pub colors: HashMap<String, String>,
    /// The format scheme's three effect styles (`a:effectStyleLst`), which a
    /// shape names by `a:effectRef idx` (1-based).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub effect_styles: Vec<ThemeEffectStyle>,
}

/// One theme effect style: its outer shadow and glow, in DrawingML's own
/// units (EMU, 60000ths of a degree, 100000ths of opacity).
#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
pub struct ThemeEffectStyle {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shadow: Option<ThemeEffect>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub glow: Option<ThemeEffect>,
}

/// An outer shadow (`blur`, `distance`, `direction`) or a glow (`blur` its
/// radius), with its colour: `#RRGGBB`, or `None` for the shape's own
/// (`phClr`).
#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
pub struct ThemeEffect {
    pub blur: i64,
    pub distance: i64,
    pub direction: i64,
    pub color: Option<String>,
    /// Opacity in 100000ths.
    pub alpha: i64,
}

/// The `a:effectStyleLst` of a theme.
fn parse_effect_styles(xml: &str) -> Vec<ThemeEffectStyle> {
    let mut reader = Reader::from_str(xml);
    reader.config_mut().trim_text(true);
    let mut buf = Vec::new();
    let mut styles = Vec::new();
    let mut in_list = false;
    let mut current: Option<ThemeEffectStyle> = None;
    // Which effect the colour elements are describing: true for the glow.
    let mut active: Option<bool> = None;
    let number = |e: &BytesStart, key: &[u8]| {
        attr_value(e, key)
            .and_then(|value| value.parse::<i64>().ok())
            .unwrap_or(0)
    };
    loop {
        let event = reader.read_event_into(&mut buf);
        match event {
            Ok(Event::Start(ref e)) | Ok(Event::Empty(ref e)) => {
                let name = e.name();
                match local_name(name.as_ref()) {
                    b"effectStyleLst" => in_list = true,
                    b"effectStyle" if in_list => current = Some(ThemeEffectStyle::default()),
                    b"outerShdw" => {
                        if let Some(style) = current.as_mut() {
                            style.shadow = Some(ThemeEffect {
                                blur: number(e, b"blurRad"),
                                distance: number(e, b"dist"),
                                direction: number(e, b"dir"),
                                color: None,
                                alpha: 100_000,
                            });
                            active = Some(false);
                        }
                    }
                    b"glow" => {
                        if let Some(style) = current.as_mut() {
                            style.glow = Some(ThemeEffect {
                                blur: number(e, b"rad"),
                                alpha: 100_000,
                                ..ThemeEffect::default()
                            });
                            active = Some(true);
                        }
                    }
                    b"srgbClr" | b"schemeClr" => {
                        let effect = match (current.as_mut(), active) {
                            (Some(style), Some(true)) => style.glow.as_mut(),
                            (Some(style), Some(false)) => style.shadow.as_mut(),
                            _ => None,
                        };
                        if let Some(effect) = effect {
                            effect.color = if local_name(name.as_ref()) == b"srgbClr" {
                                attr_value(e, b"val").and_then(normalize_hex_color)
                            } else {
                                None
                            };
                        }
                    }
                    b"alpha" => {
                        let effect = match (current.as_mut(), active) {
                            (Some(style), Some(true)) => style.glow.as_mut(),
                            (Some(style), Some(false)) => style.shadow.as_mut(),
                            _ => None,
                        };
                        if let Some(effect) = effect {
                            effect.alpha = number(e, b"val");
                        }
                    }
                    _ => {}
                }
            }
            Ok(Event::End(ref e)) => match local_name(e.name().as_ref()) {
                b"effectStyleLst" => in_list = false,
                b"effectStyle" => {
                    if let Some(style) = current.take() {
                        styles.push(style);
                    }
                }
                b"outerShdw" | b"glow" => active = None,
                _ => {}
            },
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
        buf.clear();
    }
    styles
}

impl ThemePart {
    pub fn from_xml(xml: &str) -> ParseResult<Self> {
        let mut reader = Reader::from_str(xml);
        reader.config_mut().trim_text(true);

        let mut part = ThemePart {
            effect_styles: parse_effect_styles(xml),
            ..ThemePart::default()
        };
        let mut buf = Vec::new();
        let mut in_major = false;
        let mut in_minor = false;
        let mut in_color_scheme = false;
        let mut current_color_slot: Option<String> = None;
        let mut current_color_value: Option<(String, String, Vec<ThemeColorTransform>)> = None;

        loop {
            let event = reader.read_event_into(&mut buf);
            let is_start = matches!(&event, Ok(Event::Start(_)));
            match event {
                Ok(Event::Start(ref e)) | Ok(Event::Empty(ref e)) => {
                    let name = e.name();
                    let name = local_name(name.as_ref());
                    match name {
                        b"clrScheme" => {
                            in_color_scheme = true;
                            part.name = attr_value(e, b"name").filter(|value| !value.is_empty());
                        }
                        b"majorFont" => in_major = true,
                        b"minorFont" => in_minor = true,
                        b"srgbClr" if in_color_scheme => {
                            current_color_value = None;
                            if let (Some(slot), Some(color)) = (
                                current_color_slot.as_ref(),
                                attr_value(e, b"val").and_then(normalize_hex_color),
                            ) {
                                part.colors.insert(slot.clone(), color.clone());
                                current_color_value =
                                    is_start.then(|| (slot.clone(), color, Vec::new()));
                            }
                        }
                        b"sysClr" if in_color_scheme => {
                            current_color_value = None;
                            if let (Some(slot), Some(color)) = (
                                current_color_slot.as_ref(),
                                attr_value(e, b"lastClr")
                                    .or_else(|| attr_value(e, b"val"))
                                    .and_then(normalize_hex_color),
                            ) {
                                part.colors.insert(slot.clone(), color.clone());
                                current_color_value =
                                    is_start.then(|| (slot.clone(), color, Vec::new()));
                            }
                        }
                        b"prstClr" if in_color_scheme => {
                            current_color_value = None;
                            if let (Some(slot), Some(color)) =
                                (current_color_slot.as_ref(), parse_explicit_color(e))
                            {
                                part.colors.insert(slot.clone(), color.clone());
                                current_color_value =
                                    is_start.then(|| (slot.clone(), color, Vec::new()));
                            }
                        }
                        b"scrgbClr" | b"hslClr" if in_color_scheme => {
                            current_color_value = None;
                            if let (Some(slot), Some(color)) = (
                                current_color_slot.as_ref(),
                                if name == b"hslClr" {
                                    parse_hsl_color(e)
                                } else {
                                    parse_linear_rgb(e)
                                },
                            ) {
                                part.colors.insert(slot.clone(), color.clone());
                                current_color_value =
                                    is_start.then(|| (slot.clone(), color, Vec::new()));
                            }
                        }
                        b"lumMod" | b"lumOff" | b"tint" | b"shade" => {
                            if let (Some((_, _, transforms)), Some(transform)) =
                                (current_color_value.as_mut(), parse_color_transform(e))
                            {
                                transforms.push(transform);
                            }
                        }
                        b"latin" => {
                            let value = attr_value(e, b"typeface");
                            if in_major {
                                part.major.set_latin(value);
                            } else if in_minor {
                                part.minor.set_latin(value);
                            }
                        }
                        b"ea" => {
                            let value = attr_value(e, b"typeface");
                            if in_major {
                                part.major.set_east_asia(value);
                            } else if in_minor {
                                part.minor.set_east_asia(value);
                            }
                        }
                        b"cs" => {
                            let value = attr_value(e, b"typeface");
                            if in_major {
                                part.major.set_complex(value);
                            } else if in_minor {
                                part.minor.set_complex(value);
                            }
                        }
                        b"font" => {
                            if in_major || in_minor {
                                let script = attr_value(e, b"script");
                                let typeface = attr_value(e, b"typeface");
                                if let Some(script) = script {
                                    if in_major {
                                        part.major.insert_script_font(&script, typeface);
                                    } else {
                                        part.minor.insert_script_font(&script, typeface);
                                    }
                                }
                            }
                        }
                        _ if in_color_scheme && is_theme_color_slot(name) => {
                            current_color_slot =
                                Some(String::from_utf8_lossy(name).to_ascii_lowercase());
                        }
                        _ => {}
                    }
                }
                Ok(Event::End(ref e)) => {
                    let name = e.name();
                    let name = local_name(name.as_ref());
                    match name {
                        b"clrScheme" => {
                            in_color_scheme = false;
                            current_color_slot = None;
                            current_color_value = None;
                        }
                        b"srgbClr" | b"sysClr" | b"scrgbClr" | b"hslClr" | b"prstClr" => {
                            if let Some((slot, color, transforms)) = current_color_value.take() {
                                if let Some(resolved) = apply_color_transforms(&color, &transforms)
                                {
                                    part.colors.insert(slot, resolved);
                                }
                            }
                        }
                        b"majorFont" => in_major = false,
                        b"minorFont" => in_minor = false,
                        _ if is_theme_color_slot(name) => {
                            current_color_slot = None;
                            current_color_value = None;
                        }
                        _ => {}
                    }
                }
                Ok(Event::Eof) => break,
                Err(err) => return Err(format!("Theme XML parsing error: {err}").into()),
                _ => {}
            }
            buf.clear();
        }

        Ok(part)
    }

    pub fn resolve_theme_font(&self, key: &str) -> Option<&str> {
        let key = key.trim().as_bytes();
        let prefix = key.get(..5)?;
        let fonts = if prefix.eq_ignore_ascii_case(b"major") {
            &self.major
        } else if prefix.eq_ignore_ascii_case(b"minor") {
            &self.minor
        } else {
            return None;
        };
        let contains = |part: &[u8]| {
            key.windows(part.len())
                .any(|window| window.eq_ignore_ascii_case(part))
        };
        if contains(b"eastasia") {
            return fonts.preferred_east_asia();
        }
        if contains(b"bidi") || contains(b"cs") {
            return fonts.preferred_complex();
        }
        fonts.preferred_latin()
    }

    pub fn resolve_theme_token(&self, token: &str) -> Option<&str> {
        // Concrete Latin face names cannot become a '+' token after trimming.
        if token
            .as_bytes()
            .first()
            .is_some_and(u8::is_ascii_alphanumeric)
        {
            return None;
        }
        // Canonical theme tokens have no surrounding whitespace. Avoid Unicode
        // trimming for each of the four slots on every ordinary themed run.
        let token = if token.starts_with('+')
            && token.as_bytes().last().is_some_and(u8::is_ascii_alphabetic)
        {
            token
        } else {
            token.trim()
        };
        if !token.starts_with('+') {
            return None;
        }
        for (key, fonts, slot) in [
            ("+mn-lt", &self.minor, 0),
            ("+mj-lt", &self.major, 0),
            ("+mn-ea", &self.minor, 1),
            ("+mj-ea", &self.major, 1),
            ("+mn-cs", &self.minor, 2),
            ("+mj-cs", &self.major, 2),
        ] {
            if token.eq_ignore_ascii_case(key) {
                return match slot {
                    0 => fonts.preferred_latin(),
                    1 => fonts.preferred_east_asia(),
                    _ => fonts.preferred_complex(),
                };
            }
        }
        None
    }

    /// Whether resolving this run can fill a face or replace a theme token.
    pub fn has_resolvable_font_reference(&self, props: &crate::document::RunProperties) -> bool {
        props
            .fonts
            .as_ref()
            .into_iter()
            .chain(props.ruby.as_ref().and_then(|ruby| ruby.fonts.as_ref()))
            .any(|fonts| self.has_resolvable_fonts(fonts))
            || props.ruby.as_ref().is_some_and(|ruby| {
                ruby.guide_runs.iter().any(|run| {
                    run.properties
                        .as_deref()
                        .is_some_and(|props| self.has_resolvable_font_reference(props))
                })
            })
    }

    fn has_resolvable_fonts(&self, fonts: &crate::document::RunFonts) -> bool {
        [
            (&fonts.ascii, &fonts.ascii_theme),
            (&fonts.h_ansi, &fonts.h_ansi_theme),
            (&fonts.east_asia, &fonts.east_asia_theme),
            (&fonts.complex, &fonts.complex_theme),
        ]
        .into_iter()
        .any(|(face, theme)| match face.as_deref() {
            Some(face) => self.resolve_theme_token(face).is_some(),
            None => theme
                .as_deref()
                .is_some_and(|key| self.resolve_theme_font(key).is_some()),
        })
    }

    pub fn resolve_theme_color(&self, key: &str) -> Option<&str> {
        let key = key.trim().to_ascii_lowercase();
        self.colors.get(&key).map(String::as_str).or_else(|| {
            // DrawingML's text and background slots map onto the scheme's
            // dark and light ones (the default `w:clrSchemeMapping`).
            let mapped = match key.as_str() {
                "tx1" => "dk1",
                "bg1" => "lt1",
                "tx2" => "dk2",
                "bg2" => "lt2",
                _ => return None,
            };
            self.colors.get(mapped).map(String::as_str)
        })
    }

    /// Resolve DrawingML logical slots through the document's color mapping.
    /// Read every target from the original scheme so swapped accents do not chain.
    /// Physical dark/light slots remain available without mapping.
    pub fn with_drawing_color_mapping(&self, mapping: &HashMap<String, String>) -> Self {
        let mut mapped = self.clone();
        for (source, target) in mapping {
            let source = match source.as_str() {
                "t1" => "tx1",
                "t2" => "tx2",
                "bg1" | "bg2" | "accent1" | "accent2" | "accent3" | "accent4" | "accent5"
                | "accent6" => source.as_str(),
                "hyperlink" => "hlink",
                "followedHyperlink" => "folhlink",
                _ => continue,
            };
            let target = match target.as_str() {
                "dark1" => "dk1",
                "dark2" => "dk2",
                "light1" => "lt1",
                "light2" => "lt2",
                "hyperlink" => "hlink",
                "followedHyperlink" => "folhlink",
                "accent1" | "accent2" | "accent3" | "accent4" | "accent5" | "accent6" => {
                    target.as_str()
                }
                _ => continue,
            };
            if let Some(color) = self.colors.get(target) {
                mapped.colors.insert(source.to_owned(), color.clone());
            }
        }
        mapped
    }

    /// Word's Office theme, which a document without a theme part is drawn
    /// with.
    pub fn office_default() -> Self {
        const OFFICE: &str = r#"<a:theme xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" name="Office"><a:themeElements><a:clrScheme name="Office"><a:dk1><a:sysClr val="windowText" lastClr="000000"/></a:dk1><a:lt1><a:sysClr val="window" lastClr="FFFFFF"/></a:lt1><a:dk2><a:srgbClr val="44546A"/></a:dk2><a:lt2><a:srgbClr val="E7E6E6"/></a:lt2><a:accent1><a:srgbClr val="4472C4"/></a:accent1><a:accent2><a:srgbClr val="ED7D31"/></a:accent2><a:accent3><a:srgbClr val="A5A5A5"/></a:accent3><a:accent4><a:srgbClr val="FFC000"/></a:accent4><a:accent5><a:srgbClr val="5B9BD5"/></a:accent5><a:accent6><a:srgbClr val="70AD47"/></a:accent6><a:hlink><a:srgbClr val="0563C1"/></a:hlink><a:folHlink><a:srgbClr val="954F72"/></a:folHlink></a:clrScheme></a:themeElements></a:theme>"#;
        Self::from_xml(OFFICE).unwrap_or_default()
    }

    /// Resolves every theme font reference on `props` to a concrete face:
    /// `+mn-lt`-style tokens stored in the name slots, and `w:asciiTheme`-style
    /// attributes filling slots that have no explicit name. Shared by the
    /// editor's load-time flattening and the headless/PDF layout path so both
    /// lay out theme-font documents with the same faces.
    pub fn apply_to_run_properties(&self, props: &mut crate::document::RunProperties) {
        for fonts in props
            .fonts
            .iter_mut()
            .chain(props.ruby.iter_mut().filter_map(|ruby| ruby.fonts.as_mut()))
        {
            let resolve_slot = |slot: &mut Option<std::rc::Rc<str>>, theme_key: Option<&str>| {
                if let Some(value) = slot.as_deref() {
                    if let Some(font) = self.resolve_theme_token(value) {
                        *slot = Some(std::rc::Rc::from(font));
                    }
                } else if let Some(theme_key) = theme_key {
                    if let Some(font) = self.resolve_theme_font(theme_key) {
                        *slot = Some(std::rc::Rc::from(font));
                    }
                }
            };

            resolve_slot(&mut fonts.ascii, fonts.ascii_theme.as_deref());
            resolve_slot(&mut fonts.h_ansi, fonts.h_ansi_theme.as_deref());
            resolve_slot(&mut fonts.east_asia, fonts.east_asia_theme.as_deref());
            resolve_slot(&mut fonts.complex, fonts.complex_theme.as_deref());
        }

        if let Some(ruby) = props.ruby.as_mut() {
            for run in &mut ruby.guide_runs {
                if let Some(properties) = run.properties.as_deref_mut() {
                    self.apply_to_run_properties(properties);
                }
            }
        }

        if props.font_family.is_none() {
            if let Some(family) = props
                .fonts
                .as_ref()
                .and_then(|fonts| fonts.ascii.as_ref().or(fonts.h_ansi.as_ref()))
            {
                props.font_family = Some(family.clone());
            }
        }
    }
}

fn local_name(name: &[u8]) -> &[u8] {
    match name.iter().rposition(|b| *b == b':') {
        Some(idx) => &name[idx + 1..],
        None => name,
    }
}

fn attr_value(element: &BytesStart, key: &[u8]) -> Option<String> {
    for attr in element.attributes().flatten() {
        let attr_name = local_name(attr.key.as_ref());
        if attr_name == key {
            let encoded = String::from_utf8_lossy(&attr.value);
            return unescape(&encoded).ok().map(|value| value.into_owned());
        }
    }
    None
}

fn normalize_typeface(value: Option<String>) -> Option<String> {
    value
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
}

fn is_theme_color_slot(name: &[u8]) -> bool {
    matches!(
        name,
        b"dk1"
            | b"lt1"
            | b"dk2"
            | b"lt2"
            | b"accent1"
            | b"accent2"
            | b"accent3"
            | b"accent4"
            | b"accent5"
            | b"accent6"
            | b"hlink"
            | b"folHlink"
    )
}

std::thread_local! {
    /// The colour scheme of the document being read, while one is: text
    /// that names a theme colour (`w:color w:themeColor`) takes its colour
    /// from it, as Word draws it, rather than from the cached `w:val`.
    static READING_COLORS: std::cell::RefCell<Option<HashMap<String, String>>> =
        const { std::cell::RefCell::new(None) };
}

/// While alive, run colours that name a theme slot resolve against
/// `theme`'s colour scheme (see [`text_theme_color`]). Dropping it restores
/// whatever scope was there before.
pub struct ThemeColorScope {
    previous: Option<HashMap<String, String>>,
}

impl ThemeColorScope {
    pub fn enter(theme: Option<&ThemePart>) -> Self {
        Self::enter_with_mapping(theme, &HashMap::new())
    }

    /// Apply document settings once against the original physical scheme.
    /// Mapping targets are physical slots, so mappings never chain or recurse.
    pub fn enter_with_mapping(
        theme: Option<&ThemePart>,
        mapping: &HashMap<String, String>,
    ) -> Self {
        let colors = theme.map(|theme| {
            let mut colors = theme.colors.clone();
            for (source, target) in mapping {
                let source = match source.as_str() {
                    "t1" => "text1",
                    "t2" => "text2",
                    "bg1" => "background1",
                    "bg2" => "background2",
                    "accent1" | "accent2" | "accent3" | "accent4" | "accent5" | "accent6"
                    | "hyperlink" | "followedHyperlink" => source.as_str(),
                    _ => continue,
                };
                let target = match target.as_str() {
                    "dark1" => "dk1",
                    "dark2" => "dk2",
                    "light1" => "lt1",
                    "light2" => "lt2",
                    "hyperlink" => "hlink",
                    "followedHyperlink" => "folhlink",
                    "accent1" | "accent2" | "accent3" | "accent4" | "accent5" | "accent6" => {
                        target.as_str()
                    }
                    _ => continue,
                };
                if let Some(color) = theme.colors.get(target) {
                    colors.insert(source.to_owned(), color.clone());
                }
            }
            colors
        });
        let previous = READING_COLORS.with(|cell| cell.replace(colors));
        ThemeColorScope { previous }
    }
}

impl Drop for ThemeColorScope {
    fn drop(&mut self) {
        let previous = self.previous.take();
        READING_COLORS.with(|cell| *cell.borrow_mut() = previous);
    }
}

/// `w:color`'s theme reference (ECMA-376 Part 1 §17.3.2.6) in the colour
/// scheme being read: `themeColor` names the slot (`accent1`, `text1`, …,
/// mapped through the scoped `w:clrSchemeMapping`), `themeTint` and
/// `themeShade` (hex bytes) lighten and darken it in HSL, as Word does.
/// When both transforms are present, Word uses tint (MS-OI29500 §2.1.72).
/// `None` outside a [`ThemeColorScope`] or for an unknown slot.
pub fn text_theme_color(
    theme_color: &str,
    tint: Option<&str>,
    shade: Option<&str>,
) -> Option<String> {
    let slot = match theme_color {
        "dark1" | "text1" => "dk1",
        "light1" | "background1" => "lt1",
        "dark2" | "text2" => "dk2",
        "light2" | "background2" => "lt2",
        "hyperlink" => "hlink",
        "followedHyperlink" => "folhlink",
        other if other.starts_with("accent") => other,
        _ => return None,
    };
    let base = READING_COLORS.with(|cell| {
        cell.borrow().as_ref().and_then(|colors| {
            colors
                .get(theme_color)
                .or_else(|| colors.get(slot))
                .cloned()
        })
    })?;
    let hex = base.trim_start_matches('#');
    if hex.len() != 6 || !hex.is_ascii() {
        return None;
    }
    let channel = |at: usize| u8::from_str_radix(&hex[at..at + 2], 16).ok();
    let (r, g, b) = (channel(0)?, channel(2)?, channel(4)?);
    let fraction = |value: Option<&str>| {
        value
            .and_then(|value| u8::from_str_radix(value.trim(), 16).ok())
            .map(|value| value as f64 / 255.0)
    };
    let (h, s, mut l) = rgb_to_hsl(r, g, b);
    if let Some(tint) = fraction(tint) {
        l = l * tint + (1.0 - tint);
    }
    if tint.is_none() {
        if let Some(shade) = fraction(shade) {
            l *= shade;
        }
    }
    let (r, g, b) = hsl_to_rgb(h, s, l.clamp(0.0, 1.0));
    Some(format!("#{r:02X}{g:02X}{b:02X}"))
}

/// Word gives underline themeTint precedence over themeShade (MS-OI29500 §2.1.100).
pub fn underline_theme_color(
    name: &str,
    tint: Option<&str>,
    shade: Option<&str>,
) -> Option<String> {
    text_theme_color(name, tint, shade)
}

fn rgb_to_hsl(r: u8, g: u8, b: u8) -> (f64, f64, f64) {
    let (r, g, b) = (r as f64 / 255.0, g as f64 / 255.0, b as f64 / 255.0);
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let l = (max + min) / 2.0;
    if (max - min).abs() < f64::EPSILON {
        return (0.0, 0.0, l);
    }
    let d = max - min;
    let s = if l > 0.5 {
        d / (2.0 - max - min)
    } else {
        d / (max + min)
    };
    let h = if max == r {
        (g - b) / d + if g < b { 6.0 } else { 0.0 }
    } else if max == g {
        (b - r) / d + 2.0
    } else {
        (r - g) / d + 4.0
    } / 6.0;
    (h, s, l)
}

fn hsl_to_rgb(h: f64, s: f64, l: f64) -> (u8, u8, u8) {
    let to = |value: f64| (value * 255.0).round().clamp(0.0, 255.0) as u8;
    if s <= f64::EPSILON {
        return (to(l), to(l), to(l));
    }
    let q = if l < 0.5 {
        l * (1.0 + s)
    } else {
        l + s - l * s
    };
    let p = 2.0 * l - q;
    let hue = |mut t: f64| {
        if t < 0.0 {
            t += 1.0;
        }
        if t > 1.0 {
            t -= 1.0;
        }
        if t < 1.0 / 6.0 {
            p + (q - p) * 6.0 * t
        } else if t < 0.5 {
            q
        } else if t < 2.0 / 3.0 {
            p + (q - p) * (2.0 / 3.0 - t) * 6.0
        } else {
            p
        }
    };
    (to(hue(h + 1.0 / 3.0)), to(hue(h)), to(hue(h - 1.0 / 3.0)))
}

fn normalize_hex_color(value: String) -> Option<String> {
    let value = value.trim().trim_start_matches('#');
    (value.len() == 6 && value.bytes().all(|byte| byte.is_ascii_hexdigit()))
        .then(|| format!("#{}", value.to_ascii_uppercase()))
}

#[cfg(test)]
mod tests {
    #[test]
    fn drawing_color_mapping_keeps_physical_slots_and_swaps_once() {
        let theme = ThemePart::office_default();
        let mapped = theme.with_drawing_color_mapping(&HashMap::from([
            ("t1".into(), "light1".into()),
            ("bg1".into(), "dark1".into()),
            ("accent1".into(), "accent2".into()),
            ("accent2".into(), "accent1".into()),
            ("hyperlink".into(), "followedHyperlink".into()),
        ]));
        for (logical, physical) in [
            ("tx1", "lt1"),
            ("bg1", "dk1"),
            ("accent1", "accent2"),
            ("accent2", "accent1"),
            ("hlink", "folhlink"),
            ("dk1", "dk1"),
            ("lt1", "lt1"),
            ("tx2", "dk2"),
        ] {
            assert_eq!(
                mapped.resolve_theme_color(logical),
                theme.resolve_theme_color(physical)
            );
        }
        assert_eq!(theme.resolve_theme_color("tx1"), Some("#000000"));
    }

    use super::*;

    #[test]
    fn effect_styles_keep_their_shadows_and_glows() {
        let xml = r#"<a:theme xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"><a:themeElements><a:fmtScheme name="x"><a:effectStyleLst><a:effectStyle><a:effectLst/></a:effectStyle><a:effectStyle><a:effectLst><a:glow rad="63500"><a:schemeClr val="phClr"><a:alpha val="40000"/></a:schemeClr></a:glow></a:effectLst></a:effectStyle><a:effectStyle><a:effectLst><a:outerShdw blurRad="57150" dist="19050" dir="5400000" algn="ctr"><a:srgbClr val="000000"><a:alpha val="63000"/></a:srgbClr></a:outerShdw></a:effectLst></a:effectStyle></a:effectStyleLst></a:fmtScheme></a:themeElements></a:theme>"#;
        let theme = ThemePart::from_xml(xml).unwrap();
        assert_eq!(theme.effect_styles.len(), 3);
        assert_eq!(theme.effect_styles[0], ThemeEffectStyle::default());
        let glow = theme.effect_styles[1].glow.as_ref().unwrap();
        assert_eq!(
            (glow.blur, glow.alpha, glow.color.as_deref()),
            (63_500, 40_000, None)
        );
        let shadow = theme.effect_styles[2].shadow.as_ref().unwrap();
        assert_eq!(
            (shadow.blur, shadow.distance, shadow.direction, shadow.alpha),
            (57_150, 19_050, 5_400_000, 63_000)
        );
        assert_eq!(shadow.color.as_deref(), Some("#000000"));
    }

    #[test]
    fn text_theme_colours_follow_the_scheme_being_read() {
        let mut theme = ThemePart::default();
        theme.colors.insert("accent1".into(), "#4472C4".into());
        theme.colors.insert("dk1".into(), "#000000".into());
        theme.colors.insert("folhlink".into(), "#954F72".into());
        assert_eq!(text_theme_color("accent1", None, None), None);
        {
            let _scope = ThemeColorScope::enter(Some(&theme));
            assert_eq!(
                text_theme_color("followedHyperlink", None, None).as_deref(),
                Some("#954F72")
            );
            assert_eq!(
                text_theme_color("accent1", None, None).as_deref(),
                Some("#4472C4")
            );
            // Word's heading 1: accent1 at shade BF.
            assert_eq!(
                text_theme_color("accent1", None, Some("BF")).as_deref(),
                Some("#2F5496")
            );
            assert_eq!(
                text_theme_color("text1", Some("80"), None).as_deref(),
                Some("#7F7F7F")
            );
        }
        assert_eq!(text_theme_color("accent1", None, None), None);
    }

    #[test]
    fn document_color_mapping_uses_physical_targets_and_restores_scope() {
        let mut theme = ThemePart::default();
        theme.colors.insert("dk1".into(), "#000000".into());
        theme.colors.insert("lt1".into(), "#FFFFFF".into());
        theme.colors.insert("accent1".into(), "#4472C4".into());
        theme.colors.insert("accent2".into(), "#ED7D31".into());
        let _outer = ThemeColorScope::enter(Some(&theme));
        let mapping = HashMap::from([
            ("t1".into(), "light1".into()),
            ("bg1".into(), "dark1".into()),
            ("accent1".into(), "accent2".into()),
            ("accent2".into(), "accent1".into()),
            ("hyperlink".into(), "accent1".into()),
            ("followedHyperlink".into(), "accent2".into()),
        ]);
        {
            let _mapped = ThemeColorScope::enter_with_mapping(Some(&theme), &mapping);
            for (slot, expected) in [
                ("text1", "#FFFFFF"),
                ("background1", "#000000"),
                ("dark1", "#000000"),
                ("light1", "#FFFFFF"),
                ("accent1", "#ED7D31"),
                ("accent2", "#4472C4"),
                ("hyperlink", "#4472C4"),
                ("followedHyperlink", "#ED7D31"),
            ] {
                assert_eq!(
                    text_theme_color(slot, None, None).as_deref(),
                    Some(expected)
                );
                assert_eq!(
                    underline_theme_color(slot, None, None).as_deref(),
                    Some(expected)
                );
            }
            assert_eq!(
                text_theme_color("text1", None, Some("00")).as_deref(),
                Some("#000000")
            );
        }
        assert_eq!(
            text_theme_color("text1", None, None).as_deref(),
            Some("#000000")
        );
        assert_eq!(
            text_theme_color("accent1", None, None).as_deref(),
            Some("#4472C4")
        );
    }

    #[test]
    fn text_theme_tint_takes_precedence_over_shade() {
        let mut theme = ThemePart::default();
        theme.colors.insert("dk1".into(), "#000000".into());
        let _scope = ThemeColorScope::enter(Some(&theme));
        for (tint, expected) in [("00", "#FFFFFF"), ("80", "#7F7F7F"), ("FF", "#000000")] {
            assert_eq!(
                text_theme_color("text1", Some(tint), Some("00")).as_deref(),
                Some(expected)
            );
            assert_eq!(
                underline_theme_color("text1", Some(tint), Some("00")).as_deref(),
                Some(expected)
            );
        }
        assert_eq!(
            text_theme_color("text1", None, Some("00")).as_deref(),
            Some("#000000")
        );
    }

    #[test]
    fn mixed_ruby_guide_theme_fonts_resolve_independently() {
        use crate::document::{RubyAnnotation, RubyGuideRun, RunFonts, RunProperties};
        let theme = ThemePart {
            minor: ThemeFonts {
                latin: Some("Aptos".into()),
                ..Default::default()
            },
            major: ThemeFonts {
                latin: Some("Aptos Display".into()),
                ..Default::default()
            },
            ..Default::default()
        };
        let mut props = RunProperties {
            ruby: Some(Box::new(RubyAnnotation {
                guide_runs: ["minorHAnsi", "majorHAnsi"]
                    .into_iter()
                    .map(|token| RubyGuideRun {
                        text: "A".into(),
                        properties: Some(Box::new(RunProperties {
                            fonts: Some(RunFonts {
                                ascii_theme: Some(token.into()),
                                ..Default::default()
                            }),
                            ..Default::default()
                        })),
                    })
                    .collect(),
                ..Default::default()
            })),
            ..Default::default()
        };
        assert!(theme.has_resolvable_font_reference(&props));
        theme.apply_to_run_properties(&mut props);
        let runs = &props.ruby.as_ref().unwrap().guide_runs;
        for (run, expected) in runs.iter().zip(["Aptos", "Aptos Display"]) {
            assert_eq!(
                run.properties
                    .as_ref()
                    .unwrap()
                    .fonts
                    .as_ref()
                    .unwrap()
                    .ascii
                    .as_deref(),
                Some(expected)
            );
        }
        assert!(!theme.has_resolvable_font_reference(&props));
        let resolved = props.clone();
        theme.apply_to_run_properties(&mut props);
        assert_eq!(props, resolved);
    }

    #[test]
    fn ruby_theme_fonts_resolve_without_base_font_references() {
        use crate::document::{RubyAnnotation, RunFonts, RunProperties};
        let theme = ThemePart {
            minor: ThemeFonts {
                latin: Some("Aptos".into()),
                east_asia: Some("MS Mincho".into()),
                complex: Some("Arabic".into()),
                ..ThemeFonts::default()
            },
            ..ThemePart::default()
        };
        let mut props = RunProperties {
            ruby: Some(Box::new(RubyAnnotation {
                fonts: Some(RunFonts {
                    ascii: Some("+mn-lt".into()),
                    h_ansi_theme: Some("minorHAnsi".into()),
                    east_asia_theme: Some("minorEastAsia".into()),
                    complex_theme: Some("minorBidi".into()),
                    ..RunFonts::default()
                }),
                ..RubyAnnotation::default()
            })),
            ..RunProperties::default()
        };
        assert!(theme.has_resolvable_font_reference(&props));
        theme.apply_to_run_properties(&mut props);
        let fonts = props.ruby.as_ref().unwrap().fonts.as_ref().unwrap();
        assert_eq!(fonts.ascii.as_deref(), Some("Aptos"));
        assert_eq!(fonts.h_ansi.as_deref(), Some("Aptos"));
        assert_eq!(fonts.east_asia.as_deref(), Some("MS Mincho"));
        assert_eq!(fonts.complex.as_deref(), Some("Arabic"));
        assert!(props.font_family.is_none());
        assert!(!theme.has_resolvable_font_reference(&props));
        let resolved = props.clone();
        theme.apply_to_run_properties(&mut props);
        assert_eq!(props, resolved);
    }

    #[test]
    fn inherited_theme_faces_resolve_once_without_replacing_explicit_faces() {
        use crate::document::{RunFonts, RunProperties};
        let theme = ThemePart {
            major: ThemeFonts {
                latin: Some("Aptos Display".into()),
                ..ThemeFonts::default()
            },
            minor: ThemeFonts {
                latin: Some("Aptos".into()),
                east_asia: Some("MS Mincho".into()),
                ..ThemeFonts::default()
            },
            ..ThemePart::default()
        };
        assert_eq!(
            theme.resolve_theme_font("  MaJoRhAnSi  "),
            Some("Aptos Display")
        );
        assert_eq!(theme.resolve_theme_font("MiNoReAsTaSiA"), Some("MS Mincho"));
        assert_eq!(theme.resolve_theme_token("  +MN-LT  "), Some("Aptos"));
        assert_eq!(
            theme.resolve_theme_token("\u{2003}+mN-lT\u{2003}"),
            Some("Aptos")
        );
        for face in ["Aptos", "  Aptos  ", "ＭＳ 明朝", "", "+unknown"] {
            assert_eq!(theme.resolve_theme_token(face), None, "{face}");
        }
        assert_eq!(theme.resolve_theme_token("+mn-cs"), None);
        let mut inherited = RunProperties {
            fonts: Some(RunFonts {
                ascii_theme: Some("minorHAnsi".into()),
                h_ansi_theme: Some("minorHAnsi".into()),
                east_asia_theme: Some("minorEastAsia".into()),
                complex_theme: Some("minorBidi".into()),
                ..RunFonts::default()
            }),
            ..RunProperties::default()
        };
        assert!(theme.has_resolvable_font_reference(&inherited));
        theme.apply_to_run_properties(&mut inherited);
        assert_eq!(
            inherited.fonts.as_ref().unwrap().ascii.as_deref(),
            Some("Aptos")
        );
        assert_eq!(
            inherited.fonts.as_ref().unwrap().east_asia.as_deref(),
            Some("MS Mincho")
        );
        assert!(!theme.has_resolvable_font_reference(&inherited));
        let resolved = inherited.clone();
        theme.apply_to_run_properties(&mut inherited);
        assert_eq!(inherited, resolved);
        inherited.fonts.as_mut().unwrap().ascii = Some("Arial".into());
        theme.apply_to_run_properties(&mut inherited);
        assert_eq!(
            inherited.fonts.as_ref().unwrap().ascii.as_deref(),
            Some("Arial")
        );
    }

    #[test]
    fn parses_theme_fonts() {
        let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<a:theme xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" name="Test">
  <a:themeElements>
    <a:fontScheme name="Test">
      <a:majorFont>
        <a:latin typeface="Cambria"/>
        <a:ea typeface=""/>
        <a:cs typeface="Times New Roman"/>
        <a:font script="Jpan" typeface="ＭＳ Ｐゴシック"/>
      </a:majorFont>
      <a:minorFont>
        <a:latin typeface="Calibri"/>
        <a:ea typeface=""/>
        <a:cs typeface="Times New Roman"/>
        <a:font script="Jpan" typeface="ＭＳ Ｐゴシック"/>
      </a:minorFont>
    </a:fontScheme>
  </a:themeElements>
</a:theme>
"#;

        let theme = ThemePart::from_xml(xml).expect("parse theme");
        assert_eq!(theme.major.latin.as_deref(), Some("Cambria"));
        assert_eq!(theme.minor.latin.as_deref(), Some("Calibri"));
        assert_eq!(
            theme.resolve_theme_font("majorEastAsia"),
            Some("ＭＳ Ｐゴシック")
        );
        assert_eq!(theme.resolve_theme_token("+mn-lt"), Some("Calibri"));
        assert_eq!(theme.resolve_theme_token("+mj-ea"), Some("ＭＳ Ｐゴシック"));
    }

    #[test]
    fn resolves_ordered_palette_transforms_only_inside_color_values() {
        let xml = r#"<d:theme xmlns:d="http://schemas.openxmlformats.org/drawingml/2006/main">
          <d:themeElements><d:clrScheme name="Transformed">
            <d:accent1><d:srgbClr val="0000FF"><d:shade val="50000"/><d:tint val="50000"/></d:srgbClr><d:shade val="0"/></d:accent1>
            <d:accent2><d:srgbClr val="0000FF"><d:tint val="50000"/><d:shade val="50000"/></d:srgbClr></d:accent2>
            <d:dk1><d:sysClr val="windowText" lastClr="0000FF"><d:lumMod val="50000"/><d:lumOff val="12500"/></d:sysClr></d:dk1>
            <d:lt1><d:sysClr val="window" lastClr="FAFBFC"/><d:tint val="0"/></d:lt1>
            <d:accent3><d:srgbClr val="123456"><d:shade val="NaN"/><d:tint val="Infinity"/></d:srgbClr></d:accent3>
          </d:clrScheme><d:fmtScheme name="Other"><d:accent1><d:srgbClr val="FFFFFF"><d:shade val="0"/></d:srgbClr></d:accent1></d:fmtScheme></d:themeElements>
        </d:theme>"#;
        let theme = ThemePart::from_xml(xml).expect("parse transformed palette");
        assert_eq!(theme.resolve_theme_color("accent1"), Some("#8080BF"));
        assert_eq!(theme.resolve_theme_color("accent2"), Some("#404080"));
        assert_eq!(theme.resolve_theme_color("dk1"), Some("#0000BF"));
        assert_eq!(theme.resolve_theme_color("lt1"), Some("#FAFBFC"));
        assert_eq!(theme.resolve_theme_color("accent3"), Some("#123456"));
    }

    #[test]
    fn resolves_preset_palette_colors_and_scoped_transforms() {
        for (name, expected) in [
            ("blue", "#0000FF"),
            ("dkBlue", "#00008B"),
            ("darkBlue", "#00008B"),
            ("gray", "#808080"),
            ("grey", "#808080"),
            ("green", "#008000"),
            ("medAquamarine", "#66CDAA"),
            ("mediumAquamarine", "#66CDAA"),
            ("ltGoldenrodYellow", "#FAFAD2"),
            ("lightGoldenrodYellow", "#FAFAD2"),
        ] {
            let xml = format!(
                r#"<d:theme xmlns:d="http://schemas.openxmlformats.org/drawingml/2006/main"><d:themeElements><d:clrScheme><d:accent1><d:prstClr val="{name}"/></d:accent1><d:accent2><d:prstClr val="blue"><d:shade val="50000"/><d:tint val="50000"/></d:prstClr><d:shade val="0"/></d:accent2></d:clrScheme><d:fmtScheme><d:accent1><d:prstClr val="red"/></d:accent1></d:fmtScheme></d:themeElements></d:theme>"#
            );
            let theme = ThemePart::from_xml(&xml).unwrap();
            assert_eq!(
                theme.colors.get("accent1").map(String::as_str),
                Some(expected),
                "{name}"
            );
            assert_eq!(
                theme.colors.get("accent2").map(String::as_str),
                Some("#8080BF")
            );
        }
        for name in ["Blue", "rebeccapurple", "constructor", "__proto__", ""] {
            let xml = format!(
                r#"<a:theme xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"><a:themeElements><a:clrScheme><a:accent1><a:srgbClr val="112233"/><a:prstClr val="{name}"><a:tint val="0"/></a:prstClr><a:shade val="0"/></a:accent1></a:clrScheme></a:themeElements></a:theme>"#
            );
            let theme = ThemePart::from_xml(&xml).unwrap();
            assert_eq!(
                theme.colors.get("accent1").map(String::as_str),
                Some("#112233")
            );
        }
    }

    #[test]
    fn resolves_hsl_palette_colors_and_scoped_transforms() {
        for (hue, expected) in [
            (0, "#FF0000"),
            (2_700_000, "#FFBF00"),
            (3_600_000, "#FFFF00"),
            (7_200_000, "#00FF00"),
            (10_800_000, "#00FFFF"),
            (14_400_000, "#0000FF"),
            (18_000_000, "#FF00FF"),
        ] {
            for (sat, lum) in [("100000", "50000"), ("100.000%", "50.000%")] {
                let xml = format!(
                    r#"<a:theme xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"><a:themeElements><a:clrScheme name="HSL"><a:accent1><a:hslClr hue="{hue}" sat="{sat}" lum="{lum}"/></a:accent1></a:clrScheme></a:themeElements></a:theme>"#
                );
                let theme = ThemePart::from_xml(&xml).unwrap();
                assert_eq!(
                    theme.colors.get("accent1").map(String::as_str),
                    Some(expected)
                );
            }
        }
        let xml = r#"<a:theme xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"><a:themeElements><a:clrScheme name="HSL">
            <a:accent1><a:hslClr hue="14400000" sat="100%" lum="25%"><a:shade val="40000"/><a:tint val="50000"/></a:hslClr><a:shade val="0"/></a:accent1>
            <a:accent2><a:hslClr hue="21599999" sat="0" lum="50000"/></a:accent2>
            <a:accent3><a:hslClr hue="0" sat="100000" lum="0"/></a:accent3>
            <a:accent4><a:hslClr hue="0" sat="100000" lum="100000"/></a:accent4>
            <a:accent5><a:hslClr hue="0" sat="-10000" lum="200000"/></a:accent5>
            <a:accent6><a:hslClr hue="0" sat="50%" lum="50%"/></a:accent6>
        </a:clrScheme><a:fmtScheme><a:hslClr hue="0" sat="100000" lum="50000"/></a:fmtScheme></a:themeElements></a:theme>"#;
        let theme = ThemePart::from_xml(xml).unwrap();
        for (slot, expected) in [
            ("accent1", "#808099"),
            ("accent2", "#808080"),
            ("accent3", "#000000"),
            ("accent4", "#FFFFFF"),
            ("accent5", "#FFFFFF"),
            ("accent6", "#BF4040"),
        ] {
            assert_eq!(
                theme.colors.get(slot).map(String::as_str),
                Some(expected),
                "{slot}"
            );
        }
    }

    #[test]
    fn rejects_malformed_hsl_palette_components() {
        for attrs in [
            r#"hue="0" sat="100000""#,
            r#"sat="100000" lum="50000""#,
            r#"hue="-1" sat="100000" lum="50000""#,
            r#"hue="21600000" sat="100000" lum="50000""#,
            r#"hue="0.0" sat="100000" lum="50000""#,
            r#"hue="0%" sat="100000" lum="50000""#,
            r#"hue="0" sat="NaN" lum="50000""#,
            r#"hue="0" sat="100000" lum="Infinity""#,
            r#"hue="0" sat="1e5" lum="50000""#,
            r#"hue="0" sat="100000.0" lum="50000""#,
            r#"hue="0" sat=".5%" lum="50000""#,
            r#"hue="0" sat="50.%" lum="50000""#,
            r#"hue="0" sat="50%%" lum="50000""#,
            r#"hue="0" sat="2147483648" lum="50000""#,
        ] {
            let xml = format!(
                r#"<a:theme xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"><a:themeElements><a:clrScheme name="HSL"><a:accent1><a:hslClr {attrs}><a:tint val="50000"/></a:hslClr></a:accent1><a:accent2><a:srgbClr val="123456"/></a:accent2></a:clrScheme></a:themeElements></a:theme>"#
            );
            let theme = ThemePart::from_xml(&xml).unwrap();
            assert!(!theme.colors.contains_key("accent1"), "{attrs}");
            assert_eq!(
                theme.colors.get("accent2").map(String::as_str),
                Some("#123456")
            );
        }
    }

    #[test]
    fn resolves_linear_rgb_palette_values_and_scoped_transforms() {
        let xml = r#"<d:theme xmlns:d="http://schemas.openxmlformats.org/drawingml/2006/main"><d:themeElements>
          <d:clrScheme name="Linear">
            <d:dk1><d:scrgbClr r="50000" g="50000" b="50000"/></d:dk1>
            <d:lt1><d:scrgbClr r="50.000%" g="50%" b="50%"/></d:lt1>
            <d:accent1><d:scrgbClr r="0" g="0" b="100000"><d:shade val="40000"/><d:tint val="50000"/></d:scrgbClr><d:shade val="0"/></d:accent1>
            <d:accent2><d:scrgbClr r="-10000" g="200000" b="0"/></d:accent2>
            <d:accent3><d:scrgbClr r="313" g="314" b="0"/></d:accent3>
            <d:accent4><d:scrgbClr r="0%" g="0%" b="100%"><d:lumMod val="50000"/></d:scrgbClr></d:accent4>
          </d:clrScheme><d:fmtScheme><d:dk1><d:scrgbClr r="0" g="0" b="0"/></d:dk1></d:fmtScheme>
        </d:themeElements></d:theme>"#;
        let theme = ThemePart::from_xml(xml).expect("parse linear palette");
        // ISO/IEC 29500's scRGB example equates linear 50% with sRGB BC.
        assert_eq!(theme.resolve_theme_color("dk1"), Some("#BCBCBC"));
        assert_eq!(theme.resolve_theme_color("lt1"), Some("#BCBCBC"));
        assert_eq!(theme.resolve_theme_color("accent1"), Some("#8080B3"));
        assert_eq!(theme.resolve_theme_color("accent2"), Some("#00FF00"));
        assert_eq!(theme.resolve_theme_color("accent3"), Some("#0A0A00"));
        assert_eq!(theme.resolve_theme_color("accent4"), Some("#000080"));
    }

    #[test]
    fn rejects_malformed_linear_rgb_palette_components() {
        for components in [
            r#"r="NaN" g="0" b="0""#,
            r#"r="0" g="Infinity" b="0""#,
            r#"r="0" g="0""#,
            r#"r="" g="0" b="0""#,
            r#"r="50.0" g="0" b="0""#,
            r#"r="5e4" g="0" b="0""#,
            r#"r="50%%" g="0" b="0""#,
            r#"r=".5%" g="0" b="0""#,
            r#"r="50.%" g="0" b="0""#,
            r#"r="2147483648" g="0" b="0""#,
        ] {
            let xml = format!(
                r#"<a:theme xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"><a:themeElements><a:clrScheme><a:accent1><a:scrgbClr {components}><a:tint val="0"/></a:scrgbClr></a:accent1><a:accent2><a:srgbClr val="123456"/></a:accent2></a:clrScheme></a:themeElements></a:theme>"#
            );
            let theme = ThemePart::from_xml(&xml).expect("parse malformed linear palette");
            assert_eq!(theme.resolve_theme_color("accent1"), None, "{components}");
            assert_eq!(theme.resolve_theme_color("accent2"), Some("#123456"));
        }
    }

    #[test]
    fn parses_theme_color_scheme_slots() {
        let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<a:theme xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" name="Colors">
  <a:themeElements>
    <a:clrScheme name="Custom">
      <a:dk1><a:sysClr val="windowText" lastClr="102030"/></a:dk1>
      <a:lt1><a:sysClr val="window" lastClr="FAFBFC"/></a:lt1>
      <a:accent1><a:srgbClr val="4472C4"/></a:accent1>
      <a:accent2><a:srgbClr val="ED7D31"/></a:accent2>
      <a:hlink><a:srgbClr val="0563C1"/></a:hlink>
    </a:clrScheme>
  </a:themeElements>
</a:theme>
"#;

        let theme = ThemePart::from_xml(xml).expect("parse color scheme");
        assert_eq!(theme.resolve_theme_color("accent1"), Some("#4472C4"));
        assert_eq!(theme.resolve_theme_color("ACCENT2"), Some("#ED7D31"));
        // System colours use their stable lastClr fallback outside Word's host
        // OS theme, matching how Office preserves a portable display colour.
        assert_eq!(theme.resolve_theme_color("dk1"), Some("#102030"));
        assert_eq!(theme.resolve_theme_color("lt1"), Some("#FAFBFC"));
        assert_eq!(theme.resolve_theme_color("hlink"), Some("#0563C1"));
    }
}
