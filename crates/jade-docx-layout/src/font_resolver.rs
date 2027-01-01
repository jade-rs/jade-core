use crate::key_hasher::CacheKeyHasher;
use crate::{line_wrap::ScriptCategory, units::points_to_px};
use jade_docx_reader::document::{FontHint, RunProperties};
use rustc_hash::FxHashMap;
use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::hash::{Hash, Hasher};
use std::rc::Rc;

const FONT_FAMILY_CACHE_CAPACITY: usize = 256;
const RUN_STYLE_CACHE_CAPACITY: usize = 256;

thread_local! {
    static RESOLVED_FONT_FAMILIES_CACHE: RefCell<FxHashMap<u64, Rc<ResolvedFontFamilies>>> =
        RefCell::new(FxHashMap::default());
    static RESOLVED_RUN_STYLE_CACHE: RefCell<FxHashMap<u64, Rc<ResolvedRunStyle>>> =
        RefCell::new(FxHashMap::default());
    /// `word/fontTable.xml` substitutes for the current document, keyed by
    /// the normalized (lowercased, trimmed) family name.
    static DOCUMENT_FONT_ALT_NAMES: RefCell<FxHashMap<String, Vec<String>>> =
        RefCell::new(FxHashMap::default());
    static DOCUMENT_FONT_FALLBACK_NAMES: RefCell<FxHashMap<String, Vec<String>>> =
        RefCell::new(FxHashMap::default());
    static HOST_FONT_FAMILIES: RefCell<Option<HashSet<String>>> = const { RefCell::new(None) };
    /// Families the host registered as stand-ins for Word fonts; see
    /// [`set_host_font_fallbacks`].
    static HOST_FONT_FALLBACKS: RefCell<Vec<HostFontFallback>> =
        const { RefCell::new(Vec::new()) };
    /// See [`set_host_face_line_boxes`].
    static HOST_FACE_LINE_BOXES: RefCell<Rc<FaceLineBoxes>> = RefCell::default();
    /// See [`set_document_opentype_features_enabled`].
    static DOCUMENT_OPENTYPE_FEATURES: Cell<bool> = const { Cell::new(true) };
    static DOCUMENT_LATIN_USES_EAST_ASIA: Cell<bool> = const { Cell::new(false) };
    static FONT_ENVIRONMENT_VERSION: Cell<u64> = const { Cell::new(0) };
}

/// Changes when a configured font lookup input changes on this thread.
pub fn font_environment_version() -> u64 {
    FONT_ENVIRONMENT_VERSION.with(Cell::get)
}

fn bump_font_environment_version() {
    FONT_ENVIRONMENT_VERSION.with(|version| version.set(version.get().wrapping_add(1)));
}

/// Whether Word applies Word 2010 typography (`w14:ligatures`, `w14:numForm`,
/// `w14:numSpacing`, `w14:stylisticSets`, `w14:cntxtAlts`) in a document of
/// `compatibility_mode`: only in Word 2010 layout (14) or later. A document in
/// Word 2007 (12) or Word 2003 (11) compatibility mode has the フォント
/// dialog's OpenType features greyed out and its text set without them, as
/// Word 2007 would. An unknown mode keeps them.
pub fn word_opentype_features_apply(compatibility_mode: Option<u32>) -> bool {
    compatibility_mode.is_none_or(|mode| mode >= 14)
}

/// Windows Word 16.0.19127.20936 honors enableOpenTypeFeatures even in a
/// version-12 document. Without that override its default starts at mode 15.
/// Keep the measured Mac mode policy independent of the Windows switch.
pub fn word_document_opentype_features_apply(
    compatibility_mode: Option<u32>,
    compat: &jade_docx_reader::settings::CompatOptions,
) -> bool {
    if crate::line_metrics::word_layout_platform()
        == crate::line_metrics::WordLayoutPlatform::Windows
    {
        if compat.setting("enableOpenTypeFeatures").is_some() {
            compat.setting_on("enableOpenTypeFeatures")
        } else {
            compatibility_mode.is_none_or(|mode| mode >= 15)
        }
    } else {
        word_opentype_features_apply(compatibility_mode)
    }
}

/// Installs whether the current document applies OpenType typography
/// ([`word_opentype_features_apply`]) for this thread's font resolution.
/// Returns whether it changed; the resolver's caches are then cleared, and a
/// caller that caches resolved styles itself must clear its own.
pub fn set_document_opentype_features_enabled(enabled: bool) -> bool {
    if DOCUMENT_OPENTYPE_FEATURES.with(Cell::get) == enabled {
        return false;
    }
    DOCUMENT_OPENTYPE_FEATURES.with(|flag| flag.set(enabled));
    bump_font_environment_version();
    RESOLVED_RUN_STYLE_CACHE.with(|cache| cache.borrow_mut().clear());
    true
}

/// See [`set_document_opentype_features_enabled`].
pub fn document_opentype_features_enabled() -> bool {
    DOCUMENT_OPENTYPE_FEATURES.with(Cell::get)
}

/// Windows Word selects the East Asian font for Western text when the
/// document's primary default language is East Asian. Changing the run's
/// language alone does not switch it back to the ASCII or hAnsi font.
pub fn set_document_latin_uses_east_asia(enabled: bool) -> bool {
    if DOCUMENT_LATIN_USES_EAST_ASIA.replace(enabled) == enabled {
        return false;
    }
    RESOLVED_FONT_FAMILIES_CACHE.with(|cache| cache.borrow_mut().clear());
    RESOLVED_RUN_STYLE_CACHE.with(|cache| cache.borrow_mut().clear());
    bump_font_environment_version();
    true
}

/// Faces a host registered under its own family name to stand in for Word
/// fonts it cannot supply, such as the browser SDK's bundled metric-compatible
/// Yu Mincho substitute.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HostFontFallback {
    /// CSS family the host registered the substitute faces under.
    pub family: String,
    /// Word font names the family stands in for, e.g. `游明朝` / `Yu Mincho`.
    pub substitutes: Vec<String>,
}

/// Installs this thread's host font fallbacks. A run that asks for one of a
/// fallback's `substitutes` gets the fallback family right after the last of
/// those names in its stack: an installed copy of the Word font still wins,
/// and the fallback outranks the platform look-alikes after it (macOS's
/// YuMincho, Hiragino, Noto).
/// Runs asking for other fonts are unaffected even when their alias stack
/// mentions a substituted name. Resolver caches are cleared on change.
pub fn set_host_font_fallbacks<I>(fallbacks: I)
where
    I: IntoIterator<Item = HostFontFallback>,
{
    let normalized: Vec<HostFontFallback> = fallbacks
        .into_iter()
        .filter_map(|fallback| {
            let family = fallback.family.trim().to_string();
            let substitutes: Vec<String> = fallback
                .substitutes
                .iter()
                .map(|name| normalize_font_identifier(name))
                .filter(|name| !name.is_empty())
                .collect();
            (!family.is_empty() && !substitutes.is_empty()).then_some(HostFontFallback {
                family,
                substitutes,
            })
        })
        .collect();
    HOST_FONT_FALLBACKS.with(|registry| {
        let mut registry = registry.borrow_mut();
        if *registry == normalized {
            return;
        }
        *registry = normalized;
        bump_font_environment_version();
        RESOLVED_FONT_FAMILIES_CACHE.with(|cache| cache.borrow_mut().clear());
        RESOLVED_RUN_STYLE_CACHE.with(|cache| cache.borrow_mut().clear());
    });
}

/// Installs the current document's `w:altName` substitution map (from
/// `word/fontTable.xml`) for this thread's font resolution. Call with an
/// empty iterator when the document has no font table so a previously loaded
/// document's substitutes cannot leak. Resolver caches are cleared because
/// the same run properties now resolve to different stacks.
pub fn set_document_font_alt_names<I>(alt_names: I)
where
    I: IntoIterator<Item = (String, Vec<String>)>,
{
    set_document_font_substitutions(alt_names, std::iter::empty());
}

fn normalized_font_substitutions<I>(names: I) -> FxHashMap<String, Vec<String>>
where
    I: IntoIterator<Item = (String, Vec<String>)>,
{
    names
        .into_iter()
        .filter_map(|(name, substitutes)| {
            let key = name.trim().to_ascii_lowercase();
            let substitutes: Vec<String> = substitutes
                .into_iter()
                .map(|value| value.trim().to_string())
                .filter(|value| !value.is_empty())
                .collect();
            (!key.is_empty() && !substitutes.is_empty()).then_some((key, substitutes))
        })
        .collect()
}

pub fn set_document_font_substitutions<I, J>(alt_names: I, fallback_names: J)
where
    I: IntoIterator<Item = (String, Vec<String>)>,
    J: IntoIterator<Item = (String, Vec<String>)>,
{
    let normalized = normalized_font_substitutions(alt_names);
    let fallbacks = normalized_font_substitutions(fallback_names);
    let explicit_changed = DOCUMENT_FONT_ALT_NAMES.with(|registry| {
        let mut registry = registry.borrow_mut();
        if *registry == normalized {
            return false;
        }
        *registry = normalized;
        true
    });
    let fallback_changed = DOCUMENT_FONT_FALLBACK_NAMES.with(|registry| {
        let mut registry = registry.borrow_mut();
        if *registry == fallbacks {
            return false;
        }
        *registry = fallbacks;
        true
    });
    if explicit_changed || fallback_changed {
        bump_font_environment_version();
        RESOLVED_FONT_FAMILIES_CACHE.with(|cache| cache.borrow_mut().clear());
        RESOLVED_RUN_STYLE_CACHE.with(|cache| cache.borrow_mut().clear());
    }
}

/// Synchronizes both substitution maps when a document becomes active.
pub fn set_document_font_table(table: Option<&jade_docx_reader::FontTablePart>) {
    let declared = table
        .map(|table| {
            table
                .alt_names()
                .map(|(name, alt)| (name.to_string(), vec![alt.to_string()]))
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    let windows = crate::line_metrics::word_layout_platform()
        == crate::line_metrics::WordLayoutPlatform::Windows;
    let pair = |(name, face): (&str, &str)| (name.to_string(), vec![face.to_string()]);
    let fallbacks: Vec<_> = match table {
        Some(table) if windows => table.windows_fallback_names().map(pair).collect(),
        _ => Vec::new(),
    };
    set_document_font_substitutions(declared, fallbacks);
}

fn document_font_alt_names(name: &str) -> Vec<String> {
    let key = name.trim().to_ascii_lowercase();
    DOCUMENT_FONT_ALT_NAMES
        .with(|registry| registry.borrow().get(&key).cloned().unwrap_or_default())
}

pub fn set_host_font_families(families: Option<Vec<String>>) {
    let normalized = families.map(|families| {
        families
            .into_iter()
            .map(|name| normalize_font_identifier(&name))
            .collect::<HashSet<_>>()
    });
    let changed = HOST_FONT_FAMILIES.with(|registry| {
        let mut registry = registry.borrow_mut();
        if *registry == normalized {
            return false;
        }
        *registry = normalized;
        true
    });
    if changed {
        bump_font_environment_version();
        RESOLVED_FONT_FAMILIES_CACHE.with(|cache| cache.borrow_mut().clear());
        RESOLVED_RUN_STYLE_CACHE.with(|cache| cache.borrow_mut().clear());
    }
}

/// The `hhea` line box of one face, in em. Word for Mac sets the line gap above
/// the glyphs, so `ascent` includes it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FaceLineBox {
    pub weight: u16,
    pub italic: bool,
    pub ascent: f32,
    pub descent: f32,
}

/// Line boxes of a host's faces, by lowercased family name.
pub type FaceLineBoxes = FxHashMap<String, Vec<FaceLineBox>>;

/// Installs the line boxes of the faces the host has loaded. Word for Mac sizes
/// a line from the face itself, so these serve the families that
/// [`crate::line_metrics`] has no measured box for.
pub fn set_host_face_line_boxes(boxes: Rc<FaceLineBoxes>) {
    let changed = HOST_FACE_LINE_BOXES.with(|registry| {
        let mut registry = registry.borrow_mut();
        let changed = !Rc::ptr_eq(&registry, &boxes) && *registry != boxes;
        *registry = boxes;
        changed
    });
    if changed {
        bump_font_environment_version();
        RESOLVED_FONT_FAMILIES_CACHE.with(|cache| cache.borrow_mut().clear());
        RESOLVED_RUN_STYLE_CACHE.with(|cache| cache.borrow_mut().clear());
    }
}

/// Whether `key` is one of CSS's generic names. The host answers to them; Word
/// does not.
fn is_css_generic_family(key: &str) -> bool {
    matches!(key, "serif" | "sans-serif" | "monospace")
}

/// The host's line box for `family`, from the face its shaping measurer picks:
/// the nearest weight, with a matching slant worth 100.
pub(crate) fn host_face_line_box(family: &str, bold: bool, italic: bool) -> Option<FaceLineBox> {
    HOST_FACE_LINE_BOXES.with(|registry| {
        let registry = registry.borrow();
        if registry.is_empty() {
            return None;
        }
        let key = normalize_font_identifier(family);
        if is_css_generic_family(&key) {
            return None;
        }
        let faces = registry.get(&key)?;
        let weight = if bold { 700 } else { 400 };
        faces
            .iter()
            .min_by_key(|face| {
                i32::from(face.weight.abs_diff(weight)) - 100 * i32::from(face.italic == italic)
            })
            .copied()
    })
}

/// Fallback CSS font stack for Latin script.
pub const DEFAULT_LATIN_FONT_STACK: &str = "'Times New Roman', serif";
/// Fallback CSS font stack optimized for East Asian glyphs.
pub const DEFAULT_EAST_ASIA_FONT_STACK: &str = "'MS Mincho', 'Yu Mincho', 'Hiragino Mincho ProN', 'Hiragino Mincho Pro', 'Noto Serif CJK JP', serif";
// Windows Word also uses these implicit faces when the requested Latin face
// lacks Simplified Chinese or Hangul glyphs. Keep the Mac family list intact.
// In a Japanese run Word draws enclosed Hangul in Noto Sans JP before
// falling through to the Korean family for uncovered syllables.
const WINDOWS_EAST_ASIA_FONT_STACK: &str = "'MS Mincho', SimSun, 'Noto Sans JP', 'Malgun Gothic', 'Yu Mincho', 'Hiragino Mincho ProN', 'Hiragino Mincho Pro', 'Noto Serif CJK JP', serif";
/// Capture fallback stack for complex scripts with limited document hints.
pub const DEFAULT_COMPLEX_FONT_STACK: &str = "'Times New Roman', serif";

/// Resolved font stacks for each script family, deduped and normalized.
/// Word distinguishes ASCII (w:ascii) and HAnsi (w:hAnsi) even within Latin.
/// We keep both stacks so rendering can follow Word's per-codepoint choice.
#[derive(Clone, Debug)]
pub struct ResolvedFontFamilies {
    latin_ascii: String,
    latin_hansi: String,
    east_asia: String,
    complex: String,
}

/// CSS font descriptors, including computed font-size and style prefix.
#[derive(Clone, Debug)]
pub struct FontDescriptorSet {
    latin_ascii: Rc<str>,
    latin_hansi: Rc<str>,
    east_asia: Rc<str>,
    complex: Rc<str>,
}

impl FontDescriptorSet {
    pub fn for_script(&self, script: ScriptCategory) -> &str {
        match script {
            ScriptCategory::Latin => &self.latin_ascii,
            ScriptCategory::EastAsia => &self.east_asia,
            ScriptCategory::Complex => &self.complex,
        }
    }

    pub fn latin_ascii(&self) -> &str {
        &self.latin_ascii
    }

    pub fn latin_hansi(&self) -> &str {
        &self.latin_hansi
    }

    pub fn for_script_rc(&self, script: ScriptCategory) -> Rc<str> {
        match script {
            ScriptCategory::Latin => Rc::clone(&self.latin_ascii),
            ScriptCategory::EastAsia => Rc::clone(&self.east_asia),
            ScriptCategory::Complex => Rc::clone(&self.complex),
        }
    }

    pub fn latin_ascii_rc(&self) -> Rc<str> {
        Rc::clone(&self.latin_ascii)
    }

    pub fn latin_hansi_rc(&self) -> Rc<str> {
        Rc::clone(&self.latin_hansi)
    }

    pub fn descriptor_for_grapheme(
        &self,
        grapheme: &str,
        script: ScriptCategory,
        hint: Option<&FontHint>,
    ) -> &str {
        match apply_hint_to_script(script, hint, grapheme) {
            ScriptCategory::Latin => {
                if grapheme.is_ascii() {
                    self.latin_ascii()
                } else {
                    self.latin_hansi()
                }
            }
            ScriptCategory::EastAsia => self.for_script(ScriptCategory::EastAsia),
            ScriptCategory::Complex => self.for_script(ScriptCategory::Complex),
        }
    }
}

impl ResolvedFontFamilies {
    pub fn for_script(&self, script: ScriptCategory) -> &str {
        match script {
            ScriptCategory::Latin => &self.latin_ascii,
            ScriptCategory::EastAsia => &self.east_asia,
            ScriptCategory::Complex => &self.complex,
        }
    }

    pub fn latin_ascii_stack(&self) -> &str {
        &self.latin_ascii
    }

    pub fn latin_hansi_stack(&self) -> &str {
        &self.latin_hansi
    }

    pub fn latin_stack(&self) -> &str {
        &self.latin_ascii
    }

    pub fn east_asia_stack(&self) -> &str {
        &self.east_asia
    }

    pub fn complex_stack(&self) -> &str {
        &self.complex
    }

    pub fn to_descriptor_set(&self, style_prefix: &str, font_size_pt: f32) -> FontDescriptorSet {
        self.to_descriptor_set_with_sizes(style_prefix, font_size_pt, font_size_pt)
    }

    /// Builds the per-script descriptors with a separate complex-script size:
    /// `w:szCs` sizes complex-script glyphs independently of `w:sz`.
    pub fn to_descriptor_set_with_sizes(
        &self,
        style_prefix: &str,
        font_size_pt: f32,
        complex_font_size_pt: f32,
    ) -> FontDescriptorSet {
        self.to_descriptor_set_with_styles(
            style_prefix,
            style_prefix,
            font_size_pt,
            complex_font_size_pt,
        )
    }

    /// Builds the per-script descriptors with the complex-script face styled
    /// on its own: `w:bCs`/`w:iCs` bold and italicize only complex-script
    /// glyphs, `w:b`/`w:i` the others (ECMA-376 Part 1 §17.3.2.2, §17.3.2.6).
    pub fn to_descriptor_set_with_styles(
        &self,
        style_prefix: &str,
        complex_style_prefix: &str,
        font_size_pt: f32,
        complex_font_size_pt: f32,
    ) -> FontDescriptorSet {
        FontDescriptorSet {
            latin_ascii: Rc::from(format!(
                "{}{:0.2}pt {}",
                style_prefix, font_size_pt, self.latin_ascii
            )),
            latin_hansi: Rc::from(format!(
                "{}{:0.2}pt {}",
                style_prefix, font_size_pt, self.latin_hansi
            )),
            east_asia: Rc::from(format!(
                "{}{:0.2}pt {}",
                style_prefix, font_size_pt, self.east_asia
            )),
            complex: Rc::from(format!(
                "{}{:0.2}pt {}",
                complex_style_prefix, complex_font_size_pt, self.complex
            )),
        }
    }
}

/// Word for Windows resolves a Latin-only East Asian document default
/// to Yu Mincho. A character or paragraph style naming the very same
/// face takes the ordinary explicit-font fallback path. Use the original
/// declarations because loading may already have filled in missing slots.
/// This only changes the copy used for layout.
pub fn apply_windows_default_east_asia(
    styles: &jade_docx_reader::styles::StylesPart,
    paragraph_style: Option<&str>,
    direct: Option<&RunProperties>,
    effective: &mut RunProperties,
) {
    use crate::line_metrics::{word_layout_platform, WordLayoutPlatform};
    if word_layout_platform() != WordLayoutPlatform::Windows {
        return;
    }
    let Some(fonts) = effective.fonts.as_mut() else {
        return;
    };
    let Some(family) = fonts.east_asia.as_deref() else {
        return;
    };
    if fonts.east_asia_theme.is_some()
        || !matches!(
            family,
            "Times New Roman" | "Arial" | "Calibri" | "Arial Unicode MS"
        )
        || styles
            .doc_default_run_properties()
            .and_then(|p| p.fonts.as_ref()?.east_asia.as_deref())
            != Some(family)
    {
        return;
    }
    let declares = |fonts: &jade_docx_reader::document::RunFonts| {
        fonts.east_asia.is_some() || fonts.east_asia_theme.is_some()
    };
    if direct.is_some_and(|p| {
        if p.direct_font_properties.known {
            p.direct_font_properties
                .fonts
                .as_ref()
                .is_some_and(declares)
        } else {
            p.authored_east_asia_font_name
                .unwrap_or_else(|| p.fonts.as_ref().is_some_and(declares))
        }
    }) {
        return;
    }
    let style_declares = |p: RunProperties| p.fonts.as_ref().is_some_and(declares);
    if paragraph_style
        .or_else(|| styles.default_paragraph_style_id())
        .and_then(|id| styles.resolve_run_properties(id))
        .is_some_and(style_declares)
        || direct
            .and_then(|p| p.style.as_deref())
            .and_then(|id| styles.resolve_character_run_properties(id))
            .is_some_and(style_declares)
    {
        return;
    }
    fonts.east_asia = Some("Yu Mincho".into());
}

fn windows_latin_east_asia_fallback_face(name: &str) -> bool {
    ["Arial", "Calibri"]
        .iter()
        .any(|face| name.trim().eq_ignore_ascii_case(face))
}

// Original Windows Word alias controls use MS Mincho for Japanese in
// these requests. Authored alternate names retain their existing priority,
// and Mac keeps every authored family name.
fn windows_ms_font_alias_for_east_asia(name: &str) -> bool {
    let name = name.trim();
    matches!(name, "Mincho" | "MS-Mincho" | "MS-Gothic") && document_font_alt_names(name).is_empty()
}

/// A glyphless rule reserves its authored East Asian face, even when actual
/// Japanese glyphs in that face need Windows Word's MS Mincho fallback.
/// Preserve every Mac descriptor and every other named-face policy.
pub fn neutral_rule_east_asia_descriptor<'a>(
    resolved: &'a ResolvedRunStyle,
    properties: Option<&RunProperties>,
) -> std::borrow::Cow<'a, str> {
    let descriptor = &*resolved.font_descriptor_east_asia;
    if crate::line_metrics::word_layout_platform()
        == crate::line_metrics::WordLayoutPlatform::Windows
    {
        let named = properties.and_then(|p| {
            p.fonts
                .as_ref()
                .and_then(|fonts| {
                    fonts
                        .preferred_east_asia()
                        .or(fonts.ascii.as_deref())
                        .or(fonts.h_ansi.as_deref())
                })
                .or(p.font_family.as_deref())
        });
        if let Some(family) = named.and_then(|name| {
            ["Arial", "Calibri", "Century"]
                .into_iter()
                .find(|family| name.trim().eq_ignore_ascii_case(family))
        }) {
            // Only undo a primary fallback, not a later entry in a
            // Chinese or Korean stack that kept the authored face.
            if crate::line_metrics::split_font_descriptor(descriptor)
                .is_some_and(|(_, face)| face == "'MS Mincho'")
            {
                return std::borrow::Cow::Owned(descriptor.replacen("'MS Mincho'", family, 1));
            }
        }
    }
    std::borrow::Cow::Borrowed(descriptor)
}

fn format_font_name(name: &str) -> String {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    if trimmed.contains('"') || trimmed.contains('\'') {
        trimmed.to_string()
    } else if trimmed.contains(',') || trimmed.contains(' ') {
        // Quote comma-containing names too: emitting a bare comma inside
        // one entry would corrupt the generated CSS font list.
        format!("'{}'", trimmed)
    } else {
        trimmed.to_string()
    }
}

fn normalize_font_identifier(name: &str) -> String {
    name.trim()
        .trim_matches('\'')
        .trim_matches('"')
        .trim()
        .to_ascii_lowercase()
}

/// Places each host fallback for one of `requested` right after the last of
/// its substituted names already in `parts`.
fn insert_host_font_fallbacks(
    parts: &mut Vec<String>,
    seen: &mut HashSet<String>,
    requested: &[String],
) {
    HOST_FONT_FALLBACKS.with(|registry| {
        for fallback in registry.borrow().iter() {
            if !requested
                .iter()
                .any(|name| fallback.substitutes.contains(name))
            {
                continue;
            }
            if !seen.insert(normalize_font_identifier(&fallback.family)) {
                continue;
            }
            let position = parts
                .iter()
                .rposition(|part| {
                    fallback
                        .substitutes
                        .contains(&normalize_font_identifier(part))
                })
                .map_or(parts.len(), |index| index + 1);
            parts.insert(position, format_font_name(&fallback.family));
        }
    });
}

/// Normalizes font lists by quoting multi-word names and deduplicating aliases.
fn normalize_font_stack(value: Option<&str>, fallback: &str) -> String {
    normalize_font_stack_for_script(value, fallback, false)
}

fn normalize_font_stack_for_script(value: Option<&str>, fallback: &str, latin: bool) -> String {
    let mut parts: Vec<String> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();

    let mut push_name = |raw: &str| {
        let formatted = format_font_name(raw);
        if formatted.is_empty() {
            return;
        }
        let key = normalize_font_identifier(&formatted);
        if seen.insert(key) {
            parts.push(formatted);
        }
    };

    if let Some(candidate) = value
        .map(|v| v.trim())
        .filter(|v| !v.is_empty() && !v.starts_with('+'))
    {
        push_name(candidate);
        // The document's own `w:altName` substitutes outrank the built-in
        // alias table: they are what Word on the authoring machine actually
        // fell back to.
        let alt_names = document_font_alt_names(candidate);
        for alt in &alt_names {
            push_name(alt);
        }
        for alias in font_aliases(candidate) {
            push_name(alias);
        }
        if latin
            && crate::line_metrics::word_layout_platform()
                == crate::line_metrics::WordLayoutPlatform::Windows
        {
            let key = candidate.trim().to_ascii_lowercase();
            let fallbacks = DOCUMENT_FONT_FALLBACK_NAMES
                .with(|registry| registry.borrow().get(&key).cloned().unwrap_or_default());
            for fallback in fallbacks {
                push_name(&fallback);
            }
        }
        let requested: Vec<String> = std::iter::once(candidate)
            .chain(alt_names.iter().map(String::as_str))
            .map(normalize_font_identifier)
            .collect();
        insert_host_font_fallbacks(&mut parts, &mut seen, &requested);
    }

    if !fallback.trim().is_empty() {
        let fallback_key = normalize_font_identifier(fallback);
        if seen.insert(fallback_key) {
            parts.push(fallback.to_string());
        }
    }

    if latin
        && crate::line_metrics::word_layout_platform()
            == crate::line_metrics::WordLayoutPlatform::Windows
    {
        if let Some(candidate) = value {
            let key = normalize_font_identifier(candidate);
            let has_document_fallback =
                DOCUMENT_FONT_FALLBACK_NAMES.with(|registry| registry.borrow().contains_key(&key));
            if has_document_fallback {
                HOST_FONT_FAMILIES.with(|registry| {
                    let registered = registry.borrow();
                    let Some(registered) = registered.as_ref() else {
                        return;
                    };
                    let compatible = HOST_FONT_FALLBACKS.with(|fallbacks| {
                        fallbacks.borrow().iter().any(|fallback| {
                            fallback.substitutes.contains(&key)
                                && registered.contains(&normalize_font_identifier(&fallback.family))
                        })
                    });
                    if !compatible {
                        if let Some(first) = parts.iter().position(|part| {
                            let id = normalize_font_identifier(part);
                            // The host can resolve CSS generics, but Word
                            // uses the font table's actual alternate face
                            // to size and paint a run named sans-serif.
                            !matches!(id.as_str(), "serif" | "sans-serif" | "monospace")
                                && registered.contains(&id)
                        }) {
                            // Both Word metrics and painting must start at the
                            // actual available family, not an absent request.
                            parts.drain(..first);
                        }
                    }
                });
            }
        }
    }
    parts.join(", ")
}

fn hash_font_hint(hint: Option<&FontHint>, hasher: &mut CacheKeyHasher) {
    let tag = match hint {
        Some(FontHint::EastAsia) => 1_u8,
        Some(FontHint::Complex) => 2_u8,
        Some(FontHint::Default) => 3_u8,
        None => 0_u8,
    };
    tag.hash(hasher);
}

fn hash_run_properties(properties: Option<&RunProperties>, hasher: &mut CacheKeyHasher) {
    // A nonzero domain tag also preserves leading absent fields in FxHasher.
    // Windows' old zero tag let font_family=Courier New collide with a
    // complex-only Courier New request after the leading None fields.
    // Mac retains its existing nonzero tag and exact cache-key encoding.
    let platform_tag = if crate::line_metrics::word_layout_platform()
        == crate::line_metrics::WordLayoutPlatform::Mac
    {
        1_u8
    } else {
        2_u8
    };
    platform_tag.hash(hasher);
    if let Some(props) = properties {
        props.style.hash(hasher);
        props.bold.hash(hasher);
        props.italic.hash(hasher);
        props.underline.hash(hasher);
        props.strike.hash(hasher);
        props.baseline.hash(hasher);
        props.char_spacing.map(f32::to_bits).hash(hasher);
        props.snap_to_grid.hash(hasher);
        props.kerning.map(f32::to_bits).hash(hasher);
        props.text_scale.map(f32::to_bits).hash(hasher);
        props
            .fit_text
            .as_ref()
            .map(|fit| (fit.val, fit.id))
            .hash(hasher);
        props.font_size.map(f32::to_bits).hash(hasher);
        props.font_size_complex.map(f32::to_bits).hash(hasher);
        if props.small_caps_reduced {
            // Ordinary style keys stay unchanged.
            0x534d_414c_4c43_4150_u64.hash(hasher);
        }
        props.bold_complex.hash(hasher);
        props.italic_complex.hash(hasher);
        props.font_family.hash(hasher);
        props.language.hash(hasher);
        props.east_asia_language.hash(hasher);
        props.color.hash(hasher);
        opentype_features_token(props, false).hash(hasher);
        if let Some(fonts) = props.fonts.as_ref() {
            fonts.ascii.hash(hasher);
            fonts.h_ansi.hash(hasher);
            fonts.east_asia.hash(hasher);
            fonts.complex.hash(hasher);
            // Theme keys participate so two runs differing only by
            // `asciiTheme` cannot collide once theme-aware resolution lands.
            fonts.ascii_theme.hash(hasher);
            fonts.h_ansi_theme.hash(hasher);
            fonts.east_asia_theme.hash(hasher);
            fonts.complex_theme.hash(hasher);
            hash_font_hint(fonts.hint.as_ref(), hasher);
        } else {
            0_u8.hash(hasher);
        }
    } else {
        0_u8.hash(hasher);
    }
}

fn compute_font_families_cache_key(properties: Option<&RunProperties>) -> u64 {
    let mut hasher = CacheKeyHasher::default();
    hash_run_properties(properties, &mut hasher);
    hasher.finish()
}

fn compute_run_style_cache_key(
    properties: Option<&RunProperties>,
    doc_grid_char_spacing_px: Option<f64>,
) -> u64 {
    let mut hasher = CacheKeyHasher::default();
    hash_run_properties(properties, &mut hasher);
    doc_grid_char_spacing_px.map(f64::to_bits).hash(&mut hasher);
    hasher.finish()
}

fn cache_insert_bounded<T: Clone>(
    cache: &mut FxHashMap<u64, T>,
    capacity: usize,
    key: u64,
    value: T,
) {
    if cache.len() >= capacity {
        if let Some(evict_key) = cache.keys().next().copied() {
            cache.remove(&evict_key);
        }
    }
    cache.insert(key, value);
}

/// Returns known aliases for Japanese font names to provide fallbacks.
fn font_aliases(name: &str) -> &'static [&'static str] {
    let trimmed = name.trim();
    match trimmed {
        // Word for Mac 16.113 draws `Mincho`, the face's old name, in MS Mincho.
        "ＭＳ 明朝" | "MS 明朝" | "MS Mincho" | "ＭＳ明朝" | "ＭＳ Ｐ明朝" | "MS P明朝"
        | "ＭＳＰ明朝" | "MS PMincho" | "Mincho" => &[
            "MS Mincho",
            "MS PMincho",
            "Hiragino Mincho ProN W3",
            "Hiragino Mincho ProN W6",
            "Hiragino Mincho Pro W3",
            "Hiragino Mincho Pro W6",
            "Hiragino Mincho ProN",
            "Hiragino Mincho Pro",
            "Yu Mincho",
            "YuMincho",
            // IPA Mincho keeps MS Mincho's fixed half-width Latin and digits;
            // Noto Serif CJK's proportional digits widen every number.
            "IPAMincho",
            "Noto Serif CJK JP",
        ],
        "游明朝" | "Yu Mincho" | "YuMincho" => &[
            "Yu Mincho",
            "YuMincho",
            "Hiragino Mincho ProN W3",
            "Hiragino Mincho ProN W6",
            "Hiragino Mincho Pro W3",
            "Hiragino Mincho Pro W6",
            "Hiragino Mincho ProN",
            "Hiragino Mincho Pro",
            "MS Mincho",
            "Noto Serif CJK JP",
        ],
        "ＭＳ ゴシック"
        | "MS ゴシック"
        | "MS Gothic"
        | "ＭＳゴシック"
        | "ＭＳ Ｐゴシック"
        | "MS P Gothic"
        | "ＭＳＰゴシック"
        | "MS PGothic" => &[
            "MS Gothic",
            "MS PGothic",
            "Hiragino Sans W3",
            "Hiragino Sans W6",
            "Hiragino Kaku Gothic ProN W3",
            "Hiragino Kaku Gothic ProN W6",
            "Hiragino Sans",
            "Hiragino Kaku Gothic ProN",
            "Yu Gothic",
            "YuGothic",
            "Meiryo",
            // IPA Gothic keeps MS Gothic's fixed half-width Latin and digits.
            "IPAGothic",
            "Noto Sans CJK JP",
        ],
        "メイリオ" | "Meiryo" | "Meiryo UI" | "MS UI Gothic" => &[
            "Meiryo",
            "Hiragino Sans W3",
            "Hiragino Sans W6",
            "Hiragino Kaku Gothic ProN W3",
            "Hiragino Kaku Gothic ProN W6",
            "Hiragino Sans",
            "Hiragino Kaku Gothic ProN",
            "Yu Gothic",
            "YuGothic",
            "Noto Sans CJK JP",
        ],
        "游ゴシック" | "Yu Gothic" | "YuGothic" => &[
            "Yu Gothic",
            "YuGothic",
            "Hiragino Sans W3",
            "Hiragino Sans W6",
            "Hiragino Kaku Gothic ProN W3",
            "Hiragino Kaku Gothic ProN W6",
            "Hiragino Sans",
            "Hiragino Kaku Gothic ProN",
            "Meiryo",
            "Noto Sans CJK JP",
        ],
        "Noto Sans" => &[
            "Noto Sans JP",
            "Noto Sans CJK JP",
            "Noto Sans KR",
            "Noto Sans CJK KR",
            "Noto Sans SC",
            "Noto Sans CJK SC",
            "Noto Sans TC",
            "Noto Sans CJK TC",
            "Noto Sans HK",
            "Noto Sans CJK HK",
        ],
        "Noto Serif" => &[
            "Noto Serif JP",
            "Noto Serif CJK JP",
            "Noto Serif KR",
            "Noto Serif CJK KR",
            "Noto Serif SC",
            "Noto Serif CJK SC",
            "Noto Serif TC",
            "Noto Serif CJK TC",
            "Noto Serif HK",
            "Noto Serif CJK HK",
        ],
        "Noto Sans JP" => &["Noto Sans CJK JP"],
        "Noto Sans CJK JP" => &["Noto Sans JP"],
        "Noto Sans KR" => &["Noto Sans CJK KR"],
        "Noto Sans CJK KR" => &["Noto Sans KR"],
        "Noto Sans SC" => &["Noto Sans CJK SC"],
        "Noto Sans CJK SC" => &["Noto Sans SC"],
        "Noto Sans TC" => &["Noto Sans CJK TC"],
        "Noto Sans CJK TC" => &["Noto Sans TC"],
        "Noto Sans HK" => &["Noto Sans CJK HK"],
        "Noto Sans CJK HK" => &["Noto Sans HK"],
        "Noto Serif JP" => &["Noto Serif CJK JP"],
        "Noto Serif CJK JP" => &["Noto Serif JP"],
        "Noto Serif KR" => &["Noto Serif CJK KR"],
        "Noto Serif CJK KR" => &["Noto Serif KR"],
        "Noto Serif SC" => &["Noto Serif CJK SC"],
        "Noto Serif CJK SC" => &["Noto Serif SC"],
        "Noto Serif TC" => &["Noto Serif CJK TC"],
        "Noto Serif CJK TC" => &["Noto Serif TC"],
        "Noto Serif HK" => &["Noto Serif CJK HK"],
        "Noto Serif CJK HK" => &["Noto Serif HK"],
        "ヒラギノ角ゴ ProN W3" => {
            &["Hiragino Kaku Gothic ProN W3", "Hiragino Kaku Gothic ProN"]
        }
        "ヒラギノ角ゴ ProN W6" => {
            &["Hiragino Kaku Gothic ProN W6", "Hiragino Kaku Gothic ProN"]
        }
        "Arial" => &[
            "Arial Unicode MS",
            "Hiragino Sans W3",
            "Hiragino Sans W6",
            "Hiragino Sans",
            "Noto Sans JP",
            "Noto Sans CJK JP",
        ],
        "Arial Unicode MS" => &[
            "Arial",
            "Hiragino Sans W3",
            "Hiragino Sans W6",
            "Hiragino Sans",
            "Noto Sans JP",
            "Noto Sans CJK JP",
        ],
        "Calibri" => &[
            "Hiragino Sans W3",
            "Hiragino Sans W6",
            "Hiragino Sans",
            "Noto Sans JP",
            "Noto Sans CJK JP",
        ],
        _ => &[],
    }
}

/// Builds a `ResolvedFontFamilies` instance from the run's font preferences and hints.
pub fn resolve_font_families(properties: Option<&RunProperties>) -> Rc<ResolvedFontFamilies> {
    let cache_key = compute_font_families_cache_key(properties);
    if let Some(cached) =
        RESOLVED_FONT_FAMILIES_CACHE.with(|cache| cache.borrow().get(&cache_key).cloned())
    {
        return cached;
    }
    let resolved = Rc::new(resolve_font_families_uncached(properties));
    RESOLVED_FONT_FAMILIES_CACHE.with(|cache| {
        cache_insert_bounded(
            &mut cache.borrow_mut(),
            FONT_FAMILY_CACHE_CAPACITY,
            cache_key,
            resolved.clone(),
        );
    });
    resolved
}

fn resolve_font_families_uncached(properties: Option<&RunProperties>) -> ResolvedFontFamilies {
    let mut latin_candidate: Option<&str> = None;
    let mut ascii_candidate: Option<&str> = None;
    let mut hansi_candidate: Option<&str> = None;
    let mut fonts_ref = None;
    if let Some(props) = properties {
        if let Some(fonts) = props.fonts.as_ref() {
            // Prefer explicit rFonts overrides first (Word behavior).
            ascii_candidate = fonts.ascii.as_deref();
            hansi_candidate = fonts.h_ansi.as_deref();
            latin_candidate = fonts.preferred_latin();
            fonts_ref = Some(fonts);
        }
        if latin_candidate.is_none() {
            latin_candidate = props.font_family.as_deref();
        }
        if ascii_candidate.is_none() {
            // Fall back to a single font_family if explicit ascii is missing.
            ascii_candidate = props.font_family.as_deref();
        }
        if hansi_candidate.is_none() {
            // Fall back to a single font_family if explicit hAnsi is missing.
            hansi_candidate = props.font_family.as_deref();
        }
    }

    if ascii_candidate.is_none() {
        // Word treats missing ascii/hAnsi as aliases of each other.
        ascii_candidate = hansi_candidate;
    }
    if hansi_candidate.is_none() {
        hansi_candidate = ascii_candidate;
    }

    let platform = crate::line_metrics::word_layout_platform();
    let substitute = |name: Option<&str>, east_asia| {
        name.and_then(|name| match platform {
            crate::line_metrics::WordLayoutPlatform::Mac => {
                word_mac_substitute_family(name, east_asia)
            }
            crate::line_metrics::WordLayoutPlatform::Windows => {
                word_windows_substitute_family(name, east_asia)
            }
        })
    };
    let ascii_substitute = substitute(ascii_candidate, false);
    let hansi_substitute = substitute(hansi_candidate, false);
    let latin_ascii_stack = normalize_font_stack_for_script(
        ascii_substitute.as_deref().or(ascii_candidate),
        DEFAULT_LATIN_FONT_STACK,
        true,
    );
    let latin_hansi_stack = normalize_font_stack_for_script(
        hansi_substitute.as_deref().or(hansi_candidate),
        DEFAULT_LATIN_FONT_STACK,
        true,
    );

    let hint = fonts_ref.and_then(|fonts| fonts.hint.as_ref());

    let east_candidate = fonts_ref
        .and_then(|fonts| fonts.preferred_east_asia())
        .or(match hint {
            Some(FontHint::EastAsia) => latin_candidate,
            _ => None,
        })
        .or(latin_candidate);
    // A Latin face has no CJK glyphs, so Word for Mac sets the text in MS Mincho
    // when `w:eastAsia` names it; its line box and synthetic bold follow from
    // that face (Word for Mac 16.114 probe, bold and regular, `ja-JP`, `en-US`
    // and no language; Chinese and Korean text keep their stacks, unmeasured).
    // Without `w:eastAsia` only Noto Sans is known: Word for Mac's Japanese Noto
    // PDF uses MS Mincho for its missing CJK glyphs, and treating Noto Sans JP
    // as an interchangeable alias changes the box. Other faces may take a theme
    // or system face there.
    let east_asia_language = properties.and_then(|props| {
        props
            .east_asia_language
            .as_deref()
            .or(props.language.as_deref())
    });
    let language_is = |tag: &str| {
        east_asia_language.is_some_and(|language| {
            language.eq_ignore_ascii_case(tag)
                || language.get(..3).is_some_and(|prefix| {
                    prefix[..2].eq_ignore_ascii_case(tag) && prefix.ends_with('-')
                })
        })
    };
    let east_substitute = substitute(east_candidate, true);
    let east_candidate = east_substitute.as_deref().or(east_candidate);
    // Arial/Calibri's Japanese fallback is independent of the direct language
    // tag in the captured Windows controls. Other scripts can use the later
    // fallback faces when MS Mincho does not cover their glyphs.
    let east_candidate = if (platform == crate::line_metrics::WordLayoutPlatform::Mac
        && ((!language_is("zh")
            && !language_is("ko")
            && fonts_ref
                .and_then(|fonts| fonts.preferred_east_asia())
                .is_some_and(word_mac_face_lacks_cjk_glyphs))
            || (language_is("ja")
                && east_candidate.is_some_and(|family| family.trim() == "Noto Sans"))))
        || (platform == crate::line_metrics::WordLayoutPlatform::Windows
            && (language_is("ja")
                || fonts_ref
                    .and_then(|fonts| fonts.preferred_east_asia())
                    .is_some())
            && east_candidate.is_some_and(|family| {
                windows_latin_east_asia_fallback_face(family)
                    || windows_ms_font_alias_for_east_asia(family)
                    || (family.trim().eq_ignore_ascii_case("Century")
                        && !language_is("zh")
                        && !language_is("ko"))
                    || ((family.trim().eq_ignore_ascii_case("Times New Roman")
                        || family.trim().eq_ignore_ascii_case("Arial Unicode MS"))
                        && fonts_ref
                            .and_then(|fonts| fonts.preferred_east_asia())
                            .is_some()
                        && (!language_is("zh")
                            || family.trim().eq_ignore_ascii_case("Times New Roman"))
                        && !language_is("ko"))
            })) {
        Some("MS Mincho")
    } else {
        east_candidate
    };
    let east_defaults = if platform == crate::line_metrics::WordLayoutPlatform::Windows {
        WINDOWS_EAST_ASIA_FONT_STACK
    } else {
        DEFAULT_EAST_ASIA_FONT_STACK
    };
    let east_stack = normalize_font_stack(east_candidate, east_defaults);
    let (latin_ascii_stack, latin_hansi_stack) = if platform
        == crate::line_metrics::WordLayoutPlatform::Windows
        && DOCUMENT_LATIN_USES_EAST_ASIA.get()
        && fonts_ref
            .and_then(|fonts| fonts.preferred_east_asia())
            .is_some()
    {
        (east_stack.clone(), east_stack.clone())
    } else {
        (latin_ascii_stack, latin_hansi_stack)
    };

    let complex_candidate = fonts_ref
        .and_then(|fonts| fonts.preferred_complex())
        .or(match hint {
            Some(FontHint::Complex) => latin_candidate,
            _ => None,
        })
        .or(latin_candidate);
    let complex_stack = normalize_font_stack(complex_candidate, DEFAULT_COMPLEX_FONT_STACK);

    ResolvedFontFamilies {
        latin_ascii: latin_ascii_stack,
        latin_hansi: latin_hansi_stack,
        east_asia: east_stack,
        complex: complex_stack,
    }
}

/// Fallback when neither the host nor the document can supply the requested
/// family. Word treats a semicolon list as one name. Legacy Latin prefixes
/// retain their metric-compatible family, even in these lists.
pub fn windows_implicit_font_substitute(name: &str) -> Option<&'static str> {
    let name = name.trim();
    if name.is_empty()
        || name.starts_with('+')
        || (crate::line_metrics::word_font_family_is_known(name)
            && !name.eq_ignore_ascii_case("Liberation Serif"))
    {
        return None;
    }
    if name.chars().any(|c| matches!(c, '\u{3041}'..='\u{30ff}' | '\u{3400}'..='\u{9fff}' | '\u{ff01}'..='\u{ff9f}')) {
        return Some("Yu Gothic");
    }
    let first = name.split_once(';').map_or(name, |(first, _)| first);
    Some(match first.trim().to_ascii_lowercase().as_str() {
        "times" | "times new roman" | "liberation serif" => "Times New Roman",
        "arial" | "arialmt" | "arial unicode ms" | "helvetica" | "liberation sans" => "Arial",
        "courier" | "courier new" => "Courier New",
        _ => "Cambria",
    })
}

/// A missing Japanese family is resolved before measuring the paragraph
/// mark, the East Asian runs and the Latin runs. A fallback used only for
/// paint would leave these lines on the wrong number of grid pitches.
fn word_windows_substitute_family(name: &str, east_asia: bool) -> Option<String> {
    // The half-width alias has known vertical metrics but still needs
    // the host face for widths and for the printer's glyph advances.
    let gothic_alias = east_asia && matches!(name.trim(), "ｺﾞｼｯｸ" | "ゴシック");
    if !gothic_alias
        && crate::line_metrics::word_font_family_is_known(name)
        && !name.eq_ignore_ascii_case("Liberation Serif")
    {
        return None;
    }
    let key = normalize_font_identifier(name);
    let declaration = DOCUMENT_FONT_FALLBACK_NAMES.with(|map| {
        map.borrow()
            .get(&key)
            .and_then(|faces| faces.first())
            .cloned()
    });
    let substitute = declaration
        .as_deref()
        .or_else(|| gothic_alias.then_some("Yu Gothic"))
        .or_else(|| windows_implicit_font_substitute(name))?;
    // Declared Latin substitutes are ordered by normalize_font_stack_for_script.
    if !east_asia && substitute != "Yu Gothic" && declaration.is_some() {
        return None;
    }
    HOST_FONT_FAMILIES.with(|registry| {
        let registered = registry.borrow();
        let available = registered.as_ref()?;
        // Native renderers register browser generics under synthesized
        // aliases. An authored DOCX family with that name is still missing.
        let generic = matches!(key.as_str(), "serif" | "sans-serif" | "monospace");
        // ArialMT is Arial's PostScript name, not a separate CJK face.
        if !generic && key != "arialmt" && available.contains(&key) {
            return None;
        }
        let compatible = HOST_FONT_FALLBACKS.with(|fallbacks| {
            fallbacks.borrow().iter().any(|fallback| {
                fallback.substitutes.contains(&key)
                    && available.contains(&normalize_font_identifier(&fallback.family))
            })
        });
        if compatible {
            return None;
        }
        for alternate in document_font_alt_names(name)
            .into_iter()
            .chain(font_aliases(name).iter().map(|alias| alias.to_string()))
        {
            if available.contains(&normalize_font_identifier(&alternate)) {
                return Some(alternate);
            }
        }
        // Both legacy Japanese Gothic names resolve to the MS Gothic
        // face in Windows Word. Yu Gothic gives the ideographic space a
        // different advance when single and double byte widths balance.
        let face = if gothic_alias && available.contains("ms gothic") {
            "MS Gothic"
        } else if east_asia && substitute != "Yu Gothic" {
            "MS Mincho"
        } else {
            substitute
        };
        available
            .contains(&normalize_font_identifier(face))
            .then(|| face.to_owned())
    })
}

/// The family Word for Mac 16.118 sets a missing face in, when it is not
/// `requested`: the font table's `w:altName`, for a name that lists several
/// families (`Times New Roman;Times;serif`) the slot's default, or Yu Gothic for
/// a name outside ASCII, whatever the font table says of the face (measured
/// with Japanese names). Neither
/// platform's Word takes the first of the listed families.
fn word_mac_substitute_family(requested: &str, east_asia: bool) -> Option<String> {
    use crate::line_metrics::{
        word_font_family_is_known, word_layout_platform, WordLayoutPlatform,
    };
    if word_layout_platform() != WordLayoutPlatform::Mac {
        return None;
    }
    let requested = requested.trim();
    // The host answers to these macOS face names; Word does not.
    let hidden = matches!(
        requested,
        "ヒラギノ角ゴ Pro W3"
            | "ヒラギノ丸ゴ ProN W4"
            | "筑紫B丸ゴシック レギュラー"
            | "游明朝体 ミディアム"
    );
    let key = normalize_font_identifier(requested);
    let installed = !is_css_generic_family(&key)
        && HOST_FONT_FAMILIES.with(|registry| {
            registry
                .borrow()
                .as_ref()
                .is_some_and(|families| families.contains(&key))
        });
    if !hidden && (installed || word_font_family_is_known(requested)) {
        return None;
    }
    document_font_alt_names(requested)
        .into_iter()
        .find(|name| word_font_family_is_known(name))
        .or_else(|| {
            requested.contains(';').then(|| {
                if east_asia {
                    "Yu Gothic".into()
                } else {
                    "Times New Roman".into()
                }
            })
        })
        .or_else(|| (!requested.is_ascii()).then(|| "Yu Gothic".into()))
}

/// Faces measured to have Word for Mac draw kanji in MS Mincho when named by
/// `w:eastAsia` (`Arial Unicode MS`, by contrast, draws its own).
fn word_mac_face_lacks_cjk_glyphs(family: &str) -> bool {
    matches!(
        family.trim(),
        "Arial"
            | "Times New Roman"
            | "Calibri"
            | "Century"
            | "Courier New"
            | "Verdana"
            | "Helvetica"
            | "Noto Sans"
    )
}

/// The OpenType features a run's Word 2010 typography asks for, as the
/// descriptor token [`jade_painter::font_features`] defines — `None` when the
/// run asks for none, so ordinary text keeps its descriptor (and every cache
/// keyed on it) unchanged.
///
/// Word applies only what the フォント dialog's 詳細設定 tab turns on: with
/// any of it set, the shaper's own defaults (`liga`, `clig`, `calt`, and
/// `kern` without `w:kern`) are turned off so they do not join or shift
/// letters Word leaves alone.
pub fn opentype_features_token(props: &RunProperties, pair_kerning: bool) -> Option<String> {
    use jade_painter::font_features::{token, FontFeature};
    let effects = props.text_effects.as_deref()?;
    if !document_opentype_features_enabled() {
        return None;
    }
    // Windows Word switches tracked runs back to its plain-text path. The
    // original typography properties remain on the run for round trips.
    if props.char_spacing.is_some_and(|spacing| spacing != 0.0)
        && crate::line_metrics::word_layout_platform()
            == crate::line_metrics::WordLayoutPlatform::Windows
    {
        return None;
    }
    let on = |tag: &[u8; 4]| FontFeature {
        tag: *tag,
        value: 1,
    };
    let off = |tag: &[u8; 4]| FontFeature {
        tag: *tag,
        value: 0,
    };
    let mut features: Vec<FontFeature> = Vec::new();
    let ligatures = effects.ligatures.as_deref().unwrap_or("none");
    let all = ligatures == "all";
    let lower = ligatures.to_ascii_lowercase();
    let standard = all || lower.contains("standard");
    let contextual = all || lower.contains("contextual");
    let historical = all || lower.contains("historical");
    let discretional = all || lower.contains("discretional");
    if standard {
        features.push(on(b"liga"));
    }
    if contextual {
        features.push(on(b"clig"));
    }
    if historical {
        features.push(on(b"hlig"));
    }
    if discretional {
        features.push(on(b"dlig"));
    }
    match effects.number_form.as_deref() {
        Some("lining") => features.push(on(b"lnum")),
        Some("oldStyle") => features.push(on(b"onum")),
        _ => {}
    }
    match effects.number_spacing.as_deref() {
        Some("proportional") => features.push(on(b"pnum")),
        Some("tabular") => features.push(on(b"tnum")),
        _ => {}
    }
    let sets = effects
        .stylistic_sets
        .clone()
        .unwrap_or_else(|| effects.stylistic_set.into_iter().collect());
    let mut seen = [false; 20];
    for set in sets.into_iter().filter(|set| (1..=20).contains(set)) {
        if std::mem::replace(&mut seen[usize::from(set - 1)], true) {
            continue;
        }
        let tag = format!("ss{set:02}");
        let bytes = tag.as_bytes();
        features.push(on(&[bytes[0], bytes[1], bytes[2], bytes[3]]));
    }
    let alternates = effects.contextual_alternates == Some(true);
    if alternates {
        features.push(on(b"calt"));
    }
    if features.is_empty() {
        return None;
    }
    if !standard {
        features.push(off(b"liga"));
    }
    if !contextual {
        features.push(off(b"clig"));
    }
    if !alternates {
        features.push(off(b"calt"));
    }
    if !pair_kerning {
        features.push(off(b"kern"));
    }
    token(&features)
}

/// Whether a resolved style's descriptors carry features that join letters
/// (ligatures, contextual alternates), so a pair of letters can measure other
/// than the sum of the two.
pub fn descriptor_joins_characters(descriptor: &str) -> bool {
    jade_painter::font_features::has_features(descriptor)
        && jade_painter::font_features::joins_characters(&jade_painter::font_features::parse(
            descriptor,
        ))
}

/// Returns a `ResolvedRunStyle` containing descriptors and letter spacing for layout pipelines.
pub fn resolve_run_style_for_wrap(
    properties: Option<&RunProperties>,
    doc_grid_char_spacing_px: Option<f64>,
) -> Rc<ResolvedRunStyle> {
    let cache_key = compute_run_style_cache_key(properties, doc_grid_char_spacing_px);
    if let Some(cached) =
        RESOLVED_RUN_STYLE_CACHE.with(|cache| cache.borrow().get(&cache_key).cloned())
    {
        return cached;
    }
    let resolved = Rc::new(resolve_run_style_for_wrap_uncached(
        properties,
        doc_grid_char_spacing_px,
    ));
    RESOLVED_RUN_STYLE_CACHE.with(|cache| {
        cache_insert_bounded(
            &mut cache.borrow_mut(),
            RUN_STYLE_CACHE_CAPACITY,
            cache_key,
            resolved.clone(),
        );
    });
    resolved
}

fn resolve_run_style_for_wrap_uncached(
    properties: Option<&RunProperties>,
    doc_grid_char_spacing_px: Option<f64>,
) -> ResolvedRunStyle {
    let mut font_style = String::new();
    let mut complex_font_style = String::new();
    let mut font_size_pt = 12.0_f32;
    let mut font_size_complex_pt: Option<f32> = None;
    let mut letter_spacing_px = 0.0_f64;
    let mut text_scale_x = 1.0_f64;
    let mut enable_pair_kerning = false;

    if let Some(props) = properties {
        if props.bold.unwrap_or(false) {
            font_style.push_str("bold ");
        }
        if props.bold_complex.unwrap_or(false) {
            complex_font_style.push_str("bold ");
        }

        if props.italic.unwrap_or(false) {
            font_style.push_str("italic ");
        }
        if props.italic_complex.unwrap_or(false) {
            complex_font_style.push_str("italic ");
        }

        if let Some(size) = props.font_size {
            font_size_pt = size;
        }

        // `w:szCs` sizes complex-script glyphs independently of `w:sz`.
        if let Some(size) = props.font_size_complex {
            font_size_complex_pt = Some(size);
        }

        if let Some(spacing) = props.char_spacing {
            letter_spacing_px = points_to_px(spacing);
        }

        if let Some(scale) = props.text_scale {
            if scale.is_finite() && scale > 0.0 {
                text_scale_x = (scale as f64 / 100.0).clamp(0.01, 10.0);
            }
        }

        if let Some(min_points) = props.kerning {
            if min_points.is_finite() && min_points > 0.0 {
                enable_pair_kerning = (font_size_pt as f64) >= min_points as f64;
            }
        }

        if let Some(token) = opentype_features_token(props, enable_pair_kerning) {
            font_style.insert_str(0, &format!("{token} "));
            complex_font_style.insert_str(0, &format!("{token} "));
        }

        if let Some("superscript" | "super" | "subscript" | "sub") = props.baseline.as_deref() {
            let families = resolve_font_families(properties);
            let stack = families.latin_ascii_stack();
            font_size_pt = crate::line_metrics::word_shifted_script_size_pt(font_size_pt, stack);
            font_size_complex_pt = font_size_complex_pt
                .map(|size| crate::line_metrics::word_shifted_script_size_pt(size, stack));
        }

        // Windows small capitals are reduced from the script size.
        if props.small_caps_reduced {
            font_size_pt = crate::line_metrics::word_windows_small_caps_size_pt(font_size_pt);
            font_size_complex_pt =
                font_size_complex_pt.map(crate::line_metrics::word_windows_small_caps_size_pt);
        }
    }

    if properties
        .and_then(|props| props.snap_to_grid)
        .unwrap_or(true)
        && letter_spacing_px.abs() < f64::EPSILON
    {
        if let Some(spacing) = doc_grid_char_spacing_px {
            letter_spacing_px = spacing;
        }
    }

    let families = resolve_font_families(properties);
    let descriptors = families.to_descriptor_set_with_styles(
        &font_style,
        &complex_font_style,
        font_size_pt,
        font_size_complex_pt.unwrap_or(font_size_pt),
    );

    ResolvedRunStyle::new(
        descriptors.latin_ascii_rc(),
        descriptors.latin_hansi_rc(),
        descriptors.for_script_rc(crate::line_wrap::ScriptCategory::EastAsia),
        descriptors.for_script_rc(crate::line_wrap::ScriptCategory::Complex),
        letter_spacing_px,
        text_scale_x,
        enable_pair_kerning,
        properties
            .as_ref()
            .and_then(|props| props.fonts.as_ref())
            .and_then(|fonts| fonts.hint.clone()),
    )
    .with_requested_font_slots(properties)
    .with_snap_to_grid(
        properties
            .and_then(|props| props.snap_to_grid)
            .unwrap_or(true),
    )
}

/// One of the four resolved font descriptors carried by a run style.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ResolvedFontSlot {
    LatinAscii,
    LatinHansi,
    EastAsia,
    Complex,
}

#[derive(Clone, Debug)]
struct CachedAsciiMetrics {
    descriptors: [Rc<str>; 4],
    metrics: [Option<crate::line_metrics::WordAsciiMetrics>; 4],
}

#[derive(Clone, Debug)]
struct CachedMonospaceMetrics {
    // Retain allocations so identity remains safe after public slot replacement.
    descriptors: [Rc<str>; 4],
    em_px: [Option<f64>; 4],
}

#[derive(Clone, Debug)]
struct CachedCjkMetrics {
    descriptors: [Rc<str>; 4],
    proportional_japanese: [std::cell::OnceCell<bool>; 4],
    observed_em_px: [Option<f64>; 4],
    compatible_em_px: [Option<f64>; 4],
    // Auto-spacing at Latin and numeric boundaries needs the printer pitch
    // of those slots too. Keep each fact with its retained descriptor.
    windows_cjk_extra_px: [std::cell::OnceCell<WindowsCjkAdvances>; 4],
}

#[derive(Clone, Copy, Debug)]
enum WindowsCjkAdvances {
    None,
    SyntheticBold(f64),
    Printer { full: f64, half: f64 },
}

impl WindowsCjkAdvances {
    fn from_cells(cells: [f64; 3]) -> Self {
        if cells == [0.0; 3] {
            Self::None
        } else if cells[0] == cells[2] {
            Self::Printer {
                full: cells[0],
                half: cells[1],
            }
        } else {
            debug_assert!(cells[0] == cells[1] && cells[2] == 0.0);
            Self::SyntheticBold(cells[0])
        }
    }

    fn cell(self, index: usize) -> f64 {
        match self {
            Self::None => 0.0,
            Self::SyntheticBold(extra) => {
                if index == 2 {
                    0.0
                } else {
                    extra
                }
            }
            Self::Printer { full, half } => {
                if index == 1 {
                    half
                } else {
                    full
                }
            }
        }
    }

    fn realize(self, text: &str, known_cell: Option<f64>) -> (f64, f64) {
        match self {
            Self::None => (0.0, 0.0),
            Self::SyntheticBold(extra) => (
                if text.chars().all(char::is_whitespace) {
                    0.0
                } else {
                    extra
                },
                0.0,
            ),
            Self::Printer { full, half } => {
                let extra = if known_cell == Some(1.0) {
                    full
                } else if known_cell == Some(0.5) {
                    if text == " " {
                        0.0
                    } else {
                        half
                    }
                } else if text.chars().all(char::is_whitespace) {
                    0.0
                } else {
                    full
                };
                // Word's exact-width controls fit nominal cells, then paint
                // their realized printer advances. Synthetic ink is separate.
                (extra, extra)
            }
        }
    }
}

/// Runtime style metadata exposed to `LineWrapContext`.
#[derive(Clone, Debug)]
pub struct ResolvedRunStyle {
    pub font_descriptor_latin_ascii: Rc<str>,
    pub font_descriptor_latin_hansi: Rc<str>,
    pub font_descriptor_east_asia: Rc<str>,
    pub font_descriptor_complex: Rc<str>,
    pub font_descriptor_latin_ascii_hash: u64,
    pub font_descriptor_latin_hansi_hash: u64,
    pub font_descriptor_east_asia_hash: u64,
    pub font_descriptor_complex_hash: u64,
    /// Renderer-owned measurement-cache ids. Generic layout users leave these
    /// unset; renderers with a shared descriptor interner attach them once when
    /// resolving a style so per-grapheme cache hits can skip interning entirely.
    pub font_descriptor_latin_ascii_id: Option<u32>,
    pub font_descriptor_latin_hansi_id: Option<u32>,
    pub font_descriptor_east_asia_id: Option<u32>,
    pub font_descriptor_complex_id: Option<u32>,
    pub snap_to_grid: bool,
    pub letter_spacing_px: f64,
    pub text_scale_x: f64,
    pub enable_pair_kerning: bool,
    pub font_hint: Option<FontHint>,
    pub(crate) punctuation_language: crate::line_wrap::PunctuationLanguage,
    // Preserve requested script-slot identity before CJK font fallback replaces
    // a Latin East Asian face with MS Mincho.
    requested_latin_east_asia_face: Option<LatinEastAsiaFace>,
    requested_east_asia_font_is_distinct: bool,
    requested_east_asia_uses_latin_fallback: bool,
    requested_same_times_east_asia: bool,
    /// On first opening a document, Word hints a missing Latin
    /// family's replacement before applying the pair adjustment.
    pub windows_substituted_ascii: bool,
    /// The scale fits a target width (`w:fitText` or stacked characters).
    /// It can be a whole percentage by coincidence, but is not a `w:w` request.
    pub fits_text_width: bool,
    windows_hangul_font: Option<Rc<ScriptFallbackFont>>,
    /// Whether the descriptors ask for ligatures or contextual alternates
    /// (see [`descriptor_joins_characters`]): letter pairs are then measured
    /// as kerning is, so a ligature's width reaches layout.
    pub joins_characters: bool,
    /// Whether the Latin or East Asian descriptor carries OpenType features
    /// ([`jade_painter::font_features::has_features`]), worked out once here
    /// rather than for every stretch of text drawn in the style.
    pub has_font_features: bool,
    fixed_ascii_metrics: std::cell::OnceCell<Rc<CachedAsciiMetrics>>,
    monospace_metrics: std::cell::OnceCell<Rc<CachedMonospaceMetrics>>,
    fixed_cjk_metrics: std::cell::OnceCell<Rc<CachedCjkMetrics>>,
    fixed_east_asia_descriptor: Option<Rc<str>>,
    fixed_east_asia_em_px: f64,
}

#[derive(Debug)]
struct ScriptFallbackFont {
    descriptor: Rc<str>,
    hash: u64,
}

/// A Latin face requested for East Asian text that changes how Word for Mac
/// balances the ASCII spaces of the run.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LatinEastAsiaFace {
    Calibri,
    TimesNewRoman,
}

impl ResolvedRunStyle {
    /// Retain script-slot provenance independently of the fallback paint face.
    pub fn with_requested_font_slots(mut self, properties: Option<&RunProperties>) -> Self {
        // Both printer justification and kerning use the East Asian tag.
        self.punctuation_language = properties
            .and_then(|props| props.east_asia_language.as_deref())
            .map(crate::line_wrap::PunctuationLanguage::for_tag)
            .unwrap_or_default();
        self.fits_text_width = properties.is_some_and(|props| {
            props.fit_text.is_some()
                || props
                    .east_asian_layout
                    .as_ref()
                    .is_some_and(|layout| layout.combine)
        });
        self.windows_substituted_ascii = crate::line_metrics::word_layout_platform()
            == crate::line_metrics::WordLayoutPlatform::Windows
            && self.enable_pair_kerning
            && properties.is_some_and(|props| {
                let fonts = props.fonts.as_ref();
                let Some(requested) = fonts
                    .and_then(|f| f.ascii.as_deref())
                    .or(props.font_family.as_deref())
                    .or_else(|| fonts.and_then(|f| f.h_ansi.as_deref()))
                else {
                    return false;
                };
                let Some((_, primary)) =
                    crate::line_metrics::split_font_descriptor(&self.font_descriptor_latin_ascii)
                else {
                    return false;
                };
                if primary
                    .trim_matches(['\'', '"'])
                    .eq_ignore_ascii_case(requested.trim())
                {
                    return false;
                }
                let key = normalize_font_identifier(requested);
                matches!(key.as_str(), "serif" | "sans-serif" | "monospace")
                    || HOST_FONT_FAMILIES.with(|registry| {
                        registry
                            .borrow()
                            .as_ref()
                            .is_some_and(|available| !available.contains(&key))
                    })
            });
        self.requested_east_asia_font_is_distinct = properties.is_some_and(|props| {
            let Some(fonts) = props.fonts.as_ref() else {
                return false;
            };
            let latin = fonts
                .ascii
                .as_deref()
                .or(fonts.h_ansi.as_deref())
                .or(props.font_family.as_deref());
            fonts
                .preferred_east_asia()
                .zip(latin)
                .is_some_and(|(east, latin)| !east.trim().eq_ignore_ascii_case(latin.trim()))
        });
        self.requested_east_asia_uses_latin_fallback = properties.is_some_and(|props| {
            let fonts = props.fonts.as_ref();
            fonts
                .and_then(|fonts| fonts.preferred_east_asia())
                .or_else(|| fonts.and_then(|fonts| fonts.preferred_latin()))
                .or(props.font_family.as_deref())
                .is_some_and(windows_latin_east_asia_fallback_face)
        });
        // Preserve the authored script slots before MS Mincho paint fallback.
        // Word's explicit Times/Times controls use Latin word-space allocation
        // instead of automatic Japanese script-boundary expansion.
        self.requested_same_times_east_asia = properties.is_some_and(|props| {
            props.fonts.as_ref().is_some_and(|fonts| {
                let is_times = |name: &str| name.trim().eq_ignore_ascii_case("Times New Roman");
                fonts.preferred_east_asia().is_some_and(is_times)
                    && fonts
                        .preferred_latin()
                        .or(props.font_family.as_deref())
                        .is_some_and(is_times)
            })
        });
        self.requested_latin_east_asia_face = properties
            .and_then(|props| props.fonts.as_ref())
            .and_then(|fonts| fonts.preferred_east_asia())
            .and_then(|name| match name.trim() {
                "Calibri" => Some(LatinEastAsiaFace::Calibri),
                "Times New Roman" => Some(LatinEastAsiaFace::TimesNewRoman),
                _ => None,
            });
        self.windows_hangul_font = None;
        if self.requested_east_asia_uses_latin_fallback
            && crate::line_metrics::word_layout_platform()
                == crate::line_metrics::WordLayoutPlatform::Windows
        {
            if let Some((prefix, families)) = self.font_descriptor_east_asia.split_once("pt ") {
                let descriptor: Rc<str> = format!("{prefix}pt 'Malgun Gothic', {families}").into();
                self.windows_hangul_font = Some(Rc::new(ScriptFallbackFont {
                    hash: hash_font_descriptor(&descriptor),
                    descriptor,
                }));
            }
        }
        self
    }

    pub fn has_same_requested_times_east_asia(&self) -> bool {
        self.requested_same_times_east_asia
    }

    pub fn requested_latin_east_asia_face(&self) -> Option<LatinEastAsiaFace> {
        self.requested_latin_east_asia_face
    }

    pub fn uses_requested_latin_east_asia_fallback(&self) -> bool {
        self.requested_east_asia_uses_latin_fallback
    }

    pub fn has_distinct_requested_east_asia_font(&self) -> bool {
        self.requested_east_asia_font_is_distinct
    }

    pub fn with_snap_to_grid(mut self, enabled: bool) -> Self {
        self.snap_to_grid = enabled;
        self
    }

    /// Whether adjacent letters are measured as a pair: for `w:kern`, or for
    /// OpenType features that join letters.
    #[inline]
    pub fn measures_letter_pairs(&self) -> bool {
        self.enable_pair_kerning || self.joins_characters
    }

    #[inline]
    pub fn font_slot_for_grapheme(
        &self,
        grapheme: &str,
        script: ScriptCategory,
    ) -> ResolvedFontSlot {
        let slot_script = match script {
            ScriptCategory::Latin if is_ascii_grapheme(grapheme) => {
                return ResolvedFontSlot::LatinAscii
            }
            ScriptCategory::Latin => non_ascii_latin_script(self.font_hint.as_ref(), grapheme),
            other => other,
        };
        match slot_script {
            ScriptCategory::Latin => ResolvedFontSlot::LatinHansi,
            ScriptCategory::EastAsia => ResolvedFontSlot::EastAsia,
            ScriptCategory::Complex => ResolvedFontSlot::Complex,
        }
    }

    #[inline]
    pub fn descriptor_for_slot(&self, slot: ResolvedFontSlot) -> &Rc<str> {
        match slot {
            ResolvedFontSlot::LatinAscii => &self.font_descriptor_latin_ascii,
            ResolvedFontSlot::LatinHansi => &self.font_descriptor_latin_hansi,
            ResolvedFontSlot::EastAsia => &self.font_descriptor_east_asia,
            ResolvedFontSlot::Complex => &self.font_descriptor_complex,
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn new(
        font_descriptor_latin_ascii: impl Into<Rc<str>>,
        font_descriptor_latin_hansi: impl Into<Rc<str>>,
        font_descriptor_east_asia: impl Into<Rc<str>>,
        font_descriptor_complex: impl Into<Rc<str>>,
        letter_spacing_px: f64,
        text_scale_x: f64,
        enable_pair_kerning: bool,
        font_hint: Option<FontHint>,
    ) -> Self {
        let font_descriptor_latin_ascii: Rc<str> = font_descriptor_latin_ascii.into();
        let font_descriptor_latin_hansi: Rc<str> = font_descriptor_latin_hansi.into();
        let font_descriptor_east_asia: Rc<str> = font_descriptor_east_asia.into();
        let font_descriptor_complex: Rc<str> = font_descriptor_complex.into();
        let joins_characters = descriptor_joins_characters(&font_descriptor_latin_ascii)
            || descriptor_joins_characters(&font_descriptor_latin_hansi)
            || descriptor_joins_characters(&font_descriptor_east_asia);
        let has_font_features =
            jade_painter::font_features::has_features(&font_descriptor_latin_ascii)
                || jade_painter::font_features::has_features(&font_descriptor_east_asia);
        let font_descriptor_latin_ascii_hash = hash_font_descriptor(&font_descriptor_latin_ascii);
        let font_descriptor_latin_hansi_hash = hash_font_descriptor(&font_descriptor_latin_hansi);
        let font_descriptor_east_asia_hash = hash_font_descriptor(&font_descriptor_east_asia);
        let font_descriptor_complex_hash = hash_font_descriptor(&font_descriptor_complex);
        let (fixed_east_asia_descriptor, fixed_east_asia_em_px) = if enable_pair_kerning {
            (
                Some(Rc::clone(&font_descriptor_east_asia)),
                crate::line_metrics::word_fixed_east_asian_em_px(&font_descriptor_east_asia)
                    .unwrap_or(0.0),
            )
        } else {
            (None, 0.0)
        };
        Self {
            font_descriptor_latin_ascii,
            font_descriptor_latin_hansi,
            font_descriptor_east_asia,
            font_descriptor_complex,
            font_descriptor_latin_ascii_hash,
            font_descriptor_latin_hansi_hash,
            font_descriptor_east_asia_hash,
            font_descriptor_complex_hash,
            font_descriptor_latin_ascii_id: None,
            font_descriptor_latin_hansi_id: None,
            font_descriptor_east_asia_id: None,
            font_descriptor_complex_id: None,
            snap_to_grid: true,
            letter_spacing_px,
            text_scale_x,
            enable_pair_kerning,
            font_hint,
            punctuation_language: crate::line_wrap::PunctuationLanguage::Other,
            requested_latin_east_asia_face: None,
            requested_east_asia_font_is_distinct: false,
            requested_east_asia_uses_latin_fallback: false,
            requested_same_times_east_asia: false,
            windows_substituted_ascii: false,
            fits_text_width: false,
            windows_hangul_font: None,
            joins_characters,
            has_font_features,
            fixed_ascii_metrics: std::cell::OnceCell::new(),
            monospace_metrics: std::cell::OnceCell::new(),
            fixed_cjk_metrics: std::cell::OnceCell::new(),
            fixed_east_asia_descriptor,
            fixed_east_asia_em_px,
        }
    }

    /// Resolve each slot once instead of borrowing a thread-local string cache
    /// for every glyph. Keep the lazy metadata off the hot style structure.
    #[inline]
    pub(crate) fn monospace_em_px(&self, descriptor: &str) -> Option<f64> {
        let cached = self.monospace_metrics.get_or_init(|| {
            let descriptors = [
                Rc::clone(&self.font_descriptor_east_asia),
                Rc::clone(&self.font_descriptor_latin_ascii),
                Rc::clone(&self.font_descriptor_latin_hansi),
                Rc::clone(&self.font_descriptor_complex),
            ];
            let em_px = descriptors
                .each_ref()
                .map(|descriptor| crate::line_metrics::word_monospace_em_px(descriptor));
            Rc::new(CachedMonospaceMetrics { descriptors, em_px })
        });
        for (key, em) in cached.descriptors.iter().zip(&cached.em_px) {
            if std::ptr::eq(key.as_ref(), descriptor) {
                return *em;
            }
        }
        // Public slots may have changed after initialization. Their new
        // allocations must never inherit the previous descriptor's metrics.
        crate::line_metrics::word_monospace_em_px(descriptor)
    }

    /// Cache known and unknown CJK slots. A negative lookup must not return
    /// to a thread-local descriptor cache for every glyph in proportional text.
    #[inline]
    pub(crate) fn fixed_cjk_em_px(&self, descriptor: &str) -> Option<f64> {
        self.cached_cjk_em_px(descriptor, true)
    }

    #[inline]
    pub(crate) fn observed_cjk_em_px(&self, descriptor: &str) -> Option<f64> {
        self.cached_cjk_em_px(descriptor, false)
    }

    #[inline]
    fn cjk_metrics(&self) -> &CachedCjkMetrics {
        self.fixed_cjk_metrics.get_or_init(|| {
            let descriptors = [
                Rc::clone(&self.font_descriptor_east_asia),
                Rc::clone(&self.font_descriptor_latin_ascii),
                Rc::clone(&self.font_descriptor_latin_hansi),
                Rc::clone(&self.font_descriptor_complex),
            ];
            let observed_em_px = descriptors
                .each_ref()
                .map(|descriptor| crate::line_metrics::word_fixed_east_asian_em_px(descriptor));
            let compatible_em_px = std::array::from_fn(|index| {
                self.monospace_em_px(&descriptors[index])
                    .or(observed_em_px[index])
            });
            Rc::new(CachedCjkMetrics {
                descriptors,
                proportional_japanese: Default::default(),
                observed_em_px,
                compatible_em_px,
                windows_cjk_extra_px: Default::default(),
            })
        })
    }

    #[inline(always)]
    pub(crate) fn windows_cjk_extra_px(&self, descriptor: &str, cell: usize) -> f64 {
        self.windows_cjk_advances(descriptor).cell(cell)
    }

    #[inline]
    pub(crate) fn windows_cjk_bold_extra_px(&self, descriptor: &str) -> f64 {
        match self.windows_cjk_advances(descriptor) {
            WindowsCjkAdvances::SyntheticBold(weight) => weight,
            _ => 0.0,
        }
    }

    #[inline]
    pub(crate) fn is_proportional_japanese_face(&self, descriptor: &str) -> bool {
        let cached = self.cjk_metrics();
        for (key, value) in cached.descriptors.iter().zip(&cached.proportional_japanese) {
            if std::ptr::eq(key.as_ref(), descriptor) {
                return *value.get_or_init(|| {
                    crate::line_metrics::is_proportional_japanese_face(descriptor)
                });
            }
        }
        crate::line_metrics::is_proportional_japanese_face(descriptor)
    }

    #[inline(always)]
    pub(crate) fn windows_cjk_realized_advance_px(
        &self,
        descriptor: &str,
        text: &str,
        known_cell: Option<f64>,
    ) -> (f64, f64) {
        let advances = self.windows_cjk_advances(descriptor);
        // The full-width space in MS Mincho and MS Gothic retains the
        // same synthetic weight as the surrounding ideographs.
        if text == "　" && self.monospace_em_px(descriptor).is_some() {
            if let WindowsCjkAdvances::SyntheticBold(weight) = advances {
                return (weight, 0.0);
            }
        }
        advances.realize(text, known_cell)
    }

    #[inline(always)]
    fn windows_cjk_advances(&self, descriptor: &str) -> WindowsCjkAdvances {
        let cached = self.cjk_metrics();
        let measure = || {
            WindowsCjkAdvances::from_cells(crate::line_metrics::word_windows_cjk_extra_advances_px(
                descriptor,
            ))
        };
        for (key, extra) in cached.descriptors.iter().zip(&cached.windows_cjk_extra_px) {
            if std::ptr::eq(key.as_ref(), descriptor) {
                return *extra.get_or_init(measure);
            }
        }
        // Public slot replacement must not reuse facts for the old allocation.
        measure()
    }

    #[inline]
    fn cached_cjk_em_px(&self, descriptor: &str, include_aliases: bool) -> Option<f64> {
        let cached = self.cjk_metrics();
        let values = if include_aliases {
            &cached.compatible_em_px
        } else {
            &cached.observed_em_px
        };
        for (key, em) in cached.descriptors.iter().zip(values) {
            if std::ptr::eq(key.as_ref(), descriptor) {
                return *em;
            }
        }
        include_aliases
            .then(|| crate::line_metrics::word_monospace_em_px(descriptor))
            .flatten()
            .or_else(|| crate::line_metrics::word_fixed_east_asian_em_px(descriptor))
    }

    #[inline]
    pub(crate) fn fixed_east_asia_em_px(&self) -> Option<f64> {
        if !self.enable_pair_kerning {
            return None;
        }
        if self
            .fixed_east_asia_descriptor
            .as_ref()
            .is_some_and(|descriptor| Rc::ptr_eq(descriptor, &self.font_descriptor_east_asia))
        {
            (self.fixed_east_asia_em_px > 0.0).then_some(self.fixed_east_asia_em_px)
        } else {
            // Public descriptor/kerning changes may leave missing or stale metadata.
            crate::line_metrics::word_fixed_east_asian_em_px(&self.font_descriptor_east_asia)
        }
    }

    /// Retain the descriptor allocation so pointer identity is safe across
    /// style clones. Public descriptor replacement still resolves fresh metrics.
    #[inline]
    pub(crate) fn ascii_advance_px(&self, ascii: u8) -> Option<f64> {
        // Mac paragraphs can run on a Windows-default thread. The TNR facts
        // added for Windows must not change the existing Mac host fallback.
        self.ascii_metrics()
            .filter(|metrics| {
                !matches!(
                    metrics,
                    crate::line_metrics::WordAsciiMetrics::TimesNewRoman(..)
                )
            })
            .and_then(|metrics| metrics.advance_px(ascii))
    }

    pub(crate) fn windows_requested_ascii_advance_px(&self, ascii: u8) -> Option<f64> {
        use crate::line_metrics::WordAsciiMetrics;
        self.ascii_metrics()
            .filter(|metrics| {
                matches!(
                    metrics,
                    WordAsciiMetrics::Fixed(..)
                        | WordAsciiMetrics::YuMincho(..)
                        | WordAsciiMetrics::YuMinchoBold(..)
                        | WordAsciiMetrics::TimesNewRoman(..)
                )
            })
            .and_then(|metrics| metrics.advance_px(ascii))
    }

    #[inline]
    pub(crate) fn ascii_pair_kerning_px(
        &self,
        left: u8,
        right: u8,
        modern_word_layout: bool,
    ) -> Option<f64> {
        use crate::line_metrics::WordAsciiMetrics;

        let metrics = self.ascii_metrics()?;
        // Aptos uses the full hyphen advance before 1 in pre-2013 Word layouts.
        if matches!(metrics, WordAsciiMetrics::Aptos(..))
            && [left, right] == *b"-1"
            && !modern_word_layout
        {
            return Some(0.0);
        }
        metrics.pair_kerning_px(left, right)
    }

    #[inline]
    fn ascii_metrics(&self) -> Option<crate::line_metrics::WordAsciiMetrics> {
        self.ascii_metrics_for_descriptor(&self.font_descriptor_latin_ascii)
    }

    #[inline]
    pub(crate) fn ascii_metrics_for_descriptor(
        &self,
        descriptor: &str,
    ) -> Option<crate::line_metrics::WordAsciiMetrics> {
        let cached = self.fixed_ascii_metrics.get_or_init(|| {
            let descriptors = [
                Rc::clone(&self.font_descriptor_latin_ascii),
                Rc::clone(&self.font_descriptor_east_asia),
                Rc::clone(&self.font_descriptor_latin_hansi),
                Rc::clone(&self.font_descriptor_complex),
            ];
            let mut metrics = [None; 4];
            for index in 0..descriptors.len() {
                metrics[index] = if let Some(previous) =
                    (0..index).find(|&previous| descriptors[previous] == descriptors[index])
                {
                    metrics[previous]
                } else {
                    crate::line_metrics::word_ascii_metrics(&descriptors[index])
                };
            }
            Rc::new(CachedAsciiMetrics {
                descriptors,
                metrics,
            })
        });
        for (key, metrics) in cached.descriptors.iter().zip(&cached.metrics) {
            if std::ptr::eq(key.as_ref(), descriptor) {
                return *metrics;
            }
        }
        crate::line_metrics::word_ascii_metrics(descriptor)
    }

    /// Attaches ids allocated by the measurement cache shared by the renderer.
    /// The ids are deliberately optional because `jade-docx-layout` is also used by
    /// contexts that do not have an interner.
    pub fn with_font_descriptor_ids(
        mut self,
        latin_ascii: u32,
        latin_hansi: u32,
        east_asia: u32,
        complex: u32,
    ) -> Self {
        self.font_descriptor_latin_ascii_id = Some(latin_ascii);
        self.font_descriptor_latin_hansi_id = Some(latin_hansi);
        self.font_descriptor_east_asia_id = Some(east_asia);
        self.font_descriptor_complex_id = Some(complex);
        self
    }

    pub fn descriptor_for_grapheme(&self, grapheme: &str, script: ScriptCategory) -> &str {
        self.descriptor_and_hash_for_grapheme(grapheme, script).0
    }

    /// Returns a cheap `Rc::clone` of the font descriptor for the given grapheme.
    #[inline]
    pub fn descriptor_for_grapheme_rc(&self, grapheme: &str, script: ScriptCategory) -> Rc<str> {
        let slot = self.font_slot_for_grapheme(grapheme, script);
        if self.windows_hangul_font.is_some() && slot == ResolvedFontSlot::EastAsia {
            if let Some(font) = self.hangul_fallback_for_grapheme(grapheme) {
                return Rc::clone(&font.descriptor);
            }
        }
        Rc::clone(self.descriptor_for_slot(slot))
    }

    // Keep Unicode script lookup out of ordinary font-key callers. The common
    // path checks the optional Windows fallback before entering this helper.
    #[cold]
    #[inline(never)]
    fn hangul_fallback_for_grapheme(&self, grapheme: &str) -> Option<&ScriptFallbackFont> {
        use unicode_script::{Script, UnicodeScript};
        let font = self.windows_hangul_font.as_deref()?;
        grapheme
            .chars()
            .any(|ch| ch.script() == Script::Hangul)
            .then_some(font)
    }

    pub fn descriptor_and_hash_for_grapheme(
        &self,
        grapheme: &str,
        script: ScriptCategory,
    ) -> (&str, u64) {
        let (descriptor, hash, _) = self.descriptor_key_for_grapheme(grapheme, script);
        (descriptor, hash)
    }

    /// Resolves the descriptor, its stable hash, and an optional renderer-owned
    /// measurement-cache id in one script-selection pass.
    #[inline(always)]
    pub fn descriptor_key_for_grapheme(
        &self,
        grapheme: &str,
        script: ScriptCategory,
    ) -> (&str, u64, Option<u32>) {
        let (_, descriptor, hash, id) = self.font_key_for_grapheme(grapheme, script);
        (descriptor, hash, id)
    }

    /// Resolves the font slot together with its descriptor cache key so callers
    /// can carry the already-resolved slot into later rendering stages.
    #[inline(always)]
    pub fn font_key_for_grapheme(
        &self,
        grapheme: &str,
        script: ScriptCategory,
    ) -> (ResolvedFontSlot, &str, u64, Option<u32>) {
        let slot = self.font_slot_for_grapheme(grapheme, script);
        if self.windows_hangul_font.is_some() && slot == ResolvedFontSlot::EastAsia {
            if let Some(font) = self.hangul_fallback_for_grapheme(grapheme) {
                return (slot, &font.descriptor, font.hash, None);
            }
        }
        match slot {
            ResolvedFontSlot::LatinAscii => (
                slot,
                &self.font_descriptor_latin_ascii,
                self.font_descriptor_latin_ascii_hash,
                self.font_descriptor_latin_ascii_id,
            ),
            ResolvedFontSlot::LatinHansi => (
                slot,
                &self.font_descriptor_latin_hansi,
                self.font_descriptor_latin_hansi_hash,
                self.font_descriptor_latin_hansi_id,
            ),
            ResolvedFontSlot::EastAsia => (
                slot,
                &self.font_descriptor_east_asia,
                self.font_descriptor_east_asia_hash,
                self.font_descriptor_east_asia_id,
            ),
            ResolvedFontSlot::Complex => (
                slot,
                &self.font_descriptor_complex,
                self.font_descriptor_complex_hash,
                self.font_descriptor_complex_id,
            ),
        }
    }
}

fn hash_font_descriptor(font_descriptor: &str) -> u64 {
    let mut hasher = CacheKeyHasher::default();
    font_descriptor.hash(&mut hasher);
    hasher.finish()
}

/// Applies `w:rFonts/@w:hint` to a grapheme's font slot.
///
/// The hint only settles characters whose slot is shared between scripts.
/// Basic Latin (U+0000–U+007F) always takes the `w:ascii` font (ECMA-376 Part 1
/// §17.3.2.26), so `AAAAAA` in a `w:hint="eastAsia"` run is set in Times New
/// Roman, not in the East Asian face: `system-dev-contract.docx` in Word.
#[inline]
pub fn apply_hint_to_script(
    script: ScriptCategory,
    hint: Option<&FontHint>,
    grapheme: &str,
) -> ScriptCategory {
    if script != ScriptCategory::Latin || is_ascii_grapheme(grapheme) {
        return script;
    }
    non_ascii_latin_script(hint, grapheme)
}

#[inline]
fn non_ascii_latin_script(hint: Option<&FontHint>, grapheme: &str) -> ScriptCategory {
    match hint {
        Some(FontHint::EastAsia) => ScriptCategory::EastAsia,
        Some(FontHint::Complex) => ScriptCategory::Complex,
        // Windows uses the East Asian slot for parenthesized and full-stop
        // numbers (U+2474..=U+249B) and CJK symbols (U+3200..=U+33FF).
        // A variation selector after the symbol does not change the slot.
        None if matches!(
            grapheme.as_bytes(),
            [0xe2, 0x91, 0xb4..=0xbf, ..] | [0xe2, 0x92, 0x80..=0x9b, ..] | [0xe3, 0x88..=0x8f, ..]
        ) && crate::line_metrics::word_layout_platform()
            == crate::line_metrics::WordLayoutPlatform::Windows =>
        {
            ScriptCategory::EastAsia
        }
        _ => ScriptCategory::Latin,
    }
}

/// `str::is_ascii`, which is written for long text, for one character: the
/// first byte settles nearly all of them.
#[inline]
fn is_ascii_grapheme(grapheme: &str) -> bool {
    match grapheme.as_bytes() {
        [byte] => byte.is_ascii(),
        [first, ..] => first.is_ascii() && grapheme.is_ascii(),
        [] => true,
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn windows_enclosed_cjk_and_compatibility_symbols_use_the_east_asian_font() {
        use crate::line_metrics::{
            set_word_layout_platform, word_layout_platform, WordLayoutPlatform,
        };
        let previous = word_layout_platform();
        let slot = |s: &str| apply_hint_to_script(ScriptCategory::Latin, None, s);
        set_word_layout_platform(WordLayoutPlatform::Windows);
        for symbol in [
            "⑴",
            "⒇",
            "⒈",
            "⒛",
            "㈱",
            "㈲",
            "㈪",
            "㊤",
            "㍻",
            "㎜",
            "\u{3200}",
            "\u{33ff}",
            "㈱\u{fe0f}",
        ] {
            assert_eq!(slot(symbol), ScriptCategory::EastAsia);
        }
        for latin in ["A", "9", "①", "⑳", "⒜", "→", "\u{31ff}", "\u{3400}"] {
            assert_eq!(slot(latin), ScriptCategory::Latin);
        }
        set_word_layout_platform(WordLayoutPlatform::Mac);
        assert_eq!(slot("㈱"), ScriptCategory::Latin);
        assert_eq!(slot("⑴"), ScriptCategory::Latin);
        assert_eq!(slot("⒈"), ScriptCategory::Latin);
        set_word_layout_platform(previous);
    }

    #[test]
    fn windows_hangul_fallback_is_selected_per_grapheme_and_preserves_mac() {
        use crate::line_metrics::{set_word_layout_platform, WordLayoutPlatform};
        let previous = crate::line_metrics::word_layout_platform();
        for platform in [WordLayoutPlatform::Mac, WordLayoutPlatform::Windows] {
            set_word_layout_platform(platform);
            let properties = RunProperties {
                font_family: Some("Arial".into()),
                ..Default::default()
            };
            let style = resolve_run_style_for_wrap(Some(&properties), None);
            for grapheme in ["税", "あ", "汉", "漢", "한", "글", "한"] {
                let (_, descriptor, hash, _) =
                    style.font_key_for_grapheme(grapheme, ScriptCategory::EastAsia);
                if platform == WordLayoutPlatform::Windows && ["한", "글", "한"].contains(&grapheme)
                {
                    assert!(descriptor.contains("pt 'Malgun Gothic',"), "{descriptor}");
                } else {
                    assert_eq!(descriptor, style.font_descriptor_east_asia.as_ref());
                }
                assert_eq!(hash, hash_font_descriptor(descriptor));
                assert_eq!(
                    style
                        .descriptor_for_grapheme_rc(grapheme, ScriptCategory::EastAsia)
                        .as_ref(),
                    descriptor
                );
            }
            assert_eq!(
                style.descriptor_for_grapheme("A", ScriptCategory::Latin),
                style.font_descriptor_latin_ascii.as_ref()
            );
            assert_eq!(
                style.descriptor_for_grapheme("ع", ScriptCategory::Complex),
                style.font_descriptor_complex.as_ref()
            );
        }
        set_word_layout_platform(previous);
    }

    #[test]
    fn font_family_cache_keeps_latin_and_complex_slot_requests_independent() {
        use crate::line_metrics::{set_word_layout_platform, WordLayoutPlatform};
        let previous = crate::line_metrics::word_layout_platform();
        for platform in [WordLayoutPlatform::Windows, WordLayoutPlatform::Mac] {
            set_word_layout_platform(platform);
            RESOLVED_FONT_FAMILIES_CACHE.with(|cache| cache.borrow_mut().clear());
            RESOLVED_RUN_STYLE_CACHE.with(|cache| cache.borrow_mut().clear());
            let latin = RunProperties {
                font_family: Some("Courier New".into()),
                ..Default::default()
            };
            let complex = RunProperties {
                fonts: Some(RunFonts {
                    complex: Some("Courier New".into()),
                    ..Default::default()
                }),
                ..Default::default()
            };
            // Warming a Latin request must not assign that face to the Latin
            // slot of a later request that names only a complex-script face.
            let _ = resolve_font_families(Some(&latin));
            for color in [None, Some(""), Some("#E01020")] {
                let properties = RunProperties {
                    color: color.map(Into::into),
                    ..complex.clone()
                };
                let expected = resolve_font_families_uncached(Some(&properties));
                let actual = resolve_font_families(Some(&properties));
                assert_eq!(actual.latin_ascii_stack(), expected.latin_ascii_stack());
                assert_eq!(actual.latin_hansi_stack(), expected.latin_hansi_stack());
                assert_eq!(actual.east_asia_stack(), expected.east_asia_stack());
                assert_eq!(actual.complex_stack(), expected.complex_stack());
                let expected = resolve_run_style_for_wrap(Some(&properties), None);
                assert_eq!(
                    expected.font_descriptor_latin_ascii.as_ref(),
                    actual.to_descriptor_set("", 12.0).latin_ascii()
                );
            }
        }
        set_word_layout_platform(previous);
    }

    #[test]
    fn japanese_arial_glyph_fallback_does_not_resize_a_neutral_rule() {
        use crate::line_metrics::{set_word_layout_platform, WordLayoutPlatform};
        let properties = RunProperties {
            font_size: Some(10.5),
            east_asia_language: Some("ja-JP".into()),
            fonts: Some(RunFonts {
                ascii: Some("Arial".into()),
                h_ansi: Some("Arial".into()),
                east_asia: Some("Arial".into()),
                ..RunFonts::default()
            }),
            ..RunProperties::default()
        };
        for platform in [WordLayoutPlatform::Windows, WordLayoutPlatform::Mac] {
            set_word_layout_platform(platform);
            let resolved = resolve_run_style_for_wrap(Some(&properties), None);
            assert!(resolved.font_descriptor_east_asia.contains("'MS Mincho'"));
            let rule = neutral_rule_east_asia_descriptor(&resolved, Some(&properties));
            if platform == WordLayoutPlatform::Windows {
                assert!(rule.starts_with("10.50pt Arial"), "{rule}");
                assert_ne!(rule, &*resolved.font_descriptor_east_asia);
            } else {
                assert_eq!(rule, &*resolved.font_descriptor_east_asia);
            }
            assert_eq!(
                neutral_rule_east_asia_descriptor(&resolved, None),
                &*resolved.font_descriptor_east_asia
            );
            let mut century = properties.clone();
            century.fonts.as_mut().unwrap().east_asia = Some("Century".into());
            let resolved = resolve_run_style_for_wrap(Some(&century), None);
            let rule = neutral_rule_east_asia_descriptor(&resolved, Some(&century));
            if platform == WordLayoutPlatform::Windows {
                assert!(rule.starts_with("10.50pt Century"), "{rule}");
            } else {
                assert_eq!(rule, &*resolved.font_descriptor_east_asia);
            }
        }
        set_word_layout_platform(WordLayoutPlatform::Windows);
    }

    #[test]
    fn windows_missing_latin_faces_use_available_family_and_reset_between_documents() {
        use crate::line_metrics::{set_word_layout_platform, WordLayoutPlatform};
        let previous_platform = crate::line_metrics::word_layout_platform();
        set_word_layout_platform(WordLayoutPlatform::Windows);
        set_host_font_families(Some(vec![
            "Cambria".into(),
            "Calibri".into(),
            "Arial".into(),
        ]));
        let table = |class: &str, alt: &str| {
            jade_docx_reader::FontTablePart::from_xml(&format!(
                "<w:fonts xmlns:w='w'><w:font w:name='Unavailable Fixture'><w:family w:val='{class}'/>{alt}</w:font></w:fonts>"
            )).unwrap()
        };
        let props = ascii_font("Unavailable Fixture");
        set_document_font_table(Some(&table("roman", "")));
        assert!(resolve_font_families(Some(&props))
            .latin_ascii_stack()
            .starts_with("Cambria"));
        // The same properties must be recomputed after opening another document.
        set_document_font_table(Some(&table("swiss", "")));
        assert!(resolve_font_families(Some(&props))
            .latin_ascii_stack()
            .starts_with("Calibri"));
        set_document_font_table(Some(&table("roman", "<w:altName w:val='Arial'/>")));
        assert!(resolve_font_families(Some(&props))
            .latin_ascii_stack()
            .starts_with("Arial"));
        set_host_font_families(Some(vec!["Unavailable Fixture".into(), "Cambria".into()]));
        assert!(resolve_font_families(Some(&props))
            .latin_ascii_stack()
            .starts_with("'Unavailable Fixture'"));
        set_host_font_families(Some(vec!["sans-serif".into(), "Arial".into()]));
        set_document_font_table(Some(&jade_docx_reader::FontTablePart::from_xml(
            "<w:fonts xmlns:w='w'><w:font w:name='sans-serif'><w:altName w:val='Arial'/><w:family w:val='auto'/></w:font></w:fonts>",
        ).unwrap()));
        assert!(resolve_font_families(Some(&ascii_font("sans-serif")))
            .latin_ascii_stack()
            .starts_with("Arial"));
        set_host_font_families(None);
        set_document_font_table(None);
        assert!(!resolve_font_families(Some(&props))
            .latin_ascii_stack()
            .contains("Cambria"));
        set_word_layout_platform(previous_platform);
    }

    #[test]
    fn family_substitution_preserves_mac_and_non_latin_stacks() {
        use crate::line_metrics::{set_word_layout_platform, WordLayoutPlatform};
        let previous_platform = crate::line_metrics::word_layout_platform();
        let table = jade_docx_reader::FontTablePart::from_xml(
            "<w:fonts xmlns:w='w'><w:font w:name='Unavailable Fixture'><w:family w:val='roman'/></w:font></w:fonts>"
        ).unwrap();
        set_host_font_families(Some(vec!["Cambria".into()]));
        for platform in [WordLayoutPlatform::Mac, WordLayoutPlatform::Windows] {
            set_word_layout_platform(platform);
            set_document_font_table(None);
            let original_other_scripts = normalize_font_stack(Some("Unavailable Fixture"), "Arial");
            let original_latin =
                normalize_font_stack_for_script(Some("Unavailable Fixture"), "Arial", true);
            set_document_font_table(Some(&table));
            assert_eq!(
                normalize_font_stack(Some("Unavailable Fixture"), "Arial"),
                original_other_scripts
            );
            let latin = normalize_font_stack_for_script(Some("Unavailable Fixture"), "Arial", true);
            if platform == WordLayoutPlatform::Mac {
                assert_eq!(latin, original_latin);
            } else {
                assert!(latin.starts_with("Cambria"));
                // Unknown availability keeps the primary instead of claiming it is absent.
                set_host_font_families(None);
                assert!(normalize_font_stack_for_script(
                    Some("Unavailable Fixture"),
                    "Arial",
                    true
                )
                .starts_with("'Unavailable Fixture'"));
            }
        }
        set_document_font_table(None);
        set_host_font_families(None);
        set_word_layout_platform(previous_platform);
    }

    #[test]
    fn registered_metric_compatible_substitutes_retain_requested_word_metrics() {
        use crate::line_metrics::{set_word_layout_platform, WordLayoutPlatform};
        let previous_platform = crate::line_metrics::word_layout_platform();
        set_word_layout_platform(WordLayoutPlatform::Windows);
        set_document_font_substitutions(
            std::iter::empty(),
            [("Unavailable Fixture".into(), vec!["Cambria".into()])],
        );
        set_host_font_families(Some(vec!["Jade Compatible Face".into(), "Cambria".into()]));
        set_host_font_fallbacks([HostFontFallback {
            family: "Jade Compatible Face".into(),
            substitutes: vec!["Unavailable Fixture".into()],
        }]);
        let stack = normalize_font_stack_for_script(Some("Unavailable Fixture"), "Arial", true);
        assert!(stack.starts_with("'Unavailable Fixture'"));
        assert!(stack.find("Jade Compatible Face").unwrap() < stack.find("Cambria").unwrap());
        set_document_font_table(None);
        set_host_font_families(None);
        set_host_font_fallbacks(std::iter::empty());
        set_word_layout_platform(previous_platform);
    }
    #[test]
    fn numeric_boundaries_reuse_all_slot_metrics_across_style_clones() {
        use crate::line_metrics::WORD_FIXED_ASCII_DESCRIPTOR_LOOKUPS;
        let style = ResolvedRunStyle::new(
            "11pt 'MS Mincho'",
            "11pt 'MS Mincho'",
            "12pt 'MS Gothic'",
            "11pt 'MS Mincho'",
            0.0,
            1.0,
            false,
            None,
        );
        WORD_FIXED_ASCII_DESCRIPTOR_LOOKUPS.with(|count| count.set(0));
        for _ in 0..1000 {
            assert!(style
                .ascii_metrics_for_descriptor(&style.font_descriptor_latin_ascii)
                .is_some());
            assert!(style
                .ascii_metrics_for_descriptor(&style.font_descriptor_east_asia)
                .is_some());
        }
        let clone = style.clone();
        assert!(clone
            .ascii_metrics_for_descriptor(&clone.font_descriptor_east_asia)
            .is_some());
        assert_eq!(
            WORD_FIXED_ASCII_DESCRIPTOR_LOOKUPS.with(|count| count.get()),
            2
        );
    }
    #[test]
    fn windows_cjk_advance_cache_tracks_clones_and_replaced_slots() {
        let mut style = ResolvedRunStyle::new(
            "12pt Arial",
            "italic bold 10.5pt 'MS Mincho'",
            "bold 12pt 'MS Mincho'",
            "bold 20pt 'Yu Mincho'",
            0.0,
            1.0,
            false,
            None,
        );
        assert_eq!(
            style.windows_cjk_extra_px(&style.font_descriptor_east_asia, 0),
            12.0 / 0.75 / 256.0
        );
        let original = style.clone();
        for replacement in [
            "12pt 'MS Mincho'",
            "10.5pt 'MS Mincho'",
            "bold 40pt 'MS Mincho'",
            "bold 12pt 'Yu Mincho'",
        ] {
            style.font_descriptor_east_asia = Rc::from(replacement);
            for current in [&style, &original] {
                for descriptor in [
                    &current.font_descriptor_latin_ascii,
                    &current.font_descriptor_latin_hansi,
                    &current.font_descriptor_east_asia,
                    &current.font_descriptor_complex,
                ] {
                    for cell in 0..3 {
                        assert_eq!(
                            current.windows_cjk_extra_px(descriptor, cell),
                            crate::line_metrics::word_windows_cjk_extra_advances_px(descriptor)
                                [cell]
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn japanese_face_facts_follow_the_current_descriptor_after_cloning() {
        let mut style = ResolvedRunStyle::new(
            "12pt Arial",
            "12pt Arial",
            "12pt 'MS PMincho'",
            "12pt Arial",
            0.0,
            1.0,
            false,
            None,
        );
        assert!(style.is_proportional_japanese_face(&style.font_descriptor_east_asia));
        let original = style.clone();
        style.font_descriptor_east_asia = Rc::from("bold 12pt 'MS Mincho'");
        for run in [&original, &style] {
            let face = &run.font_descriptor_east_asia;
            assert_eq!(
                run.is_proportional_japanese_face(face),
                crate::line_metrics::is_proportional_japanese_face(face)
            );
            assert_eq!(
                run.windows_cjk_bold_extra_px(face),
                crate::line_metrics::word_windows_cjk_synthetic_bold_extra_advance_px(face)
            );
        }
    }

    #[test]
    fn fixed_cjk_slot_cache_preserves_negative_results_and_slot_replacement() {
        let mut style = ResolvedRunStyle::new(
            "12pt Arial",
            "12pt Arial",
            "12pt 'MS PMincho'",
            "12pt Arial",
            0.0,
            1.0,
            false,
            None,
        );
        assert_eq!(
            style.fixed_cjk_em_px(&style.font_descriptor_east_asia),
            None
        );
        assert_eq!(
            style.fixed_cjk_em_px(&style.font_descriptor_east_asia),
            None
        );
        style.font_descriptor_east_asia = Rc::from("10.5pt 'MS Mincho'");
        assert_eq!(
            style.fixed_cjk_em_px(&style.font_descriptor_east_asia),
            Some(14.0)
        );
        style.font_descriptor_east_asia = Rc::from("20pt 'Yu Mincho'");
        assert_eq!(
            style.fixed_cjk_em_px(&style.font_descriptor_east_asia),
            Some(80.0 / 3.0)
        );
        style.font_descriptor_east_asia = Rc::from("12pt 'Yu Gothic'");
        assert_eq!(
            style.fixed_cjk_em_px(&style.font_descriptor_east_asia),
            (crate::line_metrics::word_layout_platform()
                == crate::line_metrics::WordLayoutPlatform::Windows)
                .then_some(16.0)
        );
    }
    use super::*;
    use jade_docx_reader::document::RunFonts;
    use std::hint::black_box;
    use std::time::Instant;

    proptest::proptest! {
        #[test]
        fn monospace_metrics_follow_slot_replacement_and_cloning(
            operations in proptest::collection::vec((0u8..4, 0u8..8, 0u16..100, proptest::bool::ANY), 1..200)
        ) {
            let families = ["Calibri", "MS Mincho", "MS Gothic", "MS PMincho",
                "ＭＳ 明朝", "MS UI Gothic", "ＭＳ ゴシック", "Yu Mincho"];
            let mut style = ResolvedRunStyle::new(
                "11pt 'Calibri'", "10.5pt 'MS Mincho'", "12pt 'MS Gothic'",
                "10.5pt 'MS PMincho'", 0.0, 1.0, true, None,
            );
            // Populate before cloning: mutations must not contaminate a clone.
            style.monospace_em_px(&style.font_descriptor_east_asia);
            let original = style.clone();
            for (slot, family, size, mutate) in operations {
                if mutate {
                    let descriptor = Rc::from(format!("{size}pt '{}'", families[family as usize]));
                    match slot {
                        0 => style.font_descriptor_latin_ascii = descriptor,
                        1 => style.font_descriptor_latin_hansi = descriptor,
                        2 => style.font_descriptor_east_asia = descriptor,
                        _ => style.font_descriptor_complex = descriptor,
                    }
                }
                for current in [&style, &original] {
                    for descriptor in [&current.font_descriptor_latin_ascii,
                        &current.font_descriptor_latin_hansi, &current.font_descriptor_east_asia,
                        &current.font_descriptor_complex] {
                        proptest::prop_assert_eq!(current.monospace_em_px(descriptor),
                            crate::line_metrics::word_monospace_em_px(descriptor));
                    }
                }
            }
        }
    }

    #[test]
    fn monospace_metrics_reuse_resolved_slots_including_misses() {
        use crate::line_metrics::WORD_MONOSPACE_DESCRIPTOR_PARSES;
        let style = ResolvedRunStyle::new(
            "11pt 'Calibri'",
            "10.5pt 'MS Mincho'",
            "12pt 'MS Gothic'",
            "10.5pt 'MS PMincho'",
            0.0,
            1.0,
            true,
            None,
        );
        crate::line_metrics::word_monospace_em_px("1pt 'cache reset face'");
        WORD_MONOSPACE_DESCRIPTOR_PARSES.with(|count| count.set(0));
        for _ in 0..1000 {
            for (descriptor, expected) in [
                (&style.font_descriptor_latin_ascii, None),
                (&style.font_descriptor_latin_hansi, Some(14.0)),
                (&style.font_descriptor_east_asia, Some(16.0)),
                (&style.font_descriptor_complex, None),
            ] {
                assert_eq!(style.monospace_em_px(descriptor), expected);
            }
        }
        assert_eq!(
            WORD_MONOSPACE_DESCRIPTOR_PARSES.with(std::cell::Cell::get),
            4
        );
    }

    #[test]
    fn noto_jp_ascii_metrics_keep_known_pdf_widths_and_unobserved_faces() {
        for family in ["Noto Sans JP", "NotoSansJP"] {
            let face = format!("10.50pt '{family}', sans-serif");
            let style = ResolvedRunStyle::new(
                face.as_str(),
                face.as_str(),
                face.as_str(),
                face.as_str(),
                0.0,
                1.0,
                false,
                None,
            );
            for (character, units) in [(b'2', 555.0), (b'(', 338.0), (b',', 278.0), (b' ', 224.0)] {
                let advance = style
                    .ascii_advance_px(character)
                    .expect("Noto JP requested width");
                assert!((advance - 14.0 * units / 1000.0).abs() < 1e-9);
            }
            assert_eq!(style.ascii_advance_px(b'A'), None);
            for other_face in [
                format!("bold {face}"),
                format!("italic {face}"),
                "10.50pt 'Unknown Sans'".into(),
            ] {
                let mut other = style.clone();
                other.font_descriptor_latin_ascii = Rc::from(other_face);
                assert_eq!(other.ascii_advance_px(b'2'), None);
            }
            let mut latin_noto = style.clone();
            latin_noto.font_descriptor_latin_ascii = Rc::from("10.50pt 'Noto Sans'");
            assert_eq!(
                latin_noto.ascii_advance_px(b'2'),
                Some(14.0 * 1128.0 / 2048.0)
            );
            assert_eq!(latin_noto.ascii_advance_px(b'A'), None);
        }
    }

    #[test]
    fn fixed_ascii_metrics_follow_cloned_styles_and_replaced_descriptors() {
        let face = "10.50pt 'MS Mincho', serif";
        let style = ResolvedRunStyle::new(face, face, face, face, 0.0, 1.0, false, None);
        assert_eq!(style.ascii_advance_px(b'H'), Some(7.0));
        let mut clone = style.clone();
        clone.font_descriptor_latin_ascii = Rc::from("11.00pt 'Times New Roman', serif");
        assert_eq!(clone.ascii_advance_px(b'H'), None);
        clone.font_descriptor_latin_ascii = Rc::from("12.00pt 'MS Mincho', serif");
        assert_eq!(clone.ascii_advance_px(b'H'), Some(8.0));
        clone.font_descriptor_latin_ascii = Rc::from("10.50pt 'Yu Mincho', serif");
        assert_eq!(clone.ascii_advance_px(b'H'), Some(14.0 * 1686.0 / 2048.0));
        assert_eq!(clone.ascii_advance_px(b'q'), None);
        assert_eq!(style.ascii_advance_px(b'H'), Some(7.0));
    }

    #[test]
    fn document_alt_names_extend_the_stack_and_reset_invalidates_caches() {
        let props = RunProperties {
            fonts: Some(RunFonts {
                ascii: Some("HGP創英角ﾎﾟｯﾌﾟ体".into()),
                ..RunFonts::default()
            }),
            ..RunProperties::default()
        };

        set_document_font_alt_names([(
            "HGP創英角ﾎﾟｯﾌﾟ体".to_string(),
            vec!["HGPSoeiKakupoptai".to_string()],
        )]);
        let resolved = resolve_font_families(Some(&props));
        assert!(
            resolved.latin_ascii_stack().contains("HGPSoeiKakupoptai"),
            "the fontTable alt name must join the stack: {}",
            resolved.latin_ascii_stack()
        );
        let primary_at = resolved
            .latin_ascii_stack()
            .find("HGP創英角ﾎﾟｯﾌﾟ体")
            .expect("primary");
        let alt_at = resolved
            .latin_ascii_stack()
            .find("HGPSoeiKakupoptai")
            .expect("alt");
        assert!(
            primary_at < alt_at,
            "the primary face stays first; the alt name is its fallback"
        );

        // Loading the next document resets the registry, and the cached stack
        // for the same run properties must not leak the previous document's
        // alt names.
        set_document_font_alt_names(std::iter::empty());
        let resolved = resolve_font_families(Some(&props));
        assert!(
            !resolved.latin_ascii_stack().contains("HGPSoeiKakupoptai"),
            "a cleared registry must invalidate cached stacks: {}",
            resolved.latin_ascii_stack()
        );
    }

    #[test]
    fn mac_word_sets_a_missing_face_in_its_substitute() {
        use crate::line_metrics::{set_word_layout_platform, WordLayoutPlatform};
        let props = |family: &str| RunProperties {
            fonts: Some(RunFonts {
                ascii: Some(family.into()),
                h_ansi: Some(family.into()),
                east_asia: Some(family.into()),
                ..RunFonts::default()
            }),
            ..RunProperties::default()
        };
        let first = |stack: &str| {
            stack
                .split(',')
                .next()
                .unwrap()
                .trim_matches('\'')
                .to_string()
        };
        set_document_font_alt_names([("sans-serif".to_string(), vec!["Arial".to_string()])]);
        set_word_layout_platform(WordLayoutPlatform::Mac);
        for (requested, latin, east_asia) in [
            ("sans-serif", "Arial", "Arial"),
            (
                "Times New Roman;Times;serif",
                "Times New Roman",
                "Yu Gothic",
            ),
        ] {
            let resolved = resolve_font_families(Some(&props(requested)));
            assert_eq!(first(resolved.latin_ascii_stack()), latin, "{requested}");
            assert_eq!(first(resolved.east_asia_stack()), east_asia, "{requested}");
        }
        // Otherwise a Japanese name asks for Yu Gothic, whatever character set
        // and family the font table gives the face.
        let table = |name: &str, charset: &str, family: &str| {
            jade_docx_reader::FontTablePart::from_xml(&format!(
                "<w:fonts xmlns:w='w'><w:font w:name='{name}'><w:charset w:val='{charset}'/><w:family w:val='{family}'/></w:font></w:fonts>"
            ))
            .unwrap()
        };
        for (name, charset, family, latin, east_asia) in [
            ("日本語書体", "80", "roman", "Yu Gothic", "Yu Gothic"),
            ("日本語書体", "00", "roman", "Yu Gothic", "Yu Gothic"),
            (
                "游明朝体 ミディアム",
                "01",
                "roman",
                "Yu Gothic",
                "Yu Gothic",
            ),
            (
                "ヒラギノ角ゴ Pro W3",
                "00",
                "swiss",
                "Yu Gothic",
                "Yu Gothic",
            ),
            (
                "Missing Face",
                "00",
                "roman",
                "Missing Face",
                "Missing Face",
            ),
            ("Century", "00", "roman", "Century", "MS Mincho"),
        ] {
            set_document_font_table(Some(&table(name, charset, family)));
            let resolved = resolve_font_families(Some(&props(name)));
            let case = format!("{name} {charset} {family}");
            assert_eq!(first(resolved.latin_ascii_stack()), latin, "{case}");
            assert_eq!(first(resolved.east_asia_stack()), east_asia, "{case}");
        }
        // A face Word has stays, whatever its alternative name is.
        set_document_font_alt_names([("Verdana".to_string(), vec!["Arial".to_string()])]);
        let resolved = resolve_font_families(Some(&props("Verdana")));
        assert_eq!(first(resolved.latin_ascii_stack()), "Verdana");
        set_document_font_alt_names(std::iter::empty());
        set_word_layout_platform(WordLayoutPlatform::Windows);
    }

    fn ascii_font(name: &str) -> RunProperties {
        RunProperties {
            fonts: Some(RunFonts {
                ascii: Some(name.into()),
                ..RunFonts::default()
            }),
            ..RunProperties::default()
        }
    }

    fn stack_position(stack: &str, name: &str) -> usize {
        stack
            .find(name)
            .unwrap_or_else(|| panic!("{name} missing from {stack}"))
    }

    #[test]
    fn hiragino_japanese_face_names_resolve_to_their_installed_english_alias() {
        for (requested, alias) in [
            ("ヒラギノ角ゴ ProN W3", "Hiragino Kaku Gothic ProN W3"),
            ("ヒラギノ角ゴ ProN W6", "Hiragino Kaku Gothic ProN W6"),
        ] {
            let props = RunProperties {
                font_family: Some(requested.into()),
                ..RunProperties::default()
            };
            let resolved = resolve_font_families(Some(&props));
            let stack = resolved.latin_ascii_stack();
            assert!(stack.contains(alias), "{stack}");
            assert!(stack_position(stack, requested) < stack_position(stack, alias));
        }
    }

    #[test]
    fn host_font_fallback_follows_the_word_font_before_platform_substitutes() {
        set_host_font_fallbacks([HostFontFallback {
            family: "Jade Word Fallback Yu Mincho".into(),
            substitutes: vec!["Yu Mincho".into(), "游明朝".into()],
        }]);
        for requested in ["游明朝", "Yu Mincho"] {
            let resolved = resolve_font_families(Some(&ascii_font(requested)));
            let stack = resolved.latin_ascii_stack();
            let fallback = stack_position(stack, "'Jade Word Fallback Yu Mincho'");
            // An installed Yu Mincho, under either name, keeps priority.
            assert!(stack_position(stack, requested) < fallback, "{stack}");
            assert!(stack_position(stack, "'Yu Mincho'") < fallback, "{stack}");
            // The metric-compatible stand-in beats platform look-alikes,
            // including macOS's own YuMincho (游明朝体), which paginates
            // differently from Word's Yu Mincho.
            assert!(fallback < stack_position(stack, "YuMincho"), "{stack}");
            assert!(
                fallback < stack_position(stack, "'Hiragino Mincho ProN W3'"),
                "{stack}"
            );
            assert_eq!(stack.matches("Jade Word Fallback").count(), 1, "{stack}");
        }

        set_host_font_fallbacks(std::iter::empty());
        let resolved = resolve_font_families(Some(&ascii_font("游明朝")));
        assert!(
            !resolved.latin_ascii_stack().contains("Jade Word Fallback"),
            "clearing the fallbacks must invalidate cached stacks: {}",
            resolved.latin_ascii_stack()
        );
    }

    #[test]
    fn host_font_fallback_stays_out_of_other_word_fonts() {
        set_host_font_fallbacks([HostFontFallback {
            family: "Jade Word Fallback Yu Mincho".into(),
            substitutes: vec!["Yu Mincho".into(), "游明朝".into()],
        }]);
        // MS Mincho's alias stack names Yu Mincho as a late substitute; the
        // Yu Mincho stand-in was not measured for MS Mincho text.
        let resolved = resolve_font_families(Some(&ascii_font("ＭＳ 明朝")));
        assert!(resolved.latin_ascii_stack().contains("'Yu Mincho'"));
        assert!(
            !resolved.latin_ascii_stack().contains("Jade Word Fallback"),
            "{}",
            resolved.latin_ascii_stack()
        );
        set_host_font_fallbacks(std::iter::empty());
    }

    #[test]
    fn host_font_fallback_applies_through_document_alt_names() {
        set_host_font_fallbacks([HostFontFallback {
            family: "Jade Word Fallback Yu Mincho".into(),
            substitutes: vec!["Yu Mincho".into(), "游明朝".into()],
        }]);
        set_document_font_alt_names([("Custom Body".to_string(), vec!["游明朝".to_string()])]);
        let resolved = resolve_font_families(Some(&ascii_font("Custom Body")));
        let stack = resolved.latin_ascii_stack();
        assert!(
            stack_position(stack, "游明朝")
                < stack_position(stack, "'Jade Word Fallback Yu Mincho'"),
            "{stack}"
        );
        set_document_font_alt_names(std::iter::empty());
        set_host_font_fallbacks(std::iter::empty());
    }

    #[test]
    fn resolve_font_families_distinguishes_ascii_and_hansi() {
        let props = RunProperties {
            fonts: Some(RunFonts {
                ascii: Some("AsciiFont".into()),
                h_ansi: Some("AnsiFont".into()),
                ..RunFonts::default()
            }),
            ..RunProperties::default()
        };

        let resolved = resolve_font_families(Some(&props));
        assert!(
            resolved.latin_ascii_stack().contains("AsciiFont"),
            "expected ascii font stack to include AsciiFont: {}",
            resolved.latin_ascii_stack()
        );
        assert!(
            resolved.latin_hansi_stack().contains("AnsiFont"),
            "expected hAnsi font stack to include AnsiFont: {}",
            resolved.latin_hansi_stack()
        );
    }

    #[test]
    fn run_grid_opt_out_changes_cached_style_without_removing_tracking() {
        let mut props = RunProperties::default();
        let on = resolve_run_style_for_wrap(Some(&props), Some(3.0));
        props.snap_to_grid = Some(false);
        let off = resolve_run_style_for_wrap(Some(&props), Some(3.0));
        assert!(on.snap_to_grid);
        assert!(!off.snap_to_grid);
        assert_eq!(on.letter_spacing_px, 3.0);
        assert_eq!(off.letter_spacing_px, 0.0);
        props.char_spacing = Some(1.5);
        let tracked = resolve_run_style_for_wrap(Some(&props), Some(3.0));
        assert!(!tracked.snap_to_grid);
        assert_eq!(tracked.letter_spacing_px, 2.0);
    }

    #[test]
    fn times_japanese_paint_fallback_keeps_authored_script_spacing_identity() {
        use crate::line_metrics::{
            set_word_layout_platform, word_layout_platform, WordLayoutPlatform,
        };
        let previous = word_layout_platform();
        for platform in [WordLayoutPlatform::Windows, WordLayoutPlatform::Mac] {
            set_word_layout_platform(platform);
            for language in [None, Some("ja-JP"), Some("en-US")] {
                let properties = RunProperties {
                    fonts: Some(RunFonts {
                        ascii: Some("Times New Roman".into()),
                        h_ansi: Some("Times New Roman".into()),
                        east_asia: Some("Times New Roman".into()),
                        ..Default::default()
                    }),
                    east_asia_language: language.map(Into::into),
                    ..Default::default()
                };
                let families = resolve_font_families(Some(&properties));
                assert!(families.east_asia_stack().starts_with("'MS Mincho'"),"{platform:?}/{language:?}: Japanese must use the original Word MS Mincho paint face");
                let style = resolve_run_style_for_wrap(Some(&properties), None);
                assert!(style.has_same_requested_times_east_asia());
                assert!(!style.has_distinct_requested_east_asia_font());
                assert!(!style.uses_requested_latin_east_asia_fallback());
            }
        }
        set_word_layout_platform(previous);
    }

    #[test]
    fn requested_script_slots_survive_identical_windows_cjk_fallback() {
        use crate::line_metrics::{set_word_layout_platform, WordLayoutPlatform};
        let previous = crate::line_metrics::word_layout_platform();
        set_word_layout_platform(WordLayoutPlatform::Windows);
        for hint in [None, Some(FontHint::EastAsia), Some(FontHint::Default)] {
            let mut styles = Vec::new();
            for east in ["Arial", "MS Mincho"] {
                let properties = RunProperties {
                    fonts: Some(RunFonts {
                        ascii: Some("Arial".into()),
                        h_ansi: Some("Arial".into()),
                        east_asia: Some(east.into()),
                        hint: hint.clone(),
                        ..RunFonts::default()
                    }),
                    east_asia_language: Some("ja-JP".into()),
                    ..RunProperties::default()
                };
                let style = resolve_run_style_for_wrap(Some(&properties), None);
                assert_eq!(
                    style.has_distinct_requested_east_asia_font(),
                    east != "Arial"
                );
                assert_eq!(
                    style.clone().has_distinct_requested_east_asia_font(),
                    east != "Arial"
                );
                styles.push(style);
            }
            assert_eq!(
                styles[0].font_descriptor_east_asia,
                styles[1].font_descriptor_east_asia
            );
        }
        set_word_layout_platform(previous);
    }

    #[test]
    fn windows_gothic_names_select_ms_gothic_after_document_alternates() {
        use crate::line_metrics::{set_word_layout_platform, WordLayoutPlatform};

        let previous = crate::line_metrics::word_layout_platform();
        set_word_layout_platform(WordLayoutPlatform::Windows);
        set_host_font_families(Some(vec![
            "MS Gothic".into(),
            "Yu Gothic".into(),
            "MS Mincho".into(),
        ]));
        for name in ["ｺﾞｼｯｸ", "ゴシック"] {
            let props = RunProperties {
                fonts: Some(RunFonts {
                    east_asia: Some(name.into()),
                    ..RunFonts::default()
                }),
                east_asia_language: Some("ja-JP".into()),
                ..RunProperties::default()
            };
            let family = || resolve_font_families(Some(&props));
            assert_eq!(
                word_windows_substitute_family(name, true).as_deref(),
                Some("MS Gothic"),
                "{name}"
            );
            assert!(
                family().east_asia_stack().starts_with("'MS Gothic'"),
                "{name}: {}",
                family().east_asia_stack()
            );
            set_document_font_alt_names([(name.to_owned(), vec!["MS Mincho".into()])]);
            assert!(family().east_asia_stack().starts_with("'MS Mincho'"));
            set_document_font_alt_names(std::iter::empty());
        }
        set_host_font_families(Some(vec!["Yu Gothic".into()]));
        assert_eq!(
            word_windows_substitute_family("ゴシック", true).as_deref(),
            Some("Yu Gothic")
        );
        set_host_font_families(None);
        set_word_layout_platform(previous);
    }

    #[test]
    fn windows_ms_font_alias_cjk_selection_preserves_mac_family_names() {
        use crate::line_metrics::{
            set_word_layout_platform, word_layout_platform, WordLayoutPlatform,
        };
        let previous = word_layout_platform();
        for platform in [WordLayoutPlatform::Windows, WordLayoutPlatform::Mac] {
            set_word_layout_platform(platform);
            for name in ["Mincho", "MS-Mincho", "MS-Gothic"] {
                let properties = RunProperties {
                    fonts: Some(RunFonts {
                        ascii: Some(name.into()),
                        h_ansi: Some(name.into()),
                        east_asia: Some(name.into()),
                        ..RunFonts::default()
                    }),
                    east_asia_language: Some("ja-JP".into()),
                    ..RunProperties::default()
                };
                let families = resolve_font_families(Some(&properties));
                let descriptor = families.to_descriptor_set("", 10.5).east_asia;
                let metrics =
                    crate::line_metrics::word_east_asian_font_vertical_metrics_px(&descriptor);
                match platform {
                    WordLayoutPlatform::Windows => {
                        assert!(families.east_asia_stack().starts_with("'MS Mincho'"));
                        assert_eq!(metrics, Some((14.109375, 4.046875)));
                    }
                    WordLayoutPlatform::Mac => {
                        assert!(families.east_asia_stack().starts_with(name));
                        let expected = (name == "Mincho").then_some((14.109375, 4.046875));
                        assert_eq!(metrics, expected);
                    }
                }
            }
        }
        set_word_layout_platform(previous);
    }

    #[test]
    fn calibri_japanese_fallback_preserves_requested_spacing_and_neutral_rules() {
        use crate::line_metrics::{set_word_layout_platform, WordLayoutPlatform};
        let previous = crate::line_metrics::word_layout_platform();
        for platform in [WordLayoutPlatform::Windows, WordLayoutPlatform::Mac] {
            set_word_layout_platform(platform);
            for east in ["Arial", "Calibri", "MS Mincho"] {
                let properties = RunProperties {
                    fonts: Some(RunFonts {
                        ascii: Some("Calibri".into()),
                        h_ansi: Some("Calibri".into()),
                        east_asia: Some(east.into()),
                        ..RunFonts::default()
                    }),
                    east_asia_language: Some("ja-JP".into()),
                    ..RunProperties::default()
                };
                let style = resolve_run_style_for_wrap(Some(&properties), None);
                assert!(style.font_descriptor_east_asia.contains("'MS Mincho'"));
                assert_eq!(
                    style.uses_requested_latin_east_asia_fallback(),
                    east != "MS Mincho"
                );
                let rule = neutral_rule_east_asia_descriptor(&style, Some(&properties));
                if platform == WordLayoutPlatform::Windows && east != "MS Mincho" {
                    assert!(rule.contains(east));
                    assert!(!rule.starts_with(&*style.font_descriptor_east_asia));
                } else {
                    assert_eq!(rule.as_ref(), style.font_descriptor_east_asia.as_ref());
                }
            }
        }
        set_word_layout_platform(WordLayoutPlatform::Windows);
        for language in ["zh-TW", "ko-KR"] {
            let properties = RunProperties {
                fonts: Some(RunFonts {
                    east_asia: Some("Calibri".into()),
                    ..RunFonts::default()
                }),
                east_asia_language: Some(language.into()),
                ..RunProperties::default()
            };
            assert!(resolve_font_families(Some(&properties))
                .east_asia_stack()
                .starts_with("'MS Mincho'"));
        }
        set_word_layout_platform(previous);
    }

    #[test]
    fn resolve_run_style_carries_font_hint() {
        let props = RunProperties {
            fonts: Some(RunFonts {
                hint: Some(FontHint::EastAsia),
                ..RunFonts::default()
            }),
            ..RunProperties::default()
        };

        let style = resolve_run_style_for_wrap(Some(&props), None);
        assert_eq!(style.font_hint, Some(FontHint::EastAsia));
    }

    #[test]
    fn unkerned_style_does_not_parse_or_retain_fixed_cjk_metadata() {
        use crate::line_metrics::WORD_FIXED_CJK_DESCRIPTOR_PARSES;
        WORD_FIXED_CJK_DESCRIPTOR_PARSES.with(|count| count.set(0));
        let descriptor: Rc<str> = Rc::from("10.50pt 'MS Mincho', serif");
        let mut style = ResolvedRunStyle::new(
            Rc::clone(&descriptor),
            Rc::clone(&descriptor),
            Rc::clone(&descriptor),
            Rc::clone(&descriptor),
            0.0,
            1.0,
            false,
            None,
        );
        assert_eq!(
            WORD_FIXED_CJK_DESCRIPTOR_PARSES.with(|count| count.get()),
            0
        );
        assert_eq!(Rc::strong_count(&descriptor), 5);
        let clone = style.clone();
        assert_eq!(Rc::strong_count(&descriptor), 9);
        assert_eq!(clone.fixed_east_asia_em_px(), None);
        assert_eq!(
            WORD_FIXED_CJK_DESCRIPTOR_PARSES.with(|count| count.get()),
            0
        );
        drop(clone);
        // Public flag changes must still resolve current metadata safely.
        style.enable_pair_kerning = true;
        assert_eq!(style.fixed_east_asia_em_px(), Some(14.0));
        style.font_descriptor_east_asia = Rc::from("12.00pt 'Yu Mincho', serif");
        assert_eq!(style.fixed_east_asia_em_px(), Some(16.0));
        assert_eq!(
            WORD_FIXED_CJK_DESCRIPTOR_PARSES.with(|count| count.get()),
            2
        );
        style.enable_pair_kerning = false;
        assert_eq!(style.fixed_east_asia_em_px(), None);
        assert_eq!(
            WORD_FIXED_CJK_DESCRIPTOR_PARSES.with(|count| count.get()),
            2
        );
    }

    #[test]
    fn resolve_run_style_applies_text_scale_and_kerning_threshold() {
        let props = RunProperties {
            font_size: Some(12.0),
            text_scale: Some(125.0),
            kerning: Some(11.0),
            ..RunProperties::default()
        };

        let style = resolve_run_style_for_wrap(Some(&props), None);
        assert!((style.text_scale_x - 1.25).abs() < 1e-9);
        assert!(style.enable_pair_kerning);

        let small_props = RunProperties {
            font_size: Some(10.0),
            kerning: Some(11.0),
            ..RunProperties::default()
        };
        let small_style = resolve_run_style_for_wrap(Some(&small_props), None);
        assert!(!small_style.enable_pair_kerning);
    }

    /// Word 16.0.19127.20936 for Windows: the small capitals of a 12pt run are
    /// 9.5pt, and those of its 8pt Times New Roman superscript 6.5pt.
    #[test]
    fn windows_small_capitals_are_reduced_from_the_size_the_run_is_drawn_at() {
        use crate::line_metrics::{
            set_word_layout_platform, word_layout_platform, WordLayoutPlatform,
        };
        let saved = word_layout_platform();
        set_word_layout_platform(WordLayoutPlatform::Windows);
        let descriptor = |baseline: Option<&str>, reduced: bool| {
            let props = RunProperties {
                font_family: Some("Times New Roman".into()),
                font_size: Some(12.0),
                baseline: baseline.map(Into::into),
                small_caps: Some(true),
                small_caps_reduced: reduced,
                ..RunProperties::default()
            };
            resolve_run_style_for_wrap(Some(&props), None)
                .font_descriptor_latin_ascii
                .to_string()
        };
        let plain = descriptor(None, false);
        let reduced = descriptor(None, true);
        let script = descriptor(Some("superscript"), false);
        let reduced_script = descriptor(Some("superscript"), true);
        set_word_layout_platform(saved);
        assert!(plain.contains("12.00pt"), "{plain}");
        assert!(reduced.contains("9.50pt"), "{reduced}");
        assert!(script.contains("8.00pt"), "{script}");
        assert!(reduced_script.contains("6.50pt"), "{reduced_script}");
    }

    #[test]
    fn resolved_style_routes_measure_cache_ids_with_font_selection() {
        let style = ResolvedRunStyle::new(
            "ascii",
            "hansi",
            "east-asia",
            "complex",
            0.0,
            1.0,
            false,
            None,
        )
        .with_font_descriptor_ids(11, 22, 33, 44);

        assert_eq!(
            style.descriptor_key_for_grapheme("A", ScriptCategory::Latin),
            ("ascii", style.font_descriptor_latin_ascii_hash, Some(11))
        );
        assert_eq!(
            style.descriptor_key_for_grapheme("é", ScriptCategory::Latin),
            ("hansi", style.font_descriptor_latin_hansi_hash, Some(22))
        );
        assert_eq!(
            style.descriptor_key_for_grapheme("漢", ScriptCategory::EastAsia),
            ("east-asia", style.font_descriptor_east_asia_hash, Some(33))
        );
        assert_eq!(
            style.descriptor_key_for_grapheme("ش", ScriptCategory::Complex),
            ("complex", style.font_descriptor_complex_hash, Some(44))
        );
        assert_eq!(
            style.font_slot_for_grapheme("A", ScriptCategory::Latin),
            ResolvedFontSlot::LatinAscii
        );
        assert_eq!(
            style.font_slot_for_grapheme("é", ScriptCategory::Latin),
            ResolvedFontSlot::LatinHansi
        );
        assert_eq!(
            style
                .descriptor_for_slot(ResolvedFontSlot::EastAsia)
                .as_ref(),
            "east-asia"
        );

        let hinted = ResolvedRunStyle {
            font_hint: Some(FontHint::EastAsia),
            ..style
        };
        // The hint settles shared-range Latin only; Basic Latin keeps ascii.
        assert_eq!(
            hinted.descriptor_key_for_grapheme("é", ScriptCategory::Latin),
            ("east-asia", hinted.font_descriptor_east_asia_hash, Some(33))
        );
        assert_eq!(
            hinted.font_slot_for_grapheme("é", ScriptCategory::Latin),
            ResolvedFontSlot::EastAsia
        );
        assert_eq!(
            hinted.font_slot_for_grapheme("A", ScriptCategory::Latin),
            ResolvedFontSlot::LatinAscii
        );
    }

    #[test]
    fn mac_japanese_noto_sans_uses_word_cjk_fallback_without_changing_latin() {
        use crate::line_metrics::{set_word_layout_platform, WordLayoutPlatform};
        let mut props = RunProperties {
            fonts: Some(RunFonts {
                ascii: Some("Noto Sans".into()),
                h_ansi: Some("Noto Sans".into()),
                east_asia: Some("Noto Sans".into()),
                ..RunFonts::default()
            }),
            east_asia_language: Some("ja-JP".into()),
            ..RunProperties::default()
        };
        set_word_layout_platform(WordLayoutPlatform::Windows);
        let windows = resolve_run_style_for_wrap(Some(&props), None);
        assert!(windows.font_descriptor_east_asia.contains("'Noto Sans'"));
        set_word_layout_platform(WordLayoutPlatform::Mac);
        let mac = resolve_run_style_for_wrap(Some(&props), None);
        assert!(mac
            .font_descriptor_latin_ascii
            .starts_with("12.00pt 'Noto Sans'"));
        assert!(mac
            .font_descriptor_east_asia
            .starts_with("12.00pt 'MS Mincho'"));
        props.east_asia_language = Some("zh-CN".into());
        let chinese = resolve_run_style_for_wrap(Some(&props), None);
        assert!(chinese
            .font_descriptor_east_asia
            .starts_with("12.00pt 'Noto Sans'"));
        props.fonts.as_mut().unwrap().east_asia = Some("Noto Sans JP".into());
        props.east_asia_language = Some("ja-JP".into());
        let jp = resolve_run_style_for_wrap(Some(&props), None);
        assert!(jp
            .font_descriptor_east_asia
            .starts_with("12.00pt 'Noto Sans JP'"));
        set_word_layout_platform(WordLayoutPlatform::Windows);
    }

    #[test]
    fn resolve_font_families_expands_noto_sans_locale_aliases() {
        let props = RunProperties {
            fonts: Some(RunFonts {
                ascii: Some("Noto Sans".into()),
                h_ansi: Some("Noto Sans".into()),
                east_asia: Some("Noto Sans".into()),
                ..RunFonts::default()
            }),
            ..RunProperties::default()
        };

        let resolved = resolve_font_families(Some(&props));
        assert!(
            resolved.latin_ascii_stack().contains("'Noto Sans JP'"),
            "expected ascii stack to include Noto Sans JP alias: {}",
            resolved.latin_ascii_stack()
        );
        assert!(
            resolved.east_asia_stack().contains("'Noto Sans KR'"),
            "expected east Asia stack to include Noto Sans KR alias: {}",
            resolved.east_asia_stack()
        );
        assert!(
            resolved.east_asia_stack().contains("'Noto Sans CJK SC'"),
            "expected east Asia stack to include Noto Sans CJK SC alias: {}",
            resolved.east_asia_stack()
        );
    }

    #[test]
    fn resolve_font_families_bridges_noto_cjk_variant_names() {
        let props = RunProperties {
            fonts: Some(RunFonts {
                east_asia: Some("Noto Sans CJK TC".into()),
                ..RunFonts::default()
            }),
            ..RunProperties::default()
        };

        let resolved = resolve_font_families(Some(&props));
        assert!(
            resolved.east_asia_stack().contains("'Noto Sans TC'"),
            "expected east Asia stack to include Noto Sans TC alias: {}",
            resolved.east_asia_stack()
        );
    }

    #[test]
    fn mac_draws_a_named_latin_east_asia_face_in_ms_mincho() {
        use crate::line_metrics::{set_word_layout_platform, WordLayoutPlatform};
        let previous = crate::line_metrics::word_layout_platform();
        let props = |east_asia: &str| RunProperties {
            fonts: Some(RunFonts {
                ascii: Some("Times New Roman".into()),
                east_asia: Some(east_asia.into()),
                ..RunFonts::default()
            }),
            ..RunProperties::default()
        };
        set_word_layout_platform(WordLayoutPlatform::Mac);
        for face in [
            "Arial",
            "Times New Roman",
            "Calibri",
            "Century",
            "Courier New",
            "Verdana",
            "Helvetica",
            "Noto Sans",
        ] {
            let resolved = resolve_font_families(Some(&props(face)));
            assert!(
                resolved.east_asia_stack().starts_with("'MS Mincho'"),
                "{face}: {}",
                resolved.east_asia_stack()
            );
        }
        let own_glyphs = resolve_font_families(Some(&props("Arial Unicode MS")));
        assert!(own_glyphs
            .east_asia_stack()
            .starts_with("'Arial Unicode MS'"));
        // Without `w:eastAsia` the Latin face's stack stays.
        let latin_only = RunProperties {
            fonts: Some(RunFonts {
                ascii: Some("Arial".into()),
                ..RunFonts::default()
            }),
            ..RunProperties::default()
        };
        let mac_without_east_asia = resolve_font_families(Some(&latin_only));
        let chinese = RunProperties {
            east_asia_language: Some("zh-CN".into()),
            ..props("Arial")
        };
        let mac_chinese = resolve_font_families(Some(&chinese));
        set_word_layout_platform(WordLayoutPlatform::Windows);
        assert!(mac_without_east_asia.east_asia_stack().starts_with("Arial"));
        assert!(mac_chinese.east_asia_stack().starts_with("Arial"));
        assert!(resolve_font_families(Some(&latin_only))
            .east_asia_stack()
            .starts_with("Arial"));
        // Original Windows captures use MS Mincho for Japanese glyphs even
        // under Chinese/Korean language tags; Mac keeps its existing stack.
        assert!(resolve_font_families(Some(&chinese))
            .east_asia_stack()
            .starts_with("'MS Mincho'"));
        let windows = resolve_font_families(Some(&props("Arial")));
        assert!(windows.east_asia_stack().starts_with("'MS Mincho'"));
        set_word_layout_platform(previous);
    }

    #[test]
    fn windows_arial_fallback_retains_implicit_chinese_and_korean_fonts() {
        use crate::line_metrics::{set_word_layout_platform, WordLayoutPlatform};
        let previous = crate::line_metrics::word_layout_platform();
        set_word_layout_platform(WordLayoutPlatform::Windows);
        let props = RunProperties {
            fonts: Some(RunFonts {
                east_asia: Some("Arial".into()),
                ..RunFonts::default()
            }),
            ..RunProperties::default()
        };

        let resolved = resolve_font_families(Some(&props));
        assert!(resolved.east_asia_stack().starts_with("'MS Mincho'"));
        assert!(resolved.east_asia_stack().contains("SimSun"));
        assert!(resolved.east_asia_stack().contains("'Malgun Gothic'"));
        set_word_layout_platform(previous);
    }

    #[test]
    #[ignore]
    fn benchmark_font_resolver_cache_hot_path() {
        const ITERS: usize = 50_000;
        let props = Some(RunProperties {
            bold: Some(true),
            italic: Some(true),
            baseline: Some("superscript".into()),
            char_spacing: Some(0.5),
            kerning: Some(12.0),
            text_scale: Some(95.0),
            font_size: Some(11.0),
            font_family: Some("Calibri".into()),
            fonts: Some(RunFonts {
                ascii: Some("Times New Roman".into()),
                h_ansi: Some("Calibri".into()),
                east_asia: Some("MS Mincho".into()),
                complex: Some("Arial".into()),
                hint: Some(FontHint::EastAsia),
                ..RunFonts::default()
            }),
            ..RunProperties::default()
        });

        let uncached_families_start = Instant::now();
        for _ in 0..ITERS {
            black_box(resolve_font_families_uncached(props.as_ref()));
        }
        let uncached_families_elapsed = uncached_families_start.elapsed();

        let cached_families_start = Instant::now();
        for _ in 0..ITERS {
            black_box(resolve_font_families(props.as_ref()));
        }
        let cached_families_elapsed = cached_families_start.elapsed();

        let uncached_style_start = Instant::now();
        for _ in 0..ITERS {
            black_box(resolve_run_style_for_wrap_uncached(
                props.as_ref(),
                Some(0.25),
            ));
        }
        let uncached_style_elapsed = uncached_style_start.elapsed();

        let cached_style_start = Instant::now();
        for _ in 0..ITERS {
            black_box(resolve_run_style_for_wrap(props.as_ref(), Some(0.25)));
        }
        let cached_style_elapsed = cached_style_start.elapsed();

        println!(
            "font resolver benchmark: families_uncached={}us families_cached={}us style_uncached={}us style_cached={}us iterations={}",
            uncached_families_elapsed.as_micros(),
            cached_families_elapsed.as_micros(),
            uncached_style_elapsed.as_micros(),
            cached_style_elapsed.as_micros(),
            ITERS,
        );
    }

    #[test]
    fn document_opentype_policy_retains_mac_and_matches_windows_word_overrides() {
        use crate::line_metrics::{set_word_layout_platform, WordLayoutPlatform};
        let previous_platform = crate::line_metrics::word_layout_platform();
        for platform in [WordLayoutPlatform::Mac, WordLayoutPlatform::Windows] {
            set_word_layout_platform(platform);
            for (mode, flag, windows) in [
                (12, None, false),
                (12, Some("0"), false),
                (12, Some("1"), true),
                (14, None, false),
                (14, Some("0"), false),
                (14, Some("1"), true),
                (15, None, true),
                (15, Some("0"), false),
                (15, Some("1"), true),
            ] {
                let compat = jade_docx_reader::settings::CompatOptions {
                    settings: flag
                        .into_iter()
                        .map(|value| ("enableOpenTypeFeatures".into(), value.into()))
                        .collect(),
                    ..Default::default()
                };
                let expected = if platform == WordLayoutPlatform::Mac {
                    mode >= 14
                } else {
                    windows
                };
                assert_eq!(
                    word_document_opentype_features_apply(Some(mode), &compat),
                    expected,
                    "{platform:?}: mode {mode}, override {flag:?}"
                );
            }
        }
        set_word_layout_platform(previous_platform);
    }

    #[test]
    fn tracked_windows_runs_keep_their_properties_without_opentype_shaping() {
        use crate::line_metrics::{set_word_layout_platform, WordLayoutPlatform};
        let previous_platform = crate::line_metrics::word_layout_platform();
        let previous = document_opentype_features_enabled();
        set_document_opentype_features_enabled(true);
        let mut props = RunProperties {
            char_spacing: Some(0.5),
            text_effects: Some(Box::new(jade_docx_reader::document::RunTextEffects {
                ligatures: Some("standardContextual".into()),
                ..Default::default()
            })),
            ..Default::default()
        };
        for platform in [WordLayoutPlatform::Mac, WordLayoutPlatform::Windows] {
            set_word_layout_platform(platform);
            props.char_spacing = Some(0.5);
            assert_eq!(
                opentype_features_token(&props, true).is_some(),
                platform == WordLayoutPlatform::Mac
            );
            props.char_spacing = Some(0.0);
            assert!(opentype_features_token(&props, true).is_some());
            assert_eq!(
                props.text_effects.as_ref().unwrap().ligatures.as_deref(),
                Some("standardContextual")
            );
        }
        set_document_opentype_features_enabled(previous);
        set_word_layout_platform(previous_platform);
    }

    #[test]
    fn word_2007_layout_sets_text_without_opentype_features() {
        let props = RunProperties {
            text_effects: Some(Box::new(jade_docx_reader::document::RunTextEffects {
                ligatures: Some("standard".into()),
                ..Default::default()
            })),
            ..RunProperties::default()
        };
        assert!(word_opentype_features_apply(Some(14)));
        assert!(word_opentype_features_apply(Some(15)));
        assert!(word_opentype_features_apply(None));
        assert!(!word_opentype_features_apply(Some(12)));
        assert!(!word_opentype_features_apply(Some(11)));
        assert!(opentype_features_token(&props, false).is_some());
        let with = resolve_run_style_for_wrap(Some(&props), None);
        assert!(set_document_opentype_features_enabled(false));
        assert_eq!(opentype_features_token(&props, false), None);
        let without = resolve_run_style_for_wrap(Some(&props), None);
        assert!(set_document_opentype_features_enabled(true));
        assert!(!set_document_opentype_features_enabled(true));
        assert!(jade_painter::font_features::has_features(
            &with.font_descriptor_latin_ascii
        ));
        assert!(!jade_painter::font_features::has_features(
            &without.font_descriptor_latin_ascii
        ));
    }
}
