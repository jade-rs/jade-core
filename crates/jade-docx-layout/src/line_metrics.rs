use jade_docx_reader::document::{
    BorderEdge, DocGrid, ParagraphProperties, Run, RunProperties, Spacing,
};

mod windows_arial_kern;
mod windows_arial_styled_kern;
mod windows_calibri_kern;

pub(crate) fn word_windows_arial_pair_kerning_px(unit_px: f64, left: u8, right: u8) -> Option<f64> {
    windows_arial_kern::pair_units(left, right).map(|units| unit_px * f64::from(units))
}

pub(crate) fn word_windows_styled_arial_pair_kerning_px(
    unit_px: f64,
    style: usize,
    left: u8,
    right: u8,
) -> Option<f64> {
    windows_arial_styled_kern::pair_units(style, left, right)
        .map(|units| unit_px * f64::from(units))
}

pub(crate) fn word_windows_calibri_pair_kerning_px(
    unit_px: f64,
    left: u8,
    right: u8,
) -> Option<f64> {
    windows_calibri_kern::pair_units(left, right).map(|units| unit_px * f64::from(units))
}

/// Unemboldened advance in a 2048-unit em and the synthetic weight flag.
/// The printer applies synthetic weight after fitting a glyph to a dot.
/// The PDF font program always supplies its original width.
pub(crate) fn windows_leader_units(font_descriptor: &str, leader: &str) -> Option<(f64, bool)> {
    let (_, family) = split_font_descriptor(font_descriptor)?;
    let (bold, italic) = font_descriptor_style(font_descriptor);
    let family = family.trim_matches(['\'', '"']);
    let units = match (family, leader) {
        ("Times New Roman", "·") if italic => 512.0,
        ("Arial" | "Century", ".") => 569.0,
        ("Arial" | "Century" | "Times New Roman", "-" | "·") => 682.0,
        ("Arial", "_") => 1139.0,
        ("Century" | "Times New Roman", "_") => 1024.0,
        ("Times New Roman", ".") => 512.0,
        ("Yu Mincho" | "游明朝" | "游明朝体" | "YuMincho", "." | "·") => 559.0,
        ("Yu Mincho" | "游明朝" | "游明朝体" | "YuMincho", "-") => 805.0,
        ("Yu Mincho" | "游明朝" | "游明朝体" | "YuMincho", "_") => 1024.0,
        ("MS Mincho" | "ＭＳ 明朝" | "MS 明朝" | "MSMincho", "." | "-" | "_" | "·") => {
            1024.0
        }
        _ => return None,
    };
    Some((
        units,
        bold && !matches!(family, "Arial" | "Times New Roman"),
    ))
}

pub(crate) fn word_windows_tab_leader_advance_px(
    font_descriptor: &str,
    leader: &str,
) -> Option<f64> {
    let (size_pt, family) = split_font_descriptor(font_descriptor)?;
    let (bold, italic) = font_descriptor_style(font_descriptor);
    if !size_pt.is_finite() || size_pt <= 0.0 {
        return None;
    }
    let (units, synthesize) = windows_leader_units(font_descriptor, leader)?;
    let family = family.trim_matches(['\'', '"']);
    // Windows Word realizes the requested em on its 600dpi drawing grid,
    // then rounds the glyph advance on that grid. Rounding only the final
    // requested-size advance differs at 20pt (MS Mincho and Yu Mincho).
    let em = (f64::from(size_pt) * 600.0 / 72.0).round();
    let advance = if family == "Times New Roman"
        && leader == "-"
        && !bold
        && !italic
        && matches!(em as u32, 50 | 92)
    {
        // The regular hyphen is hinted down at 6 and 11 pt.
        (em * units / 2048.0).floor()
    } else if units == 559.0 && em == 42.0 {
        // Both Yu Mincho dot leaders round up on the 5 pt grid.
        12.0
    } else {
        // Word rounds to sixteenths of a dot before hinting to a
        // whole dot (Yu Mincho at 9 and 13 pt, Arial at 8.5 pt).
        ((em * units / 128.0).round() / 16.0).round()
    };
    Some((advance + f64::from(u8::from(synthesize))) * 96.0 / 600.0)
}

/// The tab leader pitch of a face without measured advances above, from the
/// natural advance of its leader glyph, on the same 600 dpi grid.
pub(crate) fn word_windows_measured_tab_leader_advance_px(
    font_descriptor: &str,
    leader: &str,
    natural_px: f64,
) -> Option<f64> {
    let (size_pt, family) = split_font_descriptor(font_descriptor)?;
    let size_pt = f64::from(size_pt);
    if !size_pt.is_finite() || size_pt <= 0.0 || !natural_px.is_finite() || natural_px <= 0.0 {
        return None;
    }
    let em = (size_pt * 600.0 / 72.0).round();
    let dots = if leader == "-"
        && em == 92.0
        && family.trim_matches(['\'', '"']) == "Times New Roman"
        && font_descriptor_style(font_descriptor) == (false, false)
    {
        // Word's 11 pt captures use 30 dots; the outline advance rounds to 31.
        30.0
    } else {
        (natural_px / (size_pt * 96.0 / 72.0) * em).round()
    };
    (dots >= 1.0).then_some(dots * 96.0 / 600.0)
}

/// `w:w` and `w:spacing` of the tab's run, each rounded to the 600 dpi grid.
pub(crate) fn word_windows_styled_tab_leader_advance_px(
    advance_px: f64,
    text_scale_x: f64,
    letter_spacing_px: f64,
) -> f64 {
    let dot = 96.0 / 600.0;
    let scaled = ((advance_px / dot).round() * text_scale_x).round();
    (scaled + (letter_spacing_px / dot).round()).max(1.0) * dot
}

/// Advance to an explicit decimal anchor after an unformatted Arial digit run.
pub(crate) fn word_windows_arial_decimal_prefix_dots(
    font_descriptor: &str,
    digits: usize,
) -> Option<f64> {
    let (size_pt, family) = split_font_descriptor(font_descriptor)?;
    if family.trim_matches(['\'', '"']) != "Arial"
        || font_descriptor_style(font_descriptor) != (false, false)
    {
        return None;
    }
    // 600 dpi Word print-layout measurements for one to twelve digits.
    // Left and decimal stops with identical text isolate the anchor advance.
    // The captured prefixes vary the digits and the text after the anchor.
    let widths: [u16; 12] = match size_pt {
        8.5 => [40, 79, 119, 158, 198, 237, 276, 316, 355, 395, 434, 473],
        10.0 => [46, 92, 138, 185, 231, 277, 324, 370, 416, 463, 509, 555],
        11.0 => [51, 102, 153, 204, 255, 306, 357, 408, 459, 510, 561, 612],
        12.0 => [56, 112, 168, 223, 279, 335, 390, 446, 501, 557, 613, 668],
        14.0 => [65, 130, 195, 260, 325, 390, 455, 520, 584, 649, 714, 779],
        17.5 => [81, 162, 243, 324, 405, 486, 567, 648, 729, 810, 891, 972],
        21.0 => [97, 194, 291, 388, 486, 583, 680, 778, 875, 972, 1070, 1167],
        _ => return None,
    };
    widths.get(digits.checked_sub(1)?).copied().map(f64::from)
}

const WORD_DEFAULT_LINE_SPACING_MULTIPLIER: f32 = 1.15;

/// Per-line sizing for Mac paragraphs snapped to an active line grid.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WordGridLineSizing {
    pitch_pt: f64,
    multiple: f64,
    /// An atLeast paragraph's value: a line is never shorter, and what it
    /// adds over the auto grid line sits above the text.
    at_least_pt: Option<f64>,
}

impl WordGridLineSizing {
    pub fn new(
        spacing: Option<&Spacing>,
        snap: bool,
        grid: Option<&DocGrid>,
        section_content_height_pt: Option<f32>,
    ) -> Option<Self> {
        if !word_grid_line_centres_text(snap, grid) {
            return None;
        }
        let pitch_pt = f64::from(effective_doc_grid_line_pitch_pt(
            grid,
            section_content_height_pt,
        )?);
        let at_least_pt = spacing
            .filter(|spacing| word_line_rule(spacing) == Some("atLeast"))
            .and_then(|spacing| spacing.line)
            .map(f64::from)
            .filter(|line| line.is_finite() && *line > 0.0);
        let multiple = if at_least_pt.is_some() {
            1.0
        } else {
            f64::from(proportional_line_multiple(spacing)?)
        };
        (pitch_pt.is_finite() && pitch_pt > 0.0 && multiple.is_finite() && multiple > 0.0)
            .then_some(Self {
                pitch_pt,
                multiple,
                at_least_pt,
            })
    }

    pub fn line_height_px(self, single_px: Option<f64>, fallback_px: f64) -> f64 {
        let Some(grid_line) = self.grid_line_px(single_px) else {
            return fallback_px;
        };
        grid_line + self.extra_above_px(single_px)
    }

    /// What an atLeast value adds above the auto grid line's text.
    pub fn extra_above_px(self, single_px: Option<f64>) -> f64 {
        match (self.at_least_pt, self.grid_line_px(single_px)) {
            (Some(at_least), Some(grid_line)) => (at_least * 96.0 / 72.0 - grid_line).max(0.0),
            _ => 0.0,
        }
    }

    fn grid_line_px(self, single_px: Option<f64>) -> Option<f64> {
        let single_px = single_px.filter(|px| px.is_finite() && *px > 0.0)?;
        let pitch_px = self.pitch_pt * 96.0 / 72.0;
        // Word for Windows 16.0.19127.20936 multiplies the pitch, not the
        // font box: 12pt Times New Roman (13.8pt) on a 15.6pt grid is
        // 17.94pt apart at 1.15 lines and 23.4pt at 1.5, where 1.5 font
        // boxes would round up to two pitches. Text taller than that many
        // pitches still takes the whole pitches it needs and no more: a
        // 24pt line of the 1.5-spaced paragraph is 31.2pt, like a single
        // spaced one, and a multiple below one keeps the whole pitch.
        // Word for Mac 16.118 does the same: 11pt MS Mincho at 1.15 lines is
        // 18.17pt apart on a 15.8pt grid and 20.7pt on an 18pt one.
        Some(word_grid_line_steps(single_px / pitch_px, self.multiple) * pitch_px)
    }
}

/// How many grid pitches an auto line takes: its multiple, or the whole
/// pitches its single line needs when that is more.
fn word_grid_line_steps(single_pitches: f64, multiple: f64) -> f64 {
    single_pitches.ceil().max(1.0).max(multiple)
}

/// Each auto/minimum-spaced Mac line and minimum-spaced Windows line uses its
/// own known font box. Unknown faces, exact spacing and snapped grids retain
/// their other sizing paths.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WordProportionalLineSizing {
    multiple: f64,
    minimum_pt: Option<f64>,
}

impl WordProportionalLineSizing {
    /// The `w:line` multiple of single spacing.
    pub fn multiple(self) -> f64 {
        self.multiple
    }

    pub fn new(spacing: Option<&Spacing>, snap: bool, all_faces_known: bool) -> Option<Self> {
        if snap
            || !all_faces_known
            || (word_layout_platform() != WordLayoutPlatform::Mac
                && word_minimum_line_height_pt(spacing).is_none())
        {
            return None;
        }
        Self::from_spacing(spacing)
    }

    /// Explicit proportional text-box spacing scales the requested-face line
    /// box on both Word platforms. Keep implicit Windows single spacing and
    /// the body paragraph's platform policy on their existing paths.
    pub fn for_text_box(spacing: Option<&Spacing>) -> Option<Self> {
        let spacing = spacing?;
        spacing.line?;
        Self::from_spacing(Some(spacing))
    }

    fn from_spacing(spacing: Option<&Spacing>) -> Option<Self> {
        let minimum_pt = word_minimum_line_height_pt(spacing).map(f64::from);
        let multiple = if minimum_pt.is_some() {
            1.0
        } else {
            f64::from(proportional_line_multiple(spacing)?)
        };
        (multiple.is_finite() && (multiple > 0.0 || word_lines_have_no_height(spacing))).then_some(
            Self {
                multiple,
                minimum_pt,
            },
        )
    }

    pub fn line_height_px(self, single_px: Option<f64>, fallback_px: f64) -> f64 {
        single_px
            .filter(|px| px.is_finite() && *px > 0.0)
            .map_or(fallback_px, |single| {
                let least = self
                    .minimum_pt
                    .unwrap_or_else(|| f64::from(least_auto_line_pt()));
                (single * self.multiple).max(least * 96.0 / 72.0)
            })
    }

    /// Word places the extra leading from a minimum height above the text.
    pub fn minimum_extra_above_px(self, content_height_px: f64) -> f64 {
        self.minimum_pt.map_or(0.0, |minimum| {
            (minimum * 96.0 / 72.0 - content_height_px).max(0.0)
        })
    }
}

pub const WORD_EAST_ASIAN_FE_LINE_SPACING_MULTIPLIER: f32 = 1.1375;
/// Word's FE-layout auto line box for an otherwise unformatted empty paragraph
/// is slightly taller than the 10.5pt `docDefaults` font in common Japanese
/// contract documents. Keep this shared floor below the 12pt visible-text
/// calibration so repeated blank paragraphs neither collapse nor over-expand.
pub const WORD_EAST_ASIAN_FE_EMPTY_PARAGRAPH_MIN_FONT_SIZE_PT: f32 = 11.0;

/// `w:widowControl` に従って、段落を現在ページでどう分割するかを表す。
///
/// ECMA-376 Part 1 §17.3.1.44 では、先頭行または末尾行だけを別ページに
/// 孤立させてはならない。`w:widowControl` がスタイル階層のどこにも指定
/// されていない場合も既定値は有効である。
///
/// 判定にはグリフのインク境界ではなく、段落配置が実際に消費する行boxの
/// 個数を渡す。字面だけが本文領域に入ることを理由に行boxを無視すると、
/// 事前判定では2行配置可能でも、後続の1行単位の配置処理が2行目を次ページへ
/// 送ってしまい、禁止されている先頭1行の孤立を作るためである。
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WidowOrphanDecision {
    /// 通常の1行単位の配置を続ける。有効な2行以上の分割を含む。
    FlowNormally,
    /// 現在ページには有効な分割位置がないため、段落全体を次ページへ送る。
    MoveWholeParagraph,
    /// 末尾側に2行を残すため、この行番号の直前で改ページする。
    BreakBeforeLine(usize),
}

/// 行box基準で `w:widowControl` の分割位置を解決する。
pub fn resolve_widow_orphan_decision(
    line_count: usize,
    complete_line_boxes_fit: usize,
) -> WidowOrphanDecision {
    if line_count <= 1 || complete_line_boxes_fit == 0 || complete_line_boxes_fit >= line_count {
        return WidowOrphanDecision::FlowNormally;
    }

    let max_lines_on_current = line_count.saturating_sub(2);
    if complete_line_boxes_fit < 2 || max_lines_on_current < 2 {
        WidowOrphanDecision::MoveWholeParagraph
    } else if complete_line_boxes_fit > max_lines_on_current {
        WidowOrphanDecision::BreakBeforeLine(max_lines_on_current)
    } else {
        WidowOrphanDecision::FlowNormally
    }
}

/// Resolves the implicit FE font-size floor used to construct a paragraph line
/// box. An empty paragraph normally uses Word's narrower paragraph-mark floor,
/// but an explicit font face on `w:pPr/w:rPr` makes the paragraph mark take part
/// in font-metric selection just like visible text.
pub fn word_east_asian_fe_font_size_floor(
    has_visible_run: bool,
    mark_run_properties: Option<&RunProperties>,
) -> f32 {
    let mark_has_explicit_font_face = mark_run_properties.is_some_and(|properties| {
        properties.font_family.is_some()
            || properties
                .fonts
                .as_ref()
                .is_some_and(|fonts| !fonts.is_empty())
    });
    if has_visible_run || mark_has_explicit_font_face {
        12.0
    } else {
        WORD_EAST_ASIAN_FE_EMPTY_PARAGRAPH_MIN_FONT_SIZE_PT
    }
}

/// The part of a paragraph's `w:spacing/@w:before` that Word adds below the
/// previous paragraph's `w:spacing/@w:after` when the two meet: the gap is the
/// larger of the two, not their sum. Word for Mac 16.113 on
/// `system-dev-contract.docx` (body after 6pt, heading before 12pt) puts the
/// heading 12pt below the body; changing the after to 0pt leaves it there, 20pt
/// moves it 8pt down, and after 20pt with before 30pt moves it 18pt — in both
/// compatibility modes 12 and 15.
///
/// Word adds the two in a document that sets
/// `w:doNotUseHTMLParagraphAutoSpacing`
/// ([`set_document_fixed_paragraph_spacing`]).
pub fn collapsed_spacing_before(before: f64, preceding_after: f64) -> f64 {
    if document_fixed_paragraph_spacing() {
        return before.max(0.0);
    }
    if preceding_after > 0.0
        && before > preceding_after
        && word_layout_platform() == WordLayoutPlatform::Windows
    {
        // Word subtracts the overlapping twips first. Subtracting two
        // already rounded 1/4096 pt lengths instead can shift every
        // subsequent line whose baseline falls on a half-dot boundary.
        let as_twips = |px: f64| {
            let twips = (px * 15.0).round();
            let grid = crate::windows_print::vertical_advance_px(twips / 15.0);
            ((px - grid).abs() < 1e-7).then_some(twips)
        };
        if let (Some(before), Some(after)) = (as_twips(before), as_twips(preceding_after)) {
            return crate::windows_print::vertical_advance_px((before - after) / 15.0);
        }
    }
    (before - preceding_after.max(0.0)).max(0.0)
}

thread_local! {
    /// See [`set_document_fixed_paragraph_spacing`].
    static DOCUMENT_FIXED_PARAGRAPH_SPACING: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Installs, for this thread's layout, whether the current document spaces
/// its paragraphs without HTML's margin rules. Word for Windows
/// 16.0.19127.20936 then adds a paragraph's space before to the space after
/// the one above it, and ignores `w:beforeAutospacing`/`w:afterAutospacing`
/// for the numeric `w:before`/`w:after`, nothing when they are absent: in the
/// body, in table cells and in headers, in compatibility modes 14 and 15.
/// Word for Mac 16.118 does the same, in the body in modes 12, 14 and 15 and in
/// table cells.
/// Returns whether it changed.
pub fn set_document_fixed_paragraph_spacing(
    compat: &jade_docx_reader::settings::CompatOptions,
) -> bool {
    let fixed = compat.do_not_use_html_paragraph_auto_spacing();
    DOCUMENT_FIXED_PARAGRAPH_SPACING.with(|flag| flag.replace(fixed)) != fixed
}

/// Whether the legacy `w:compat` switch `name` applies: Word for Windows
/// 16.0.19127.20936 ignores these switches from compatibility mode 15 on.
pub fn windows_legacy_compat_option(
    compat: &jade_docx_reader::settings::CompatOptions,
    compatibility_mode: Option<u32>,
    name: &str,
) -> bool {
    word_layout_platform() == WordLayoutPlatform::Windows
        && compatibility_mode.is_none_or(|mode| mode < 15)
        && compat.option(name)
}

thread_local! {
    /// See [`set_document_external_leading`].
    static DOCUMENT_DROPS_EXTERNAL_LEADING: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Installs, for this thread's layout, whether the current document's lines
/// leave out their fonts' external leading: `w:noLeading` before
/// compatibility mode 15. Word for Windows then sets 12pt Times New Roman
/// 13.3pt apart instead of 13.8pt, the first baseline of a page 10.7pt below
/// its top instead of 11.2pt. East Asian faces keep their lines.
/// Returns whether it changed.
pub fn set_document_external_leading(
    compat: &jade_docx_reader::settings::CompatOptions,
    compatibility_mode: Option<u32>,
) -> bool {
    let drops = windows_legacy_compat_option(compat, compatibility_mode, "noLeading");
    DOCUMENT_DROPS_EXTERNAL_LEADING.with(|flag| flag.replace(drops)) != drops
}

/// A face's external leading in this document.
pub(crate) fn external_leading<T: Default>(units: T) -> T {
    if DOCUMENT_DROPS_EXTERNAL_LEADING.with(std::cell::Cell::get) {
        T::default()
    } else {
        units
    }
}

/// See [`set_document_fixed_paragraph_spacing`].
pub fn document_fixed_paragraph_spacing() -> bool {
    DOCUMENT_FIXED_PARAGRAPH_SPACING.with(std::cell::Cell::get)
}

/// Windows Word keeps legacy paragraph spacing collapse across pageBreakBefore.
pub fn preserves_spacing_at_page_break_before(document: &jade_docx_reader::Document) -> bool {
    document
        .compat
        .setting("compatibilityMode")
        .and_then(|mode| mode.parse::<u32>().ok())
        .is_some_and(|mode| mode < 15)
}

/// Select the preceding paragraph's already-consumed after spacing. Section
/// starts retain before spacing, so their adjacent after/before pair still
/// collapses across the section's page/column transition. Mac Word 16.114 and
/// Windows Word 16.0.19127.20936 confirm the same SECTIONPAGES original.
/// Ordinary flow breaks still require physical continuity.
pub fn resolve_preceding_body_spacing_after(
    trailing: Option<(usize, usize, f64, f64)>,
    page: usize,
    column: usize,
    y: f64,
    at_later_section_flow_start: impl FnOnce() -> bool,
) -> f64 {
    trailing
        .filter(|&(trailing_page, trailing_column, trailing_y, _)| {
            (trailing_page == page && trailing_column == column && (trailing_y - y).abs() <= 0.01)
                || at_later_section_flow_start()
        })
        .map_or(0.0, |(_, _, _, after)| after)
}

/// Mac body paragraphs omit before spacing at a page/column flow start,
/// except the first block of a section. Inline page breaks retain their
/// separate compatibility contract; cell and auxiliary callers use normal
/// collapsed spacing instead.
pub fn resolve_body_paragraph_spacing_before(
    before: f64,
    preceding_after: f64,
    at_flow_start: bool,
    section_start: bool,
    contains_inline_page_break: bool,
) -> f64 {
    if word_layout_platform() == WordLayoutPlatform::Mac
        && at_flow_start
        && !section_start
        && !contains_inline_page_break
    {
        0.0
    } else {
        collapsed_spacing_before(before, preceding_after)
    }
}

/// Windows Word omits a body paragraph's before spacing at the top of a
/// page or column, whether a full page, keepNext, a table or a manual break
/// ending an earlier paragraph put the paragraph there. The first block of
/// a section retains it, and so does a paragraph that opens with its own
/// manual break: the text after that break takes the spacing. Legacy
/// compatibility modes also retain it for pageBreakBefore.
///
/// `retained_at_flow_start` names those three exceptions.
pub fn resolve_windows_body_paragraph_spacing_before(
    before: f64,
    preceding_after: f64,
    at_flow_start: bool,
    retained_at_flow_start: bool,
) -> f64 {
    if at_flow_start && !retained_at_flow_start {
        0.0
    } else {
        collapsed_spacing_before(before, preceding_after)
    }
}

pub use jade_docx_reader::word_platform::{
    set_word_layout_platform, word_layout_platform, WordLayoutPlatform,
};

/// An auto-spacing gap (autoSpaceDE/DN), in px, as the target Word places it.
/// Word for Windows lays the gap out in whole 96 dpi pixels: its COM traces
/// put 3.0pt (4px) before every number and 2.25pt (3px) after it at 10.5pt,
/// where Word for Mac prints the exact 1/4 em and 1/5 em (2.625pt, 2.1pt) of
/// `system-dev-contract.docx`.
pub fn word_auto_space_gap_px(gap_px: f64) -> f64 {
    match word_layout_platform() {
        WordLayoutPlatform::Windows => gap_px.round(),
        WordLayoutPlatform::Mac => gap_px,
    }
}

/// The auto-spacing (autoSpaceDE/DN) Word leaves around a glyph set in a face
/// whose metrics it is known for.
///
/// Word for Mac 16.113 puts 1/4 em of the glyph's size between East Asian text
/// and a following Latin letter or digit, whatever the faces, and half the
/// Latin face's OS/2 `xAvgCharWidth` between the letter or digit and following
/// East Asian text: at 10.5pt 2.1pt after Times New Roman, 2.29pt after
/// Arial, 2.41pt after Century, 2.70pt after Calibri and 3.19pt after
/// Cambria (3.0pt and 2.41pt before/after 12pt Times New Roman). East Asian
/// faces setting Latin text leave 1/4 em on both sides (MS Mincho and Yu
/// Mincho digits in `yokohama_page6`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WordAutoSpace {
    /// The glyph's font size, in px.
    pub em_px: f64,
    /// The gap after the glyph, before East Asian text, as a share of 1/4 em.
    pub trailing_share: f64,
}

impl WordAutoSpace {
    /// The gap between East Asian text and this glyph, in px.
    pub fn leading_gap_px(self) -> f64 {
        self.em_px / 4.0
    }

    /// The gap between this glyph and following East Asian text, in px.
    /// `w:balanceSingleByteDoubleByteWidth` makes it 1/4 em like the leading
    /// gap: Word for Mac 16.113 then leaves 2.58pt after 10.5pt Century and
    /// Times New Roman instead of 2.41pt and 2.07pt, and keeps every glyph's
    /// own advance.
    pub fn trailing_gap_px(self, balance_single_byte_double_byte_width: bool) -> f64 {
        if balance_single_byte_double_byte_width {
            self.leading_gap_px()
        } else {
            self.em_px / 4.0 * self.trailing_share
        }
    }
}

/// The size Word for Mac draws a superscript or subscript run at: 1331/2048
/// of the run's size in a Latin face and 0.6 in a Japanese one (the faces' own
/// OS/2 superscript sizes), to the nearest half point. Word for Mac 16.114
/// (`word-mac-probe-vert-align`): 8, 9, 10.5, 12, 14, 16 and 20pt draw at 5,
/// 6, 7, 8, 9, 10.5 and 13pt in Century and Calibri, and at 5, 5.5, 6.5, 7,
/// 8.5, 9.5 and 12pt in Yu Mincho and MS Mincho; `word-mac-probe-vert-align-sweep`
/// (6–30pt) agrees at all 49 sizes, and its 15 and 25pt draw at 9.5 and
/// 16pt, which a flat 0.65 would round up. `latin_ascii_stack` is the run's
/// CSS family stack; its first family decides.
pub fn word_mac_shifted_script_size_pt(size_pt: f32, latin_ascii_stack: &str) -> f32 {
    let family = latin_ascii_stack
        .split(',')
        .next()
        .unwrap_or("")
        .trim()
        .trim_matches(|ch| ch == '"' || ch == '\'')
        .to_ascii_lowercase();
    let japanese = [
        "mincho",
        "gothic",
        "明朝",
        "ゴシック",
        "游",
        "yu ",
        "yumincho",
        "yugothic",
        "meiryo",
        "メイリオ",
        "hiragino",
        "ヒラギノ",
        "biz ud",
        "noto sans jp",
        "noto serif jp",
    ]
    .iter()
    .any(|name| family.contains(name));
    let scale = if japanese { 0.6 } else { 1331.0 / 2048.0 };
    ((size_pt * scale * 2.0).round() / 2.0).max(0.5)
}

/// How far Word for Mac moves a superscript run up, or a subscript run down,
/// as a share of the run's own (unshifted) size. Word for Mac 16.114.2
/// (`mac-probes-20261030/word-mac-probe-vert-align`, 8–20pt) follows the
/// face's OS/2 `ySuperscriptYOffset` and `ySubscriptYOffset`, kept to where
/// the reduced glyphs still end inside the face's own ascent and descent:
/// Century 0.257 and 0.066, Cambria 0.246 and 0.076 and Yu Mincho 0.350 and
/// 0.075, as their tables say; Calibri, whose table asks for 0.477 and 0.140, 0.333 and 0.094 (its
/// 0.952 ascent and 0.269 descent less the 0.65 script). MS Mincho's table
/// repeats its ascent and descent, and Word draws it 0.40 up and 0.11 down;
/// MS PMincho shares its vertical metrics. Calibri's shares and MS Mincho's
/// drop are the clamped moves' fallback outside 6–30pt
/// ([`WORD_MAC_CLAMPED_SCRIPT_MOVES`]).
/// Another face keeps Word for Windows' shares. `latin_ascii_stack` is the
/// run's CSS family stack; its first family decides.
pub fn word_mac_script_baseline_offset_em(latin_ascii_stack: &str, superscript: bool) -> f32 {
    let (raise, lower) = match word_mac_script_face(latin_ascii_stack) {
        Some(MacScriptFace::Century) => (0.257, 0.066),
        Some(MacScriptFace::Cambria) => (0.246, 0.076),
        Some(MacScriptFace::Calibri) => (0.333, 0.094),
        Some(MacScriptFace::YuMincho) => (0.350, 0.075),
        Some(MacScriptFace::MsMincho) => (0.40, 0.11),
        None => (WINDOWS_SUPERSCRIPT_RAISE_EM, WINDOWS_SUBSCRIPT_LOWER_EM),
    };
    if superscript {
        raise
    } else {
        lower
    }
}

/// The faces whose Word for Mac script moves were measured.
#[derive(Clone, Copy, PartialEq, Eq)]
enum MacScriptFace {
    Century,
    Cambria,
    Calibri,
    YuMincho,
    MsMincho,
}

/// Which measured face the first family of `latin_ascii_stack` names.
fn word_mac_script_face(latin_ascii_stack: &str) -> Option<MacScriptFace> {
    let family = latin_ascii_stack
        .split(',')
        .next()
        .unwrap_or("")
        .trim()
        .trim_matches(|ch| ch == '"' || ch == '\'')
        .to_ascii_lowercase();
    match family.as_str() {
        "century" => Some(MacScriptFace::Century),
        "cambria" => Some(MacScriptFace::Cambria),
        "calibri" => Some(MacScriptFace::Calibri),
        "yu mincho" | "yumincho" | "游明朝" => Some(MacScriptFace::YuMincho),
        "ms mincho" | "ms pmincho" | "ＭＳ 明朝" | "ＭＳ明朝" | "ms 明朝" | "ＭＳ Ｐ明朝"
        | "ＭＳＰ明朝" | "ms p明朝" => Some(MacScriptFace::MsMincho),
        _ => None,
    }
}

/// The established Windows fallback outside the captured font/size ranges.
const WINDOWS_SUPERSCRIPT_RAISE_EM: f32 = 0.35;
const WINDOWS_SUBSCRIPT_LOWER_EM: f32 = 0.15;

// Word for Windows 16.0.19127.20860, Arial, 6–30pt by half points.
// The hinted moves are not a constant share of em (10pt: 3pt up / .5pt
// down; 12pt: 4pt up / .5pt down). Keep this separate from Mac's traces.
const WINDOWS_ARIAL_REGULAR_SCRIPT_MOVES: [[u8; 49]; 2] = [
    [
        5, 5, 5, 5, 6, 6, 6, 7, 6, 7, 8, 7, 8, 9, 9, 9, 10, 10, 11, 11, 11, 12, 12, 12, 13, 12, 13,
        14, 14, 14, 15, 15, 15, 16, 16, 16, 17, 17, 17, 18, 18, 19, 19, 19, 20, 20, 20, 21, 21,
    ],
    [
        1, 1, 1, 1, 2, 2, 1, 1, 1, 2, 2, 2, 1, 2, 2, 2, 2, 2, 2, 3, 2, 2, 2, 3, 3, 3, 2, 2, 3, 3,
        3, 3, 4, 4, 4, 3, 4, 4, 4, 4, 4, 4, 4, 4, 4, 4, 4, 5, 5,
    ],
];

// Regular, Bold, Italic, Bold Italic. Hinted clamping also depends on face.
const WINDOWS_ARIAL_SCRIPT_MOVES: [[[u8; 49]; 2]; 4] = [
    WINDOWS_ARIAL_REGULAR_SCRIPT_MOVES,
    [
        [
            5, 5, 4, 5, 6, 6, 6, 7, 7, 7, 8, 8, 8, 9, 9, 9, 10, 10, 11, 12, 10, 12, 12, 13, 14, 13,
            13, 14, 14, 15, 16, 15, 15, 16, 16, 16, 17, 17, 18, 18, 18, 19, 20, 20, 21, 21, 21, 22,
            22,
        ],
        [
            1, 1, 1, 2, 2, 1, 1, 1, 2, 2, 2, 1, 1, 2, 2, 2, 2, 2, 3, 2, 2, 2, 3, 3, 3, 3, 2, 2, 3,
            3, 3, 3, 3, 4, 3, 3, 3, 4, 4, 4, 3, 4, 4, 4, 4, 4, 4, 5, 5,
        ],
    ],
    [
        [
            5, 5, 5, 5, 6, 6, 6, 7, 6, 8, 9, 9, 7, 8, 9, 9, 10, 10, 11, 11, 11, 12, 12, 12, 13, 12,
            13, 14, 14, 14, 15, 15, 15, 16, 16, 15, 17, 17, 17, 18, 18, 19, 19, 19, 20, 20, 20, 21,
            21,
        ],
        [
            1, 1, 1, 1, 2, 1, 1, 1, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 3, 3, 2, 2, 2, 3,
            3, 3, 3, 3, 4, 4, 3, 3, 4, 4, 4, 4, 4, 4, 4, 4, 4, 4, 5, 5,
        ],
    ],
    [
        [
            5, 5, 5, 5, 6, 6, 6, 7, 7, 7, 8, 8, 8, 9, 9, 10, 11, 11, 11, 11, 11, 13, 13, 13, 14,
            13, 13, 14, 14, 14, 15, 15, 15, 16, 17, 17, 18, 18, 19, 19, 19, 20, 20, 19, 21, 20, 20,
            21, 21,
        ],
        [
            1, 1, 1, 1, 2, 2, 1, 1, 1, 2, 2, 2, 1, 2, 2, 2, 2, 2, 3, 3, 2, 2, 3, 3, 3, 3, 2, 2, 2,
            3, 3, 3, 3, 4, 3, 3, 3, 3, 4, 4, 3, 3, 4, 4, 4, 4, 4, 5, 5,
        ],
    ],
];

// Windows Word 16.0.19127.20936: independent 6–30pt sweeps, all four
// weights/slants. Families: Century, Calibri, Yu Mincho, MS Mincho.
// Sizes and moves are half points; never use these Windows traces on Mac.
// Times New Roman and Courier New follow from the same build's 6–30pt
// sweeps of ten capitals beside unshifted text: both draw at Century's
// sizes, and 12pt Times New Roman rises 4.5pt and drops 1pt.
const WINDOWS_MEASURED_SCRIPT_SIZES: [[u8; 49]; 6] = [
    [
        8, 8, 9, 10, 10, 11, 12, 12, 13, 14, 14, 15, 16, 16, 17, 18, 18, 19, 19, 20, 21, 21, 22,
        23, 23, 24, 25, 25, 26, 27, 27, 28, 29, 29, 30, 31, 31, 32, 32, 33, 34, 34, 35, 36, 36, 37,
        38, 38, 39,
    ],
    [
        8, 8, 9, 10, 10, 11, 12, 12, 13, 14, 14, 15, 16, 16, 17, 18, 18, 19, 19, 20, 21, 21, 22,
        23, 23, 24, 25, 25, 26, 27, 27, 28, 29, 29, 30, 31, 31, 32, 32, 33, 34, 34, 35, 36, 36, 37,
        38, 38, 39,
    ],
    [
        7, 8, 8, 9, 10, 10, 11, 11, 12, 13, 13, 14, 14, 15, 16, 16, 17, 17, 18, 19, 19, 20, 20, 21,
        22, 22, 23, 23, 24, 25, 25, 26, 26, 27, 28, 28, 29, 29, 30, 31, 31, 32, 32, 33, 34, 34, 35,
        35, 36,
    ],
    [
        7, 8, 8, 9, 10, 10, 11, 11, 12, 13, 13, 14, 14, 15, 16, 16, 17, 17, 18, 19, 19, 20, 20, 21,
        22, 22, 23, 23, 24, 25, 25, 26, 26, 27, 28, 28, 29, 29, 30, 31, 31, 32, 32, 33, 34, 34, 35,
        35, 36,
    ],
    [
        8, 8, 9, 10, 10, 11, 12, 12, 13, 14, 14, 15, 16, 16, 17, 18, 18, 19, 19, 20, 21, 21, 22,
        23, 23, 24, 25, 25, 26, 27, 27, 28, 29, 29, 30, 31, 31, 32, 32, 33, 34, 34, 35, 36, 36, 37,
        38, 38, 39,
    ],
    [
        8, 8, 9, 10, 10, 11, 12, 12, 13, 14, 14, 15, 16, 16, 17, 18, 18, 19, 19, 20, 21, 21, 22,
        23, 23, 24, 25, 25, 26, 27, 27, 28, 29, 29, 30, 31, 31, 32, 32, 33, 34, 34, 35, 36, 36, 37,
        38, 38, 39,
    ],
];
const WINDOWS_MEASURED_SCRIPT_MOVES: [[[[u8; 49]; 2]; 4]; 6] = [
    [
        [
            [
                3, 3, 4, 4, 4, 4, 5, 5, 5, 5, 6, 6, 6, 6, 7, 7, 7, 7, 8, 8, 8, 8, 9, 9, 9, 10, 10,
                10, 10, 11, 11, 11, 11, 12, 12, 12, 12, 13, 13, 13, 13, 14, 14, 14, 14, 15, 15, 15,
                15,
            ],
            [
                1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 3, 3,
                3, 3, 3, 3, 3, 3, 3, 3, 3, 3, 3, 3, 3, 3, 4, 4, 4, 4, 4, 4, 4,
            ],
        ],
        [
            [
                3, 3, 4, 4, 4, 4, 5, 5, 5, 5, 6, 6, 6, 6, 7, 7, 7, 7, 8, 8, 8, 8, 9, 9, 9, 10, 10,
                10, 10, 11, 11, 11, 11, 12, 12, 12, 12, 13, 13, 13, 13, 14, 14, 14, 14, 15, 15, 15,
                15,
            ],
            [
                1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 3, 3,
                3, 3, 3, 3, 3, 3, 3, 3, 3, 3, 3, 3, 3, 3, 4, 4, 4, 4, 4, 4, 4,
            ],
        ],
        [
            [
                3, 3, 4, 4, 4, 4, 5, 5, 5, 5, 6, 6, 6, 6, 7, 7, 7, 7, 8, 8, 8, 8, 9, 9, 9, 10, 10,
                10, 10, 11, 11, 11, 11, 12, 12, 12, 12, 13, 13, 13, 13, 14, 14, 14, 14, 15, 15, 15,
                15,
            ],
            [
                1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 3, 3,
                3, 3, 3, 3, 3, 3, 3, 3, 3, 3, 3, 3, 3, 3, 4, 4, 4, 4, 4, 4, 4,
            ],
        ],
        [
            [
                3, 3, 4, 4, 4, 4, 5, 5, 5, 5, 6, 6, 6, 6, 7, 7, 7, 7, 8, 8, 8, 8, 9, 9, 9, 10, 10,
                10, 10, 11, 11, 11, 11, 12, 12, 12, 12, 13, 13, 13, 13, 14, 14, 14, 14, 15, 15, 15,
                15,
            ],
            [
                1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 3, 3,
                3, 3, 3, 3, 3, 3, 3, 3, 3, 3, 3, 3, 3, 3, 4, 4, 4, 4, 4, 4, 4,
            ],
        ],
    ],
    [
        [
            [
                5, 5, 4, 4, 5, 5, 5, 6, 7, 7, 8, 8, 8, 9, 9, 9, 10, 10, 11, 11, 10, 11, 11, 11, 12,
                12, 12, 13, 13, 13, 14, 14, 14, 15, 15, 15, 16, 17, 18, 18, 18, 18, 18, 18, 19, 19,
                19, 20, 20,
            ],
            [
                1, 2, 2, 1, 1, 2, 2, 2, 1, 2, 2, 2, 2, 3, 2, 2, 2, 3, 3, 3, 3, 3, 3, 3, 4, 4, 3, 4,
                4, 4, 4, 5, 4, 4, 4, 5, 5, 4, 4, 5, 5, 5, 5, 5, 5, 5, 6, 6, 5,
            ],
        ],
        [
            [
                5, 5, 4, 4, 5, 5, 5, 6, 7, 7, 8, 8, 8, 9, 9, 9, 10, 10, 11, 11, 10, 11, 11, 11, 12,
                12, 12, 13, 13, 13, 14, 14, 14, 15, 15, 15, 16, 17, 18, 18, 18, 18, 18, 18, 19, 19,
                19, 20, 20,
            ],
            [
                1, 2, 2, 1, 1, 2, 2, 2, 1, 2, 2, 2, 2, 3, 2, 2, 2, 3, 3, 3, 3, 3, 3, 3, 4, 4, 3, 4,
                4, 4, 4, 5, 4, 4, 4, 5, 5, 4, 4, 5, 5, 5, 5, 5, 5, 5, 6, 6, 5,
            ],
        ],
        [
            [
                5, 5, 4, 4, 5, 5, 5, 6, 7, 7, 8, 8, 8, 9, 9, 9, 10, 10, 11, 11, 10, 11, 11, 11, 12,
                12, 12, 13, 13, 13, 14, 14, 14, 15, 15, 15, 16, 17, 18, 18, 18, 18, 18, 18, 19, 19,
                19, 20, 20,
            ],
            [
                1, 2, 2, 1, 1, 2, 2, 2, 1, 2, 2, 2, 2, 3, 2, 2, 2, 3, 3, 3, 3, 3, 3, 3, 4, 4, 3, 4,
                4, 4, 4, 5, 4, 4, 4, 5, 5, 4, 4, 5, 5, 5, 5, 5, 5, 5, 6, 6, 5,
            ],
        ],
        [
            [
                5, 5, 4, 4, 5, 5, 5, 6, 7, 7, 8, 8, 8, 9, 9, 9, 10, 10, 11, 11, 10, 11, 11, 11, 12,
                12, 12, 13, 13, 13, 14, 14, 14, 15, 15, 15, 16, 17, 18, 18, 18, 18, 18, 18, 19, 19,
                19, 20, 20,
            ],
            [
                1, 2, 2, 1, 1, 2, 2, 2, 1, 2, 2, 2, 2, 3, 2, 2, 2, 3, 3, 3, 3, 3, 3, 3, 4, 4, 3, 4,
                4, 4, 4, 5, 4, 4, 4, 5, 5, 4, 4, 5, 5, 5, 5, 5, 5, 5, 6, 6, 5,
            ],
        ],
    ],
    [
        [
            [
                4, 5, 5, 5, 6, 6, 6, 7, 7, 7, 8, 8, 8, 9, 9, 9, 10, 10, 11, 11, 11, 12, 12, 12, 13,
                13, 13, 14, 14, 14, 15, 15, 15, 16, 16, 16, 17, 17, 18, 18, 18, 19, 19, 19, 20, 20,
                20, 21, 21,
            ],
            [
                1, 1, 1, 1, 1, 1, 1, 1, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 3, 3, 3, 3, 3, 3,
                3, 3, 3, 3, 3, 3, 3, 4, 4, 4, 4, 4, 4, 4, 4, 4, 4, 4, 4, 4, 5,
            ],
        ],
        [
            [
                4, 5, 5, 5, 6, 6, 6, 7, 7, 7, 8, 8, 8, 9, 9, 9, 10, 10, 11, 11, 11, 12, 12, 12, 13,
                13, 13, 14, 14, 14, 15, 15, 15, 16, 16, 16, 17, 17, 18, 18, 18, 19, 19, 19, 20, 20,
                20, 21, 21,
            ],
            [
                1, 1, 1, 1, 1, 1, 1, 1, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 3, 3, 3, 3, 3, 3,
                3, 3, 3, 3, 3, 3, 3, 4, 4, 4, 4, 4, 4, 4, 4, 4, 4, 4, 4, 4, 5,
            ],
        ],
        [
            [
                4, 5, 5, 5, 6, 6, 6, 7, 7, 7, 8, 8, 8, 9, 9, 9, 10, 10, 11, 11, 11, 12, 12, 12, 13,
                13, 13, 14, 14, 14, 15, 15, 15, 16, 16, 16, 17, 17, 18, 18, 18, 19, 19, 19, 20, 20,
                20, 21, 21,
            ],
            [
                1, 1, 1, 1, 1, 1, 1, 1, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 3, 3, 3, 3, 3, 3,
                3, 3, 3, 3, 3, 3, 3, 4, 4, 4, 4, 4, 4, 4, 4, 4, 4, 4, 4, 4, 5,
            ],
        ],
        [
            [
                4, 5, 5, 5, 6, 6, 6, 7, 7, 7, 8, 8, 8, 9, 9, 9, 10, 10, 11, 11, 11, 12, 12, 12, 13,
                13, 13, 14, 14, 14, 15, 15, 15, 16, 16, 16, 17, 17, 18, 18, 18, 19, 19, 19, 20, 20,
                20, 21, 21,
            ],
            [
                1, 1, 1, 1, 1, 1, 1, 1, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 3, 3, 3, 3, 3, 3,
                3, 3, 3, 3, 3, 3, 3, 4, 4, 4, 4, 4, 4, 4, 4, 4, 4, 4, 4, 4, 5,
            ],
        ],
    ],
    [
        [
            [
                5, 5, 6, 6, 6, 7, 7, 8, 8, 8, 9, 9, 10, 10, 10, 11, 11, 12, 12, 12, 13, 13, 14, 14,
                14, 15, 15, 16, 16, 16, 17, 17, 18, 18, 18, 19, 19, 20, 20, 20, 21, 21, 22, 22, 22,
                23, 23, 24, 24,
            ],
            [
                2, 2, 2, 1, 2, 2, 2, 3, 2, 2, 2, 3, 3, 3, 2, 3, 3, 3, 4, 3, 3, 4, 4, 4, 5, 5, 4, 4,
                5, 5, 5, 5, 6, 5, 5, 6, 6, 6, 5, 6, 6, 6, 7, 6, 6, 7, 7, 7, 7,
            ],
        ],
        [
            [
                5, 5, 6, 6, 6, 7, 7, 8, 8, 8, 9, 9, 10, 10, 10, 11, 11, 12, 12, 12, 13, 13, 14, 14,
                14, 15, 15, 16, 16, 16, 17, 17, 18, 18, 18, 19, 19, 20, 20, 20, 21, 21, 22, 22, 22,
                23, 23, 24, 24,
            ],
            [
                2, 2, 2, 1, 2, 2, 2, 3, 2, 2, 2, 3, 3, 3, 2, 3, 3, 3, 4, 3, 3, 4, 4, 4, 5, 5, 4, 4,
                5, 5, 5, 5, 6, 5, 5, 6, 6, 6, 5, 6, 6, 6, 7, 6, 6, 7, 7, 7, 7,
            ],
        ],
        [
            [
                5, 5, 6, 6, 6, 7, 7, 8, 8, 8, 9, 9, 10, 10, 10, 11, 11, 12, 12, 12, 13, 13, 14, 14,
                14, 15, 15, 16, 16, 16, 17, 17, 18, 18, 18, 19, 19, 20, 20, 20, 21, 21, 22, 22, 22,
                23, 23, 24, 24,
            ],
            [
                2, 2, 2, 1, 2, 2, 2, 3, 2, 2, 2, 3, 3, 3, 2, 3, 3, 3, 4, 3, 3, 4, 4, 4, 5, 5, 4, 4,
                5, 5, 5, 5, 6, 5, 5, 6, 6, 6, 5, 6, 6, 6, 7, 6, 6, 7, 7, 7, 7,
            ],
        ],
        [
            [
                5, 5, 6, 6, 6, 7, 7, 8, 8, 8, 9, 9, 10, 10, 10, 11, 11, 12, 12, 12, 13, 13, 14, 14,
                14, 15, 15, 16, 16, 16, 17, 17, 18, 18, 18, 19, 19, 20, 20, 20, 21, 21, 22, 22, 22,
                23, 23, 24, 24,
            ],
            [
                2, 2, 2, 1, 2, 2, 2, 3, 2, 2, 2, 3, 3, 3, 2, 3, 3, 3, 4, 3, 3, 4, 4, 4, 5, 5, 4, 4,
                5, 5, 5, 5, 6, 5, 5, 6, 6, 6, 5, 6, 6, 6, 7, 6, 6, 7, 7, 7, 7,
            ],
        ],
    ],
    [
        [
            [
                4, 5, 5, 5, 6, 6, 6, 7, 7, 7, 8, 9, 9, 9, 9, 9, 10, 10, 11, 11, 11, 12, 12, 12, 13,
                13, 14, 15, 15, 14, 15, 15, 15, 16, 16, 16, 17, 17, 18, 18, 19, 20, 20, 20, 21, 21,
                20, 21, 21,
            ],
            [
                1, 1, 1, 2, 2, 1, 1, 2, 2, 2, 2, 2, 2, 2, 2, 2, 3, 2, 2, 2, 3, 3, 3, 2, 3, 2, 3, 3,
                3, 3, 3, 3, 3, 3, 3, 4, 4, 3, 3, 4, 4, 4, 4, 3, 4, 5, 4, 4, 4,
            ],
        ],
        [
            [
                5, 5, 5, 6, 6, 6, 6, 7, 7, 7, 8, 8, 8, 9, 9, 9, 10, 10, 11, 12, 12, 13, 12, 12, 13,
                14, 13, 14, 14, 14, 15, 15, 16, 17, 17, 17, 18, 18, 19, 19, 19, 20, 20, 20, 21, 20,
                20, 21, 21,
            ],
            [
                1, 1, 1, 1, 2, 2, 1, 1, 1, 2, 2, 2, 1, 1, 2, 2, 2, 2, 2, 3, 2, 2, 2, 3, 3, 3, 3, 3,
                3, 3, 3, 3, 4, 4, 4, 3, 3, 4, 4, 4, 4, 5, 4, 4, 4, 4, 5, 5, 5,
            ],
        ],
        [
            [
                4, 5, 5, 5, 6, 6, 6, 7, 7, 8, 9, 9, 9, 9, 9, 9, 10, 10, 11, 11, 11, 12, 12, 12, 13,
                13, 14, 15, 15, 14, 15, 15, 15, 16, 16, 16, 17, 17, 18, 18, 19, 19, 20, 20, 20, 20,
                20, 21, 21,
            ],
            [
                1, 1, 1, 2, 2, 1, 1, 2, 2, 2, 2, 2, 2, 2, 2, 2, 3, 2, 2, 2, 3, 3, 3, 2, 3, 2, 3, 3,
                3, 3, 3, 3, 3, 3, 3, 3, 4, 3, 3, 3, 3, 4, 4, 3, 3, 5, 3, 4, 4,
            ],
        ],
        [
            [
                5, 5, 4, 5, 6, 6, 6, 7, 7, 8, 9, 8, 8, 9, 9, 10, 10, 10, 11, 11, 11, 12, 12, 12,
                13, 13, 13, 14, 15, 15, 15, 16, 15, 17, 16, 16, 17, 17, 18, 18, 18, 19, 20, 20, 21,
                21, 20, 22, 22,
            ],
            [
                1, 1, 1, 1, 1, 2, 1, 1, 1, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 3, 2, 2, 2, 3, 3, 3, 3, 3,
                3, 3, 3, 3, 4, 4, 4, 3, 3, 4, 4, 4, 4, 5, 4, 4, 4, 4, 4, 5, 5,
            ],
        ],
    ],
    [
        [
            [
                3, 5, 4, 4, 5, 5, 5, 6, 5, 6, 7, 6, 6, 7, 7, 7, 8, 8, 9, 9, 9, 9, 9, 10, 10, 11,
                10, 11, 11, 12, 12, 12, 12, 13, 13, 13, 13, 13, 14, 15, 14, 15, 15, 16, 17, 16, 16,
                17, 17,
            ],
            [
                1, 2, 2, 1, 1, 2, 2, 2, 2, 2, 2, 2, 2, 3, 2, 2, 3, 3, 3, 2, 3, 3, 3, 4, 4, 4, 3, 4,
                4, 4, 5, 4, 4, 4, 5, 5, 5, 4, 5, 5, 5, 6, 5, 5, 5, 6, 6, 6, 5,
            ],
        ],
        [
            [
                4, 5, 3, 4, 4, 5, 5, 6, 5, 7, 7, 6, 7, 8, 8, 8, 9, 8, 9, 10, 8, 10, 11, 11, 11, 11,
                11, 12, 12, 11, 12, 12, 12, 14, 14, 14, 14, 15, 16, 15, 15, 15, 15, 16, 17, 17, 17,
                18, 17,
            ],
            [
                2, 2, 1, 2, 2, 2, 2, 2, 2, 2, 3, 2, 2, 2, 3, 2, 2, 3, 3, 3, 4, 4, 3, 4, 4, 4, 4, 5,
                4, 4, 5, 5, 4, 4, 5, 5, 5, 5, 5, 5, 6, 6, 5, 6, 6, 6, 7, 7, 6,
            ],
        ],
        [
            [
                4, 5, 4, 4, 5, 5, 5, 6, 6, 6, 6, 6, 6, 7, 8, 7, 8, 8, 8, 8, 8, 9, 10, 10, 10, 10,
                10, 11, 10, 11, 12, 12, 11, 13, 13, 13, 14, 14, 14, 14, 14, 15, 15, 15, 16, 16, 16,
                17, 16,
            ],
            [
                1, 2, 1, 1, 2, 2, 2, 2, 1, 2, 2, 2, 1, 2, 2, 2, 3, 3, 3, 3, 3, 3, 3, 4, 4, 4, 3, 4,
                4, 4, 5, 4, 4, 4, 5, 5, 5, 4, 4, 5, 5, 5, 5, 5, 5, 6, 6, 6, 5,
            ],
        ],
        [
            [
                3, 4, 4, 4, 5, 6, 5, 6, 6, 6, 7, 8, 6, 7, 7, 8, 9, 8, 9, 9, 9, 10, 10, 10, 10, 11,
                11, 12, 12, 12, 13, 12, 13, 14, 14, 14, 15, 14, 15, 15, 15, 16, 16, 16, 17, 17, 17,
                18, 18,
            ],
            [
                2, 2, 1, 2, 2, 2, 2, 2, 2, 2, 3, 2, 2, 2, 3, 2, 2, 3, 3, 3, 4, 4, 3, 4, 4, 4, 4, 5,
                4, 4, 5, 5, 4, 4, 5, 5, 5, 5, 5, 5, 6, 6, 5, 6, 6, 6, 7, 7, 6,
            ],
        ],
    ],
];

fn windows_measured_script_face(stack: &str) -> Option<usize> {
    let family = stack
        .split(',')
        .next()
        .unwrap_or("")
        .trim()
        .trim_matches(['\'', '"'])
        .to_ascii_lowercase();
    match family.as_str() {
        "century" => Some(0),
        "calibri" => Some(1),
        "yu mincho" | "yumincho" | "游明朝" => Some(2),
        // The Windows MS Gothic and MS Mincho sweeps use the same
        // reduced face size and baseline offsets in every style.
        "ms mincho"
        | "ＭＳ 明朝"
        | "ＭＳ明朝"
        | "ms 明朝"
        | "ms gothic"
        | "ＭＳ ゴシック"
        | "ＭＳゴシック"
        | "ms ゴシック" => Some(3),
        "times new roman" => Some(4),
        "courier new" => Some(5),
        _ => None,
    }
}

fn windows_measured_script_cell(size_pt: f32, stack: &str) -> Option<(usize, usize)> {
    if word_layout_platform() != WordLayoutPlatform::Windows {
        return None;
    }
    let half = size_pt * 2.0;
    if !(12.0..=60.0).contains(&half) || (half - half.round()).abs() >= 1e-4 {
        return None;
    }
    Some((
        windows_measured_script_face(stack)?,
        half.round() as usize - 12,
    ))
}

fn is_arial_script(latin_ascii_stack: &str) -> bool {
    latin_ascii_stack
        .split(',')
        .next()
        .unwrap_or("")
        .trim()
        .trim_matches(['\'', '"'])
        .eq_ignore_ascii_case("Arial")
}

fn is_windows_arial_script(latin_ascii_stack: &str) -> bool {
    word_layout_platform() == WordLayoutPlatform::Windows && is_arial_script(latin_ascii_stack)
}

fn is_windows_cambria_script(stack: &str) -> bool {
    word_layout_platform() == WordLayoutPlatform::Windows
        && stack.split(',').next().is_some_and(|family| {
            family
                .trim()
                .trim_matches(['\'', '"'])
                .eq_ignore_ascii_case("Cambria")
        })
}

// Cambria's OS/2 subscript offset (156/2048 em) is clamped to the
// hinted descent. The half-point moves below agree across all four
// faces at 6–30 pt for both exact and automatic spacing (Word 16.0.19127).
const WINDOWS_CAMBRIA_SUBSCRIPT: [u8; 49] = [
    1, 1, 1, 1, 1, 1, 1, 1, 1, 2, 2, 2, 1, 2, 2, 2, 2, 2, 2, 2, 2, 2, 3, 3, 3, 3, 2, 3, 3, 3, 3, 3,
    3, 3, 3, 4, 4, 4, 4, 4, 4, 4, 4, 4, 4, 4, 4, 4, 4,
];

/// Windows Arial and the four-family 16.0.19127.20936 sweeps retain normal
/// line pitch for raised/lowered text. All 1,568 script rows have exactly
/// the same baseline/page as their controls. The Times New Roman and
/// Courier New sweeps (784 more rows) agree. Explicit `w:position` still
/// contributes to line height; the established Mac policy is unchanged.
pub fn word_ignores_script_shift_for_line_height(latin_ascii_stack: &str) -> bool {
    word_layout_platform() == WordLayoutPlatform::Mac
        || is_windows_arial_script(latin_ascii_stack)
        || is_windows_cambria_script(latin_ascii_stack)
        || windows_measured_script_face(latin_ascii_stack).is_some()
}

/// How far a superscript (`superscript`) or subscript run moves off the
/// baseline, in points: up for a superscript, down for a subscript.
/// `size_pt` is the run's size before [`word_shifted_script_size_pt`]
/// reduces it.
///
/// Word for Mac moves the run by whole half points, the nearest to its share
/// of the size, halves rounding up: in `word-mac-probe-vert-align-sweep`
/// (6–30pt by half points) every superscript and subscript of Century and
/// Yu Mincho, and every MS Mincho superscript, sits exactly that far off
/// the baseline (Yu Mincho 15pt 5.5pt up, Century 11pt 3pt up and 11.5pt
/// 1pt down). Calibri both ways and MS Mincho below the baseline are clamped
/// by no rule of the sizes, so between 6 and 30pt they take the sweep's own
/// half points ([`WORD_MAC_CLAMPED_SCRIPT_MOVES`]).
pub fn word_script_baseline_offset_pt(
    size_pt: f32,
    latin_ascii_stack: &str,
    superscript: bool,
) -> f32 {
    word_script_baseline_offset_for_style_pt(size_pt, latin_ascii_stack, superscript, false, false)
}

/// Uses measured script moves for the supplied face, weight, and slant where available.
pub fn word_script_baseline_offset_for_style_pt(
    size_pt: f32,
    latin_ascii_stack: &str,
    superscript: bool,
    bold: bool,
    italic: bool,
) -> f32 {
    let half_points = size_pt * 2.0;
    if is_windows_cambria_script(latin_ascii_stack) {
        if !superscript && (12.0..=60.0).contains(&half_points) && half_points.fract() == 0.0 {
            return f32::from(WINDOWS_CAMBRIA_SUBSCRIPT[half_points as usize - 12]) * 0.5;
        }
        let units = if superscript { 503.0 } else { 156.0 };
        return (half_points * units / 2048.0).round() * 0.5;
    }
    if is_windows_arial_script(latin_ascii_stack)
        && (12.0..=60.0).contains(&half_points)
        && (half_points - half_points.round()).abs() < 1e-4
    {
        let face = usize::from(bold) + 2 * usize::from(italic);
        return f32::from(
            WINDOWS_ARIAL_SCRIPT_MOVES[face][usize::from(!superscript)]
                [half_points.round() as usize - 12],
        ) / 2.0;
    }
    if let Some((family, size)) = windows_measured_script_cell(size_pt, latin_ascii_stack) {
        let face = usize::from(bold) + 2 * usize::from(italic);
        return f32::from(
            WINDOWS_MEASURED_SCRIPT_MOVES[family][face][usize::from(!superscript)][size],
        ) / 2.0;
    }
    match word_layout_platform() {
        WordLayoutPlatform::Mac => {
            if !bold
                && !italic
                && (12.0..=60.0).contains(&half_points)
                && half_points.fract() == 0.0
                && is_arial_script(latin_ascii_stack)
            {
                return f32::from(
                    MAC_ARIAL_REGULAR_SCRIPT_MOVES[usize::from(!superscript)]
                        [half_points as usize - 12],
                ) / 2.0;
            }
            if let Some(half_points) =
                word_mac_clamped_script_move_half_points(size_pt, latin_ascii_stack, superscript)
            {
                return f32::from(half_points) / 2.0;
            }
            let share = word_mac_script_baseline_offset_em(latin_ascii_stack, superscript);
            // The shares are decimal, so a product that is a half-point tie
            // in exact arithmetic can land just below it.
            ((f64::from(size_pt) * f64::from(share) * 2.0 + 1e-6).round() / 2.0) as f32
        }
        _ if superscript => size_pt * WINDOWS_SUPERSCRIPT_RAISE_EM,
        _ => size_pt * WINDOWS_SUBSCRIPT_LOWER_EM,
    }
}

/// Script moves for ruby guides in points, measured separately from the ruby raise.
pub(crate) fn word_ruby_script_baseline_offset_pt(
    size_pt: f32,
    latin_ascii_stack: &str,
    superscript: bool,
    bold: bool,
    italic: bool,
) -> f32 {
    if word_layout_platform() != WordLayoutPlatform::Mac {
        return word_script_baseline_offset_pt(size_pt, latin_ascii_stack, superscript);
    }
    // Regular Arial guides drop 1pt here, where ordinary subscripts stay on the baseline.
    if !superscript
        && !bold
        && !italic
        && matches!(size_pt, 9.0 | 9.5)
        && is_arial_script(latin_ascii_stack)
    {
        return 1.0;
    }
    word_script_baseline_offset_for_style_pt(size_pt, latin_ascii_stack, superscript, bold, italic)
}

/// Regular Arial moves in half points from 6 to 30pt. See the Word for Mac
/// 16.115.1 `mac-probes-20261108/arial-script-sweep` reference.
const MAC_ARIAL_REGULAR_SCRIPT_MOVES: [[u8; 49]; 2] = [
    [
        5, 5, 5, 5, 6, 6, 6, 7, 7, 8, 9, 9, 8, 10, 9, 9, 10, 10, 11, 11, 11, 12, 12, 12, 13, 13,
        13, 13, 13, 14, 15, 15, 16, 16, 16, 16, 17, 17, 18, 18, 17, 18, 19, 19, 20, 20, 19, 20, 22,
    ],
    [
        0, 1, 1, 1, 1, 1, 0, 0, 1, 1, 2, 2, 2, 2, 2, 2, 2, 2, 2, 3, 3, 3, 2, 2, 3, 3, 3, 3, 4, 3,
        3, 3, 3, 4, 4, 3, 3, 4, 4, 4, 4, 4, 5, 4, 4, 4, 4, 4, 4,
    ],
];

/// Word for Mac 16.114.3's moves, in half points, where it clamps the face's
/// OS/2 offset: `word-mac-probe-vert-align-sweep`, 6 to 30pt by half points.
/// `word-mac-probe-vert-align-sweep-2` draws the same moves with Calibri's
/// East Asian font set to Calibri, Yu Mincho or MS Mincho and with `xx` in
/// place of `12`, so neither the other font nor the glyphs take part.
/// (face, superscript, moves from 6pt up)
const WORD_MAC_CLAMPED_SCRIPT_MOVES: [(MacScriptFace, bool, [u8; 49]); 3] = [
    (
        MacScriptFace::Calibri,
        true,
        [
            4, 4, 4, 4, 5, 5, 5, 6, 7, 7, 8, 8, 8, 9, 8, 8, 9, 9, 11, 11, 11, 12, 12, 12, 12, 12,
            12, 13, 14, 14, 15, 15, 15, 16, 15, 15, 16, 16, 17, 16, 16, 17, 18, 18, 19, 19, 19, 20,
            20,
        ],
    ),
    (
        MacScriptFace::Calibri,
        false,
        [
            1, 1, 2, 1, 1, 1, 2, 2, 2, 2, 2, 2, 2, 3, 3, 2, 3, 3, 3, 3, 3, 3, 3, 4, 4, 4, 3, 4, 4,
            4, 5, 4, 4, 4, 4, 4, 5, 4, 4, 4, 5, 5, 4, 5, 5, 5, 5, 6, 5,
        ],
    ),
    (
        MacScriptFace::MsMincho,
        false,
        [
            2, 2, 2, 1, 2, 2, 2, 3, 2, 2, 2, 3, 3, 3, 3, 3, 3, 3, 4, 3, 3, 4, 4, 4, 5, 5, 4, 4, 5,
            5, 5, 5, 5, 5, 5, 6, 6, 6, 6, 6, 6, 6, 7, 6, 6, 7, 7, 7, 7,
        ],
    ),
];

/// [`WORD_MAC_CLAMPED_SCRIPT_MOVES`]' move for a run of `size_pt`, when its
/// face is one Word clamps and the size is a half point Word was swept at.
fn word_mac_clamped_script_move_half_points(
    size_pt: f32,
    latin_ascii_stack: &str,
    superscript: bool,
) -> Option<u8> {
    let half_points = size_pt * 2.0;
    if half_points.fract() != 0.0 || !(12.0..=60.0).contains(&half_points) {
        return None;
    }
    let face = word_mac_script_face(latin_ascii_stack)?;
    WORD_MAC_CLAMPED_SCRIPT_MOVES
        .iter()
        .find(|(clamped, up, _)| *clamped == face && *up == superscript)
        .map(|(_, _, moves)| moves[half_points as usize - 12])
}

/// The size of the small capitals Word for Windows sets for the lowercase
/// letters of a `w:smallCaps` run: four fifths of the run's size rounded to a
/// half point (9.5pt in 12pt text, 5.5pt in 7pt, 21pt in 26pt). In a
/// superscript or subscript run that is the script size: 6.5pt for the 8pt
/// script of 12pt Times New Roman.
pub fn word_windows_small_caps_size_pt(size_pt: f32) -> f32 {
    ((size_pt * 1.6).round() / 2.0).max(0.5)
}

/// The source-matched script size. Windows Arial and the four captured
/// families use their measured half points; other Windows faces/sizes retain
/// the established 0.66 fallback. Mac retains its face-dependent half points.
pub fn word_shifted_script_size_pt(size_pt: f32, latin_ascii_stack: &str) -> f32 {
    if is_windows_arial_script(latin_ascii_stack) || is_windows_cambria_script(latin_ascii_stack) {
        // The 1331/2048 OS/2 script size, rounded to a half point, is
        // shared by both Word platforms; their baseline moves differ.
        return word_mac_shifted_script_size_pt(size_pt, latin_ascii_stack);
    }
    if let Some((family, size)) = windows_measured_script_cell(size_pt, latin_ascii_stack) {
        return f32::from(WINDOWS_MEASURED_SCRIPT_SIZES[family][size]) / 2.0;
    }
    match word_layout_platform() {
        WordLayoutPlatform::Mac => word_mac_shifted_script_size_pt(size_pt, latin_ascii_stack),
        _ => size_pt * 0.66,
    }
}

/// Whether a glyph's ink past its advance counts against the line's width
/// when deciding where to wrap. Word for Mac 16.114 fits on advances alone:
/// `yokohama_table`'s third column keeps an ＭＳ Ｐゴシック `よ` whose advance
/// ends 0.63pt inside the cell and whose ink ends 0.05pt past it. The ink
/// check stays for Word for Windows, whose traces it was fitted to.
pub fn word_wraps_on_trailing_ink(platform: WordLayoutPlatform) -> bool {
    platform == WordLayoutPlatform::Windows
}

/// Whether `w:balanceSingleByteDoubleByteWidth` widens single-byte glyphs.
/// Word for Mac 16.113 draws every Latin glyph at its own advance with it on;
/// the widening stays for Word for Windows, whose traces it was fitted to.
pub fn word_widens_balanced_single_byte_glyphs(platform: WordLayoutPlatform) -> bool {
    platform == WordLayoutPlatform::Windows
}

/// The authored ASCII space beside a note mark is half an em wide with
/// balanceSingleByteDoubleByteWidth only. Windows Word 16.0.19127.20936: 24
/// probes with Arial, Century and Yu Mincho at 10.5/20pt in modes 12/15 with it
/// on/off. Word for Mac 16.118: 5.25pt at 10.5pt in five documents with it on,
/// the font's own 2.2pt at 10pt in one document with it off.
pub fn word_note_separator_advance_px(
    font_descriptor: &str,
    balance_single_byte_double_byte_width: bool,
) -> Option<f64> {
    if !balance_single_byte_double_byte_width {
        return None;
    }
    let (size_pt, _) = split_font_descriptor(font_descriptor)?;
    (size_pt.is_finite() && size_pt > 0.0).then_some(f64::from(size_pt) * 96.0 / 72.0 * 0.5)
}

/// Word for Mac gives an ASCII space half an em when
/// `w:balanceSingleByteDoubleByteWidth` is on and either neighbour is an East
/// Asian character, an inline object or another space: 5.25pt at 10.5pt and
/// 10pt at 20pt, in Yu Mincho, Century and Bookman Old Style alike (math's
/// `2. 数式`, image-inline, probe `object-spaces`). A space between two
/// single-byte characters (`Hello World`, `A ,数`) keeps its font advance,
/// as does every space without the setting (trust-beneficiary-sale-keep-next).
pub fn word_balanced_space_advance_px(font_descriptor: &str) -> Option<f64> {
    // The caller has already checked the balancing flag and the neighbour.
    // The Windows on/off captures confirm the same half-em box; the normal
    // font's pair kerning still applies to the following glyph.
    word_note_separator_advance_px(font_descriptor, true)
}

/// The family stack [`word_numbering_suffix_space_descriptor`] measures a
/// Word for Mac numbering suffix space in, whatever faces the document names.
pub const WORD_MAC_NUMBERING_SUFFIX_SPACE_STACK: &str = "Arial, 'Liberation Sans', sans-serif";

/// The face Word for Mac sets a numbering label's `w:suff="space"` in: the
/// label's descriptor with its family replaced by Arial. Word for Mac 16.114
/// makes that space 0.278 em of the label size (Arial's and Century's space)
/// whatever face the label, the paragraph mark, the paragraph style, the
/// following run or the document defaults name. Windows 16.0.19127's indent
/// probe confirms the same width when the paragraph mark names MS Mincho.
pub fn word_numbering_suffix_space_descriptor(label_descriptor: &str) -> Option<String> {
    let mut offset = 0;
    for token in label_descriptor.split_inclusive(char::is_whitespace) {
        offset += token.len();
        let trimmed = token.trim_end();
        if trimmed
            .strip_suffix("pt")
            .is_some_and(|size| size.parse::<f32>().is_ok())
        {
            return Some(format!(
                "{}{WORD_MAC_NUMBERING_SUFFIX_SPACE_STACK}",
                &label_descriptor[..offset]
            ));
        }
    }
    None
}

/// Whether `compressPunctuation` narrows East Asian punctuation inside a
/// line. Word for Mac 16.113 keeps `、` before `地` and `」、（` at the full 10.5pt
/// em; the narrowing stays for Word for Windows, whose traces it was fitted to.
pub fn word_compresses_mid_line_punctuation(platform: WordLayoutPlatform) -> bool {
    platform == WordLayoutPlatform::Windows
}

/// Whether `w:balanceSingleByteDoubleByteWidth` turns off the auto-spacing
/// around digits. Word for Mac 16.113 keeps 1/4 em on both sides of `25` in
/// `yokohama_page1`; Word for Windows traces were fitted without it.
pub fn word_balance_suppresses_numeric_auto_space(platform: WordLayoutPlatform) -> bool {
    platform == WordLayoutPlatform::Windows
}

/// Whether a run whose fonts resolve to the Default hint (a direct `w:rFonts`
/// without `w:hint="eastAsia"` or an East Asian face) loses the auto-spacing
/// around its digits. Word for Mac 16.113 keeps 1/4 em on both sides of `7`
/// in `別紙7の` set with `<w:rFonts w:ascii="ＭＳ 明朝"/>`
/// (`trust-beneficiary-sale-keep-next`); the suppression stays for Word for
/// Windows, whose traces it was fitted to.
pub fn word_default_hint_suppresses_numeric_auto_space(platform: WordLayoutPlatform) -> bool {
    platform == WordLayoutPlatform::Windows
}

/// The East Asian advance scale for `compressPunctuation` paragraphs without
/// a grid. Word for Mac 16.113 sets every 10.5pt MS Mincho glyph, punctuation
/// included, at 10.5pt; the 1% stays for Word for Windows, whose traces it was
/// fitted to.
pub fn word_compressed_punctuation_east_asian_advance_scale() -> f64 {
    match word_layout_platform() {
        WordLayoutPlatform::Windows => crate::constants::EAST_ASIA_FE_ADVANCE_SCALE,
        WordLayoutPlatform::Mac => 1.0,
    }
}

/// Classify known Windows faces using original Word family-case controls.
/// Keep descriptor parsing and Mac family classification unchanged.
pub(crate) fn windows_metric_family(family: &str) -> &str {
    const FAMILIES: [&str; 9] = [
        "Arial",
        "Calibri",
        "Times New Roman",
        "Aptos",
        "Aptos Display",
        "Yu Mincho",
        "MS Mincho",
        "Century",
        "Bookman Old Style",
    ];
    if FAMILIES.contains(&family) {
        return family;
    }
    FAMILIES
        .into_iter()
        .find(|known| family.eq_ignore_ascii_case(known))
        .unwrap_or(family)
}

fn metric_family_for_platform(family: &str) -> &str {
    if word_layout_platform() == WordLayoutPlatform::Windows {
        windows_metric_family(family)
    } else {
        family
    }
}

// Windows Word 16.0, compatibility modes 12 and 15, 9–18pt Latin
// letters and digits between MS Mincho glyphs. The right gap is half
// the selected face's OS/2 xAvgCharWidth, or a quarter em with balancing.
// Index faces as regular, italic, bold, bold italic. Lato uses a 2000-unit em.
fn windows_mixed_script_spacing(
    family: &str,
    size_pt: f32,
    style: (bool, bool),
    balanced: bool,
) -> Option<WordAutoSpace> {
    let (averages, units) = match family {
        "Cambria" => ([1260, 1111, 1228, 1198], 2048.0),
        "Segoe UI" => ([1103, 1113, 1208, 1206], 2048.0),
        "Tahoma" => ([910, 910, 1036, 1036], 2048.0),
        "Verdana" => ([1041, 1041, 1163, 1163], 2048.0),
        "Garamond" => ([793, 664, 865, 865], 2048.0),
        "Courier New" => ([1229; 4], 2048.0),
        "Lato" => ([1108, 1045, 1127, 1065], 2000.0),
        _ => return None,
    };
    let index = usize::from(style.0) * 2 + usize::from(style.1);
    Some(WordAutoSpace {
        em_px: f64::from(size_pt) * 96.0 / 72.0,
        trailing_share: if balanced {
            1.0
        } else {
            2.0 * f64::from(averages[index]) / units
        },
    })
}

/// Windows Word 16.0.19127 EMF origins in contract.docx leave a quarter em
/// on both sides of balanced Times New Roman letters next to Japanese text.
/// Without balancing, the trailing gap uses half the face's OS/2 average width.
/// Yu Mincho's 9.5–16pt mixed-script sweeps use a quarter em on both sides.
/// Regular fixed-pitch MS faces also use the authored run's quarter em,
/// observed at 10.5/11/20pt in the original Windows exact-line/grid probe.
/// Other faces retain their measured policy until their origins are captured.
pub(crate) fn word_windows_latin_auto_space_metrics(
    font_descriptor: &str,
    balanced: bool,
) -> Option<WordAutoSpace> {
    let (size_pt, family) = split_font_descriptor(font_descriptor)?;
    let family = family.split(',').next()?.trim().trim_matches(['\'', '"']);
    let family = windows_metric_family(family);
    if !size_pt.is_finite() || size_pt <= 0.0 {
        return None;
    }
    if matches!(
        family,
        "游明朝"
            | "Yu Mincho"
            | "YuMincho"
            | "YuMincho-Regular"
            | "MS Mincho"
            | "ＭＳ 明朝"
            | "MS 明朝"
            | "ＭＳ明朝"
            | "SimSun"
            | "宋体"
            // Word uses a quarter cell before and after a Latin letter
            // in these Japanese faces, even for proportional letters.
            | "HG丸ｺﾞｼｯｸM-PRO"
            | "HGMaruGothicMPRO"
            | "メイリオ"
            | "Meiryo"
            | "Meiryo UI"
            | "Microsoft YaHei"
            | "微软雅黑"
            | "Microsoft YaHei UI"
    ) || (is_word_monospace_family(family) && !font_descriptor_style(font_descriptor).1)
    {
        return Some(WordAutoSpace {
            em_px: f64::from(size_pt) * 96.0 / 72.0,
            trailing_share: 1.0,
        });
    }
    if matches!(family, "Aptos" | "Aptos Display") {
        // Word 16.0.19127.20936, Aptos 2.01: all four styles and modes
        // 12/14/15 retain the half-average Latin-to-CJK gap with balancing
        // both off and on. The same original font metrics apply to digits.
        return word_windows_numeric_auto_space_metrics(font_descriptor);
    }
    let style = font_descriptor_style(font_descriptor);
    if family == "Arial" {
        // Original Windows Word PDFs embed 980-unit bold/bold-italic and
        // 904-unit regular/italic OS/2 averages in a 2048-unit em.
        let average = if style.0 { 980.0 } else { 904.0 };
        return Some(WordAutoSpace {
            em_px: f64::from(size_pt) * 96.0 / 72.0,
            trailing_share: 2.0 * average / 2048.0,
        });
    }
    if family == "Calibri" {
        // The original bold-italic font has xAvgCharWidth=1099,
        // versus 1098 for bold and 1067 for regular/italic.
        let average = match style {
            (true, true) => 1099.0,
            (true, false) => 1098.0,
            (false, _) => 1067.0,
        };
        return Some(WordAutoSpace {
            em_px: f64::from(size_pt) * 96.0 / 72.0,
            trailing_share: if balanced {
                1.0
            } else {
                2.0 * average / 2048.0
            },
        });
    }
    if matches!(family, "Century" | "Bookman Old Style") {
        // Word 16.0.19127.20936 original XPS font programs: Century's
        // synthetic styles retain 951; Bookman has four distinct faces.
        // Original balanced/unbalanced controls retain the same Latin gap.
        let average = match family {
            "Century" => 951.0,
            _ => [1008.0, 988.0, 1079.0, 1102.0][usize::from(style.0) * 2 + usize::from(style.1)],
        };
        return Some(WordAutoSpace {
            em_px: f64::from(size_pt) * 96.0 / 72.0,
            trailing_share: 2.0 * average / 2048.0,
        });
    }
    if family != "Times New Roman" {
        return windows_mixed_script_spacing(family, size_pt, style, balanced);
    }
    let trailing_share = if balanced {
        1.0
    } else {
        let units = match font_descriptor_style(font_descriptor) {
            (true, true) => 844.0,
            (true, false) => 874.0,
            (false, true) => 823.0,
            (false, false) => 821.0,
        };
        2.0 * units / 2048.0
    };
    Some(WordAutoSpace {
        em_px: f64::from(size_pt) * 96.0 / 72.0,
        trailing_share,
    })
}

/// Realize the start of a Windows legacy GDI justification run on the
/// same 600dpi grid as its measured font cells. Keep the line's wrapping
/// width unchanged; only the custom draw/caret origin is realized.
pub fn word_windows_legacy_justification_origin_px(
    platform: WordLayoutPlatform,
    compatibility_mode: Option<u32>,
    origin_px: f64,
) -> f64 {
    if platform != WordLayoutPlatform::Windows
        || !matches!(compatibility_mode, Some(12 | 14))
        || !origin_px.is_finite()
    {
        return origin_px;
    }
    const DEVICE_PIXELS_PER_CSS_PIXEL: f64 = 600.0 / 96.0;
    (origin_px * DEVICE_PIXELS_PER_CSS_PIXEL).round() / DEVICE_PIXELS_PER_CSS_PIXEL
}

/// The OS/2 `xAvgCharWidth` of a face in its 2048-unit em, for the faces
/// whose original font programs were read.
fn word_windows_average_width_units(descriptor: &str) -> Option<f64> {
    let (_, family) = split_font_descriptor(descriptor)?;
    let family = family.split(',').next()?.trim().trim_matches(['\'', '"']);
    let family = windows_metric_family(family);
    if family.eq_ignore_ascii_case("Courier New") {
        return Some(1229.0);
    }
    if !matches!(
        family,
        "Arial"
            | "Calibri"
            | "Times New Roman"
            | "Aptos"
            | "Aptos Display"
            | "Century"
            | "Bookman Old Style"
    ) {
        return None;
    }
    word_windows_latin_auto_space_metrics(descriptor, false)
        .map(|metrics| metrics.trailing_share * 1024.0)
}

/// The OS/2 `xAvgCharWidth` of a face at its size (px), where known.
pub(crate) fn word_windows_average_character_width_px(descriptor: &str) -> Option<f64> {
    Some(word_windows_average_width_units(descriptor)? * font_em_px(descriptor)? / 2048.0)
}

/// The advance of a glyph in a run with a character scale (`w:w`) in Word
/// for Windows, given its unscaled advance.
///
/// Word 16.0.19127.20936 requests the scaled face by its average character
/// width, a whole number of font units: `floor(xAvgCharWidth * scale)`. Each
/// advance is then the glyph's own advance times that width over the
/// average, rounded to a whole unit. At 50% a Times New Roman (average 821)
/// `n` of 1024 units is 511 units wide, not 512, and an `m` of 1593 units is
/// 796; at 33% they are 337 and 524 (exact scaling gives 337.9 and 525.7).
/// The widths are the same fraction of the em from 8pt to 20pt.
///
/// `None` for a face whose average is not known and for a scale that is not
/// a whole percentage (a fitted width, not a `w:w` value).
pub(crate) fn word_windows_scaled_advance_px(
    descriptor: &str,
    advance_px: f64,
    scale: f64,
) -> Option<f64> {
    const UNITS_PER_EM: f64 = 2048.0;
    let percent = (scale * 100.0).round();
    if (scale * 100.0 - percent).abs() > 1e-4 || !advance_px.is_finite() {
        return None;
    }
    if uses_windows_fixed_cell_scale(descriptor) {
        return Some(advance_px * fixed_cell_scale(percent));
    }
    let average = word_windows_average_width_units(descriptor)?;
    let em_px = font_em_px(descriptor)?;
    let width = (average * percent / 100.0 + 1e-9).floor();
    if width < 1.0 {
        return None;
    }
    let mut units = advance_px / em_px * UNITS_PER_EM;
    // The measured advance is a whole number of units up to float error.
    if (units - units.round()).abs() < 1e-3 {
        units = units.round();
    }
    Some((units * width / average + 0.5 + 1e-9).floor() * em_px / UNITS_PER_EM)
}

/// Word for Windows uses 128 design units per fixed cell for these faces.
/// The printer separately scales the average width in whole device dots.
pub fn uses_windows_fixed_cell_scale(descriptor: &str) -> bool {
    split_font_descriptor(descriptor).is_some_and(|(_, family)| {
        matches!(
            family.trim_matches(['\'', '"']),
            "ＭＳ 明朝"
                | "MS 明朝"
                | "MS Mincho"
                | "ＭＳ明朝"
                | "ＭＳ ゴシック"
                | "MS ゴシック"
                | "MS Gothic"
                | "ＭＳゴシック"
        )
    })
}

pub(crate) fn fixed_cell_scale(percent: f64) -> f64 {
    (percent * 128.0 / 100.0).floor() / 128.0
}

/// Whether the requested face is MS PMincho, MS PGothic or Meiryo UI, which
/// set kana and marks at their own widths. Meiryo is not one of them.
pub(crate) fn is_proportional_japanese_face(font_descriptor: &str) -> bool {
    split_font_descriptor(font_descriptor).is_some_and(|(_, family)| {
        matches!(
            family.trim_matches(['\'', '"']),
            "ＭＳ Ｐ明朝"
                | "ＭＳＰ明朝"
                | "MS PMincho"
                | "ＭＳ Ｐゴシック"
                | "ＭＳＰゴシック"
                | "MS PGothic"
                | "Meiryo UI"
        )
    })
}

/// The advance of a character of MS Mincho or MS Gothic at a character scale
/// (`w:w`) in Word for Mac 16.118, which cuts the scale to a 128th: at 99% a
/// 10pt character advances 9.84pt. Yu Mincho and Meiryo UI keep the scale.
pub(crate) fn word_mac_scaled_advance_px(
    descriptor: &str,
    advance_px: f64,
    scale: f64,
) -> Option<f64> {
    word_fixed_east_asian_em_px(descriptor)?;
    let (_, family) = split_font_descriptor(descriptor)?;
    if matches!(
        metric_family_for_platform(family.trim_matches(['\'', '"'])),
        "游明朝" | "Yu Mincho" | "YuMincho" | "YuMincho-Regular"
    ) {
        return None;
    }
    Some(advance_px * (scale * 128.0 + 1e-6).floor() / 128.0)
}

/// The average width used by Windows Word's compatibility-mode-14 mixed
/// justification. Reuse the original font-program metrics for known Latin
/// faces; other faces and Mac retain their established allocation.
pub fn word_windows_legacy_justification_space_target_px(
    descriptor: &str,
    balanced_distinct_japanese: bool,
) -> Option<f64> {
    let average = word_windows_legacy_justification_average_width_px(descriptor)?;
    if balanced_distinct_japanese
        && matches!(
            word_ascii_metrics(descriptor),
            Some(WordAsciiMetrics::TimesNewRoman(..))
        )
    {
        // Original mode-12/14 Times + explicit Japanese controls reserve a
        // half-em word-space cell before distributing the remaining width.
        let (size, _) = split_font_descriptor(descriptor)?;
        Some(f64::from(size) * 96.0 / 72.0 * 0.5)
    } else {
        Some(average)
    }
}

pub fn word_windows_legacy_justification_average_width_px(descriptor: &str) -> Option<f64> {
    if word_layout_platform() != WordLayoutPlatform::Windows {
        return None;
    }
    let (_, family) = split_font_descriptor(descriptor)?;
    let family = family.split(',').next()?.trim().trim_matches(['\'', '"']);
    let family = windows_metric_family(family);
    if !matches!(
        family,
        "Arial"
            | "Calibri"
            | "Times New Roman"
            | "Aptos"
            | "Aptos Display"
            | "Century"
            | "Bookman Old Style"
            | "Yu Mincho"
            | "游明朝"
            | "YuMincho"
            | "YuMincho-Regular"
            | "MS Mincho"
            | "ＭＳ 明朝"
            | "MS 明朝"
            | "ＭＳ明朝"
    ) {
        return None;
    }
    word_windows_latin_auto_space_metrics(descriptor, false)
        .map(|metrics| 2.0 * metrics.trailing_gap_px(false))
}

/// Whether `descriptor` names Times New Roman or a face Word for Windows
/// measures as it.
pub(crate) fn is_times_new_roman_descriptor(descriptor: &str) -> bool {
    split_font_descriptor(descriptor)
        .and_then(|(_, family)| family.split(',').next())
        .is_some_and(|family| {
            windows_metric_family(family.trim().trim_matches(['\'', '"'])) == "Times New Roman"
        })
}

/// Numeric boundaries independently observed beside a fixed Japanese face.
/// The original Aptos metrics are shared with the independently captured
/// Latin-letter boundaries. Mac policy remains separate.
pub(crate) fn word_windows_numeric_auto_space_metrics(descriptor: &str) -> Option<WordAutoSpace> {
    let (size_pt, family) = split_font_descriptor(descriptor)?;
    let family = family.split(',').next()?.trim().trim_matches(['\'', '"']);
    let family = windows_metric_family(family);
    if !size_pt.is_finite() || size_pt <= 0.0 {
        return None;
    }
    // Times New Roman digits leave half their face's average width before
    // MS Mincho kana, as its letters do: `1あ` at 12pt is 8.4pt apart.
    if matches!(family, "Arial" | "Calibri" | "Times New Roman" | "Century") {
        return word_windows_latin_auto_space_metrics(descriptor, false);
    }
    // Original Word 16.0.19127.20936 controls use the Aptos 2.01
    // OS/2 xAvgCharWidth for the digit-to-Japanese half-average gap.
    // Windows Latin and numeric boundaries share these original face metrics.
    let (bold, italic) = font_descriptor_style(descriptor);
    let style = usize::from(bold) * 2 + usize::from(italic);
    let average = match family {
        "Aptos" => [1148.0, 1150.0, 1202.0, 1204.0][style],
        "Aptos Display" => [1105.0, 1105.0, 1161.0, 1161.0][style],
        _ => return windows_mixed_script_spacing(family, size_pt, (bold, italic), false),
    };
    Some(WordAutoSpace {
        em_px: f64::from(size_pt) * 96.0 / 72.0,
        trailing_share: 2.0 * average / 2048.0,
    })
}

/// Windows balanced cells for faces whose font-average policy has been
/// checked independently of the following Latin letter. Regular Arial retains
/// its established cell/kerning path: an average alone shifts EMF origins in
/// long justified paragraphs, so its printer-metric correction remains open.
pub(crate) fn word_windows_balanced_latin_space_advance_px(descriptor: &str) -> Option<f64> {
    let (_, family) = split_font_descriptor(descriptor)?;
    let family = family.trim().trim_matches(['\'', '"']);
    let family = windows_metric_family(family);
    if !matches!(
        family,
        "Arial"
            | "Calibri"
            | "Times New Roman"
            | "Aptos"
            | "Aptos Display"
            | "Century"
            | "Bookman Old Style"
    ) || (family == "Arial" && font_descriptor_style(descriptor) == (false, false))
    {
        return None;
    }
    word_windows_latin_auto_space_metrics(descriptor, false)
        .map(|metrics| 2.0 * metrics.trailing_gap_px(false))
}

/// [`WordAutoSpace`] for a glyph drawn with `font_descriptor` in Word for Mac,
/// or `None` for a face whose `xAvgCharWidth` is not known. Word for Windows
/// keeps its COM-traced gaps: 2.25pt after an MS Mincho digit in
/// `yokohama_page1`, where Word for Mac leaves 1/4 em.
pub fn word_auto_space_metrics(font_descriptor: &str) -> Option<WordAutoSpace> {
    word_auto_space_metrics_with_balance(font_descriptor, false)
}

/// Balanced SBCS/DBCS spacing uses a quarter em on both sides, so it does
/// not require the Latin face's average-width metric. Unbalanced unknown
/// faces retain the ordinary host fallback.
pub fn word_auto_space_metrics_with_balance(
    font_descriptor: &str,
    balance_single_byte_double_byte_width: bool,
) -> Option<WordAutoSpace> {
    if word_layout_platform() != WordLayoutPlatform::Mac {
        return None;
    }
    WORD_AUTO_SPACE_METRICS.with(|cell| {
        let mut cached = cell.borrow_mut();
        if let Some((descriptor, balance, metrics)) = cached.as_ref() {
            if descriptor == font_descriptor && *balance == balance_single_byte_double_byte_width {
                return *metrics;
            }
        }
        let metrics =
            parse_word_auto_space_metrics(font_descriptor, balance_single_byte_double_byte_width);
        if let Some((descriptor, balance, cached_metrics)) = cached.as_mut() {
            descriptor.clear();
            descriptor.push_str(font_descriptor);
            *balance = balance_single_byte_double_byte_width;
            *cached_metrics = metrics;
        } else {
            *cached = Some((
                font_descriptor.to_owned(),
                balance_single_byte_double_byte_width,
                metrics,
            ));
        }
        metrics
    })
}

fn parse_word_auto_space_metrics(
    font_descriptor: &str,
    balance_single_byte_double_byte_width: bool,
) -> Option<WordAutoSpace> {
    #[cfg(test)]
    WORD_AUTO_SPACE_DESCRIPTOR_PARSES.with(|count| count.set(count.get() + 1));
    let (size_pt, family) = split_font_descriptor(font_descriptor)?;
    let em_px = f64::from(size_pt) * 96.0 / 72.0;
    if balance_single_byte_double_byte_width {
        return (em_px.is_finite() && em_px > 0.0).then_some(WordAutoSpace {
            em_px,
            trailing_share: 1.0,
        });
    }
    if word_east_asian_font_vertical_units(family).is_some() {
        return Some(WordAutoSpace {
            em_px,
            trailing_share: 1.0,
        });
    }
    let (bold, italic) = font_descriptor_style(font_descriptor);
    let family = family
        .trim()
        .trim_matches(|ch| ch == '\'' || ch == '"')
        .trim();
    let average_units = match (family, bold, italic) {
        ("Times New Roman", true, _) => 874.0,
        ("Times New Roman", false, true) => 823.0,
        ("Times New Roman", false, false) => 821.0,
        ("Arial", true, _) => 980.0,
        ("Arial", false, _) => 904.0,
        ("Century", false, false) => 951.0,
        // Official Aptos 2.01 OS/2 average width also matches original Word i→CJK origins.
        ("Aptos", false, false) => 1148.0,
        // Mac Noto PDF's repeated digit→CJK origins leave 0.28515625em,
        // the same quarter-em rule with 1168/2048 average character units.
        ("Noto Sans", false, false) => 1168.0,
        ("Calibri", true, _) => 1098.0,
        ("Calibri", false, _) => 1067.0,
        ("Calibri Light", false, _) => 1065.0,
        ("Cambria", true, _) => 1228.0,
        ("Cambria", false, true) => 1111.0,
        ("Cambria", false, false) => 1260.0,
        ("Verdana", true, _) => 1163.0,
        ("Verdana", false, _) => 1041.0,
        _ => return None,
    };
    Some(WordAutoSpace {
        em_px,
        trailing_share: 2.0 * average_units / 2048.0,
    })
}

thread_local! {
    // Own the descriptor because callers can mutate their font buffer. Keep
    // one entry per thread, including misses, so cache size cannot grow with
    // document fonts. Balance affects unknown-face fallback and is part of
    // the key; the platform is checked before consulting these Mac metrics.
    static WORD_AUTO_SPACE_METRICS: std::cell::RefCell<Option<(String, bool, Option<WordAutoSpace>)>> =
        const { std::cell::RefCell::new(None) };
    #[cfg(test)]
    static WORD_AUTO_SPACE_DESCRIPTOR_PARSES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    // Own the descriptor: callers reuse buffers between runs, so pointer keys
    // could return a previous font's width. One entry also bounds cache memory.
    static WORD_FIXED_ASCII_ADVANCE: std::cell::RefCell<Option<(String, WordLayoutPlatform, Option<WordAsciiMetrics>)>> =
        const { std::cell::RefCell::new(None) };
    #[cfg(test)]
    static WORD_FIXED_ASCII_DESCRIPTOR_PARSES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    #[cfg(test)]
    pub(crate) static WORD_FIXED_ASCII_DESCRIPTOR_LOOKUPS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// MS Mincho and MS Gothic's printable ASCII advance is half an em, even when the host
/// substitutes a proportional face. Word's committed Yokohama PDF references
/// put adjacent 10.5pt digits, parentheses and commas 5.25pt apart.
/// Synthetic bold adds 1/50 em on Mac. Proportional MS PMincho/PGothic and
/// unrelated fallback families keep host metrics.
#[inline]
pub fn word_fixed_ascii_advance_px(font_descriptor: &str) -> Option<f64> {
    match word_ascii_metrics(font_descriptor)? {
        WordAsciiMetrics::Fixed(advance) => Some(advance),
        WordAsciiMetrics::YuMincho(_, _)
        | WordAsciiMetrics::YuMinchoBold(_, _, _)
        | WordAsciiMetrics::YuGothicLight(_)
        | WordAsciiMetrics::YuGothicLightBold(_)
        | WordAsciiMetrics::Century(..)
        | WordAsciiMetrics::CenturyBold(..)
        | WordAsciiMetrics::NotoSansJp(_)
        | WordAsciiMetrics::NotoSans(_)
        | WordAsciiMetrics::Calibri(_, _)
        | WordAsciiMetrics::Cambria(_)
        | WordAsciiMetrics::Aptos(_, _)
        | WordAsciiMetrics::Bookman(_)
        | WordAsciiMetrics::TimesNewRoman(_, _, _)
        | WordAsciiMetrics::ArialWindows(_)
        | WordAsciiMetrics::ArialWindowsStyled(..) => None,
    }
}

#[derive(Clone, Copy, Debug)]
pub(crate) enum WordAsciiMetrics {
    Fixed(f64),
    // Kerning-only font facts, consumed exclusively by the Windows branch.
    ArialWindows(f64),
    ArialWindowsStyled(f64, usize),
    // Pixels per font unit, resolved once rather than divided per glyph.
    // Pixels per font unit; whether source-observed Mac upright facts apply.
    YuMincho(f64, bool),
    YuMinchoBold(f64, bool, f64),
    YuGothicLight(f64),
    YuGothicLightBold(f64),
    Century(f64, WordLayoutPlatform),
    CenturyBold(f64, WordLayoutPlatform),
    NotoSansJp(f64),
    NotoSans(f64),
    Calibri(f64, bool),
    Cambria(f64),
    Aptos(f64, usize),
    Bookman(f64),
    TimesNewRoman(f64, bool, bool),
}

// Numeric hmtx facts from unchanged Word Mac PDFs and the archived
// partial-grid Word coordinate probe (regular X). Index is printable ASCII
// minus space. Zero keeps host metrics for unobserved glyphs.
const WORD_CALIBRI_ASCII_UNITS: [u16; 95] = [
    463, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 627, 517, 791, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 1185, 1114, 1092, 1260, 1000, 941, 1292, 1276, 516, 0, 1064, 861, 1751, 1322, 1356,
    1058, 1378, 1112, 941, 998, 0, 1162, 1822, 1063, 998, 959, 628, 0, 628, 0, 0, 0, 981, 1076,
    866, 1076, 1019, 625, 964, 1076, 470, 490, 931, 470, 1636, 1076, 1080, 1076, 1076, 714, 801,
    686, 1076, 925, 1464, 887, 927, 809, 0, 0, 0, 0,
];
const WORD_CALIBRI_BOLD_ASCII_UNITS: [u16; 95] = [
    463, 0, 0, 0, 0, 0, 0, 0, 638, 638, 0, 0, 528, 627, 547, 0, 0, 1038, 1038, 1038, 1038, 0, 0, 0,
    0, 0, 565, 0, 0, 0, 0, 0, 0, 1241, 1148, 1084, 1291, 999, 940, 1305, 1292, 546, 0, 0, 866,
    1790, 1349, 1385, 1090, 0, 1153, 968, 1014, 1337, 1211, 0, 0, 0, 0, 0, 880, 0, 0, 1020, 0,
    1011, 1099, 857, 1099, 1031, 648, 971, 1099, 503, 0, 983, 503, 1666, 1099, 1101, 1099, 0, 728,
    817, 710, 1099, 969, 1526, 941, 970, 0, 0, 0, 0, 0,
];

// Source-matched Calibri Title runs in 40 original Word PDFs, at 22/24pt.
// Subtract the observed hmtx and source tracking from adjacent origins;
// round median design units, treating <2 units as PDF positioning noise.
// The observed pairs include zero adjustments; missing pairs keep the
// host path. A fixed compile-time table avoids per-glyph maps/allocations.
static WORD_CALIBRI_PAIR_UNITS: [i16; 95 * 95] = {
    let pairs = [
        // Also observed in the 20pt Word Mac kern-default probe.
        (b'A', b'V', -90),
        (b'T', b'x', -91),
        (b'W', b'a', -70),
        (b' ', b'/', 0),
        (b' ', b'A', 0),
        (b' ', b'B', 0),
        (b' ', b'C', 0),
        (b' ', b'D', 0),
        (b' ', b'E', 0),
        (b' ', b'F', 0),
        (b' ', b'H', 0),
        (b' ', b'I', 0),
        (b' ', b'M', 0),
        (b' ', b'N', 0),
        (b' ', b'O', 0),
        (b' ', b'P', 0),
        (b' ', b'R', 0),
        (b' ', b'S', 0),
        (b' ', b'T', 0),
        (b' ', b'V', 0),
        (b' ', b'W', 0),
        (b' ', b'Z', 0),
        (b' ', b'a', 0),
        (b'-', b'L', 0),
        (b'-', b'P', 0),
        (b'-', b'W', 0),
        (b'/', b' ', 0),
        (b'/', b'F', 0),
        (b'A', b'B', 0),
        (b'A', b'G', -16),
        (b'A', b'R', 0),
        (b'A', b'l', 0),
        (b'A', b'n', 0),
        (b'A', b'u', 0),
        (b'B', b'L', 0),
        (b'B', b'o', 0),
        (b'C', b' ', 0),
        (b'C', b'O', -19),
        (b'C', b'P', 0),
        (b'C', b'T', 9),
        (b'C', b'V', 0),
        (b'C', b'a', 0),
        (b'C', b'e', 0),
        (b'C', b'o', 0),
        (b'C', b'r', 0),
        (b'D', b'O', 0),
        (b'D', b'e', 0),
        (b'D', b'i', 0),
        (b'E', b' ', 0),
        (b'E', b'C', -24),
        (b'E', b'Q', -31),
        (b'E', b'R', 0),
        (b'E', b'S', -20),
        (b'E', b'd', -30),
        (b'E', b'n', 0),
        (b'F', b' ', 0),
        (b'F', b'i', 0),
        (b'F', b'l', 0),
        (b'F', b'o', -29),
        (b'G', b'E', 0),
        (b'H', b'Y', 0),
        (b'H', b'e', 0),
        (b'H', b'i', 0),
        (b'H', b'o', 0),
        (b'I', b'A', 0),
        (b'I', b'F', 0),
        (b'I', b'N', 0),
        (b'I', b'O', 0),
        (b'I', b'm', 0),
        (b'I', b'n', 0),
        (b'K', b' ', 0),
        (b'L', b'E', 0),
        (b'L', b'I', 0),
        (b'L', b'e', 0),
        (b'M', b'P', 0),
        (b'M', b'a', 0),
        (b'M', b'e', 0),
        (b'N', b'K', 0),
        (b'N', b'P', 0),
        (b'N', b'o', 0),
        (b'N', b'u', 0),
        (b'O', b'C', 0),
        (b'O', b'M', 0),
        (b'O', b'N', 0),
        (b'O', b'P', 0),
        (b'O', b'b', 0),
        (b'O', b'f', 0),
        (b'O', b'r', 0),
        (b'O', b'u', 0),
        (b'O', b'v', 0),
        (b'P', b'A', -152),
        (b'P', b'E', 0),
        (b'P', b'R', 0),
        (b'P', b'a', -45),
        (b'P', b'o', -41),
        (b'P', b'r', 0),
        (b'Q', b' ', 0),
        (b'R', b'E', 0),
        (b'R', b'I', 0),
        (b'R', b'L', 0),
        (b'R', b'O', -21),
        (b'R', b'T', -21),
        (b'R', b'e', -36),
        (b'R', b'o', -42),
        (b'S', b' ', 0),
        (b'S', b'E', 0),
        (b'S', b'e', 0),
        (b'S', b'h', 0),
        (b'S', b'i', 0),
        (b'S', b'o', 0),
        (b'S', b'p', 0),
        (b'S', b'q', 0),
        (b'T', b'I', 0),
        (b'T', b'O', -58),
        (b'T', b'Y', 0),
        (b'T', b'a', -160),
        (b'T', b'e', -182),
        (b'T', b'h', 0),
        (b'T', b'i', 0),
        (b'T', b'o', -182),
        (b'V', b'A', -95),
        (b'V', b'e', -102),
        (b'V', b'i', 0),
        (b'W', b'i', 0),
        (b'W', b'o', -86),
        (b'W', b'r', -61),
        (b'Y', b' ', 0),
        (b'Y', b'P', 0),
        (b'Z', b' ', 0),
        (b'a', b'b', 0),
        (b'a', b'c', 0),
        (b'a', b'd', 0),
        (b'a', b'g', 0),
        (b'a', b'l', 0),
        (b'a', b'n', 0),
        (b'a', b'p', 0),
        (b'a', b'r', 0),
        (b'a', b's', 0),
        (b'a', b't', -20),
        (b'a', b'u', 0),
        (b'a', b'v', -34),
        (b'b', b'e', 0),
        (b'b', b'i', 0),
        (b'b', b'j', 0),
        (b'b', b'l', 0),
        (b'c', b'a', -18),
        (b'c', b'e', 0),
        (b'c', b'h', 0),
        (b'c', b'i', 0),
        (b'c', b't', 0),
        (b'c', b'y', 0),
        (b'd', b' ', 0),
        (b'd', b'd', 0),
        (b'd', b'e', 0),
        (b'd', b'g', 0),
        (b'd', b'i', 0),
        (b'd', b't', 0),
        (b'd', b'y', 0),
        (b'e', b' ', 0),
        (b'e', b'-', 0),
        (b'e', b'a', 0),
        (b'e', b'c', 0),
        (b'e', b'd', 0),
        (b'e', b'f', -19),
        (b'e', b'g', 0),
        (b'e', b'h', 0),
        (b'e', b'i', 0),
        (b'e', b'l', 0),
        (b'e', b'n', 0),
        (b'e', b'p', 0),
        (b'e', b'q', 0),
        (b'e', b'r', 0),
        (b'e', b's', 0),
        (b'e', b't', -10),
        (b'e', b'v', -10),
        (b'e', b'x', -31),
        (b'f', b'a', -40),
        (b'f', b'e', -50),
        (b'f', b'f', -19),
        (b'f', b'i', 0),
        (b'f', b'l', 0),
        (b'f', b's', -27),
        (b'g', b' ', 0),
        (b'g', b'a', -37),
        (b'g', b'e', -17),
        (b'g', b'h', 0),
        (b'g', b'n', 0),
        (b'g', b'o', -15),
        (b'h', b' ', 0),
        (b'h', b'a', 0),
        (b'h', b'e', 0),
        (b'h', b'o', 0),
        (b'h', b'r', 0),
        (b'h', b's', 0),
        (b'h', b't', -18),
        (b'i', b'V', 0),
        (b'i', b'a', 0),
        (b'i', b'b', 0),
        (b'i', b'c', 0),
        (b'i', b'd', 0),
        (b'i', b'e', 0),
        (b'i', b'g', 0),
        (b'i', b'l', 0),
        (b'i', b'm', 0),
        (b'i', b'n', 0),
        (b'i', b'o', 0),
        (b'i', b'r', 0),
        (b'i', b's', 0),
        (b'i', b't', 0),
        (b'i', b'v', 0),
        (b'i', b'x', 0),
        (b'i', b'z', 0),
        (b'j', b'e', 0),
        (b'k', b'e', -66),
        (b'l', b' ', 0),
        (b'l', b'a', 0),
        (b'l', b'e', 0),
        (b'l', b'i', 0),
        (b'l', b'l', 0),
        (b'l', b'o', 0),
        (b'l', b't', 0),
        (b'l', b'y', 0),
        (b'm', b' ', 0),
        (b'm', b'a', 0),
        (b'm', b'b', 0),
        (b'm', b'e', 0),
        (b'm', b'p', 0),
        (b'n', b' ', 0),
        (b'n', b'a', 0),
        (b'n', b'c', 0),
        (b'n', b'd', 0),
        (b'n', b'e', 0),
        (b'n', b'f', -12),
        (b'n', b'g', 0),
        (b'n', b'l', 0),
        (b'n', b'm', 0),
        (b'n', b's', 0),
        (b'n', b't', -20),
        (b'o', b'-', 0),
        (b'o', b'a', 0),
        (b'o', b'd', 0),
        (b'o', b'f', 0),
        (b'o', b'l', 0),
        (b'o', b'm', 0),
        (b'o', b'n', 0),
        (b'o', b'o', 0),
        (b'o', b'p', 0),
        (b'o', b'r', 0),
        (b'o', b's', 0),
        (b'o', b't', 0),
        (b'o', b'u', 0),
        (b'o', b'w', -8),
        (b'o', b'x', -40),
        (b'p', b' ', 0),
        (b'p', b'a', 0),
        (b'p', b'e', 0),
        (b'p', b'l', 0),
        (b'p', b'r', 0),
        (b'p', b't', -9),
        (b'q', b'u', 0),
        (b'r', b' ', 0),
        (b'r', b'/', 0),
        (b'r', b'T', 0),
        (b'r', b'a', -42),
        (b'r', b'c', -30),
        (b'r', b'd', -28),
        (b'r', b'e', -27),
        (b'r', b'g', -28),
        (b'r', b'i', 0),
        (b'r', b'k', 0),
        (b'r', b'l', 0),
        (b'r', b'o', -34),
        (b'r', b'r', 0),
        (b'r', b's', -34),
        (b'r', b't', 0),
        (b's', b'e', 0),
        (b's', b'i', 0),
        (b's', b't', -23),
        (b's', b'u', 0),
        (b't', b' ', 0),
        (b't', b'a', -24),
        (b't', b'e', -22),
        (b't', b'h', 0),
        (b't', b'i', 0),
        (b't', b'l', 0),
        (b't', b'o', -20),
        (b't', b'r', 0),
        (b't', b's', 0),
        (b't', b't', -29),
        (b't', b'u', 0),
        (b't', b'y', 0),
        (b'u', b'a', 0),
        (b'u', b'e', 0),
        (b'u', b'g', 0),
        (b'u', b'l', 0),
        (b'u', b'm', 0),
        (b'u', b'r', 0),
        (b'u', b't', 0),
        (b'v', b'e', -21),
        (b'w', b' ', 0),
        (b'w', b's', -17),
        (b'x', b' ', 0),
        (b'x', b'e', -55),
        (b'x', b't', 7),
        (b'y', b' ', 0),
        (b'y', b'g', -25),
        (b'z', b'o', -45),
    ];
    let mut units = [i16::MIN; 95 * 95];
    let mut index = 0;
    while index < pairs.len() {
        let (left, right, adjustment) = pairs[index];
        units[(left - b' ') as usize * 95 + (right - b' ') as usize] = adjustment;
        index += 1;
    }
    units
};

// Printable ASCII advances from embedded Word for Mac PDF font metrics.
// Within each family the rows are regular, italic, bold, and bold italic.
const WORD_APTOS_ASCII_UNITS: [[u16; 95]; 8] = [
    // Aptos
    [
        416, 600, 757, 1100, 1094, 1692, 1317, 431, 600, 600, 936, 1094, 585, 697, 585, 695, 1094,
        1094, 1094, 1094, 1094, 1094, 1094, 1094, 1094, 1094, 585, 585, 1094, 1094, 1094, 1027,
        1832, 1207, 1237, 1418, 1405, 1139, 1074, 1451, 1448, 533, 678, 1164, 1023, 1618, 1446,
        1500, 1182, 1500, 1241, 1159, 980, 1395, 1199, 1827, 1132, 1105, 1056, 603, 695, 603, 1094,
        942, 1130, 1088, 1149, 1075, 1148, 1079, 617, 992, 1129, 489, 489, 997, 533, 1747, 1129,
        1130, 1149, 1148, 685, 995, 662, 1144, 926, 1476, 906, 926, 897, 603, 553, 603, 1094,
    ],
    // Aptos-Italic
    [
        416, 600, 735, 1100, 1094, 1790, 1352, 406, 600, 600, 780, 1094, 553, 696, 587, 695, 1094,
        1094, 1094, 1094, 1094, 1094, 1094, 1094, 1094, 1094, 587, 553, 1094, 1094, 1094, 1026,
        1821, 1207, 1250, 1428, 1403, 1139, 1113, 1450, 1448, 533, 677, 1148, 1021, 1618, 1446,
        1500, 1210, 1500, 1241, 1159, 982, 1394, 1197, 1828, 1132, 1105, 1042, 598, 695, 592, 1094,
        942, 1130, 1089, 1148, 1085, 1148, 1086, 590, 992, 1128, 474, 474, 1000, 533, 1750, 1129,
        1130, 1149, 1146, 682, 994, 642, 1129, 926, 1476, 906, 926, 897, 654, 553, 654, 1094,
    ],
    // Aptos-Bold
    [
        416, 600, 860, 1100, 1094, 1723, 1386, 475, 600, 600, 936, 1094, 614, 697, 614, 792, 1094,
        1094, 1094, 1094, 1094, 1094, 1094, 1094, 1094, 1094, 614, 614, 1094, 1094, 1094, 1060,
        1843, 1270, 1268, 1447, 1448, 1174, 1099, 1470, 1493, 602, 751, 1276, 1048, 1681, 1480,
        1510, 1240, 1510, 1298, 1225, 1035, 1426, 1263, 1926, 1227, 1200, 1121, 690, 792, 690,
        1094, 942, 1130, 1130, 1201, 1124, 1200, 1139, 686, 1047, 1186, 549, 549, 1094, 606, 1821,
        1186, 1174, 1201, 1200, 756, 1056, 728, 1191, 1011, 1559, 1014, 1011, 954, 690, 553, 690,
        1094,
    ],
    // Aptos-BoldItalic
    [
        416, 600, 828, 1100, 1094, 1865, 1420, 441, 600, 600, 879, 1094, 610, 696, 615, 792, 1094,
        1094, 1094, 1094, 1094, 1094, 1094, 1094, 1094, 1094, 615, 610, 1094, 1094, 1094, 1057,
        1838, 1270, 1286, 1458, 1448, 1174, 1138, 1470, 1493, 602, 750, 1252, 1048, 1681, 1480,
        1510, 1269, 1510, 1298, 1225, 1037, 1425, 1262, 1927, 1227, 1200, 1106, 676, 792, 658,
        1094, 942, 1130, 1141, 1202, 1136, 1202, 1149, 665, 1047, 1185, 545, 545, 1088, 606, 1821,
        1186, 1174, 1202, 1199, 749, 1056, 707, 1187, 1011, 1559, 1014, 1011, 954, 708, 553, 708,
        1094,
    ],
    // AptosDisplay
    [
        395, 504, 757, 1082, 1071, 1690, 1276, 431, 603, 603, 780, 1071, 504, 714, 504, 695, 1071,
        1071, 1071, 1071, 1071, 1071, 1071, 1071, 1071, 1071, 504, 504, 1071, 1071, 1071, 996,
        1799, 1188, 1193, 1343, 1341, 1107, 1043, 1375, 1355, 481, 650, 1134, 992, 1567, 1394,
        1424, 1138, 1424, 1209, 1118, 977, 1333, 1175, 1814, 1127, 1095, 1056, 603, 695, 603, 1071,
        942, 1130, 1002, 1062, 1009, 1062, 1012, 580, 900, 1036, 431, 431, 916, 499, 1638, 1036,
        1050, 1062, 1062, 635, 948, 622, 1036, 886, 1466, 902, 886, 872, 603, 449, 603, 1071,
    ],
    // AptosDisplay-Italic
    [
        395, 504, 735, 1082, 1071, 1798, 1281, 432, 603, 603, 780, 1071, 507, 713, 504, 695, 1071,
        1071, 1071, 1071, 1071, 1071, 1071, 1071, 1071, 1071, 507, 509, 1071, 1071, 1071, 995,
        1788, 1188, 1183, 1353, 1355, 1107, 1043, 1375, 1355, 481, 650, 1134, 992, 1567, 1394,
        1424, 1143, 1424, 1192, 1118, 977, 1333, 1175, 1814, 1127, 1095, 1054, 603, 688, 603, 1071,
        942, 1130, 1001, 1063, 1006, 1062, 1006, 580, 900, 1036, 431, 431, 916, 499, 1627, 1036,
        1050, 1064, 1059, 635, 948, 622, 1036, 886, 1466, 902, 886, 872, 603, 459, 603, 1071,
    ],
    // AptosDisplay-Bold
    [
        395, 535, 860, 1149, 1106, 1719, 1342, 475, 690, 690, 879, 1106, 535, 747, 535, 792, 1106,
        1106, 1106, 1106, 1106, 1106, 1106, 1106, 1106, 1106, 535, 535, 1106, 1106, 1106, 1029,
        1818, 1250, 1227, 1382, 1388, 1125, 1058, 1404, 1398, 547, 714, 1235, 1007, 1626, 1426,
        1443, 1199, 1443, 1250, 1175, 1022, 1372, 1230, 1886, 1212, 1172, 1121, 690, 792, 690,
        1106, 942, 1130, 1039, 1109, 1040, 1110, 1054, 651, 967, 1092, 492, 492, 1023, 572, 1721,
        1092, 1085, 1109, 1110, 702, 991, 683, 1093, 973, 1531, 1001, 973, 921, 690, 515, 690,
        1106,
    ],
    // AptosDisplay-BoldItalic
    [
        395, 535, 828, 1149, 1106, 1889, 1359, 475, 690, 690, 879, 1106, 536, 746, 535, 792, 1106,
        1106, 1106, 1106, 1106, 1106, 1106, 1106, 1106, 1106, 537, 542, 1106, 1106, 1106, 1030,
        1803, 1250, 1215, 1391, 1393, 1125, 1058, 1402, 1398, 547, 713, 1235, 1007, 1626, 1425,
        1443, 1198, 1443, 1241, 1175, 1022, 1371, 1230, 1885, 1212, 1172, 1114, 690, 773, 690,
        1106, 942, 1130, 1048, 1111, 1048, 1111, 1060, 651, 967, 1091, 492, 492, 1023, 572, 1716,
        1092, 1085, 1111, 1108, 702, 991, 683, 1092, 973, 1531, 1001, 973, 921, 690, 549, 690,
        1106,
    ],
];

// Pair origin shifts measured with Word kerning enabled and disabled.
// i16::MIN marks an unmeasured face.
const WORD_APTOS_PAIR_UNITS: &[([u8; 2], [i16; 8])] = &[
    (*b" 1", [0, 0, 0, 0, 0, 0, 0, 0]),
    (*b" A", [0, 0, 0, 0, 0, 0, 0, 0]),
    (*b" F", [0, 0, 0, 0, 0, 0, 0, 0]),
    (*b" L", [0, 0, 0, 0, 0, 0, 0, 0]),
    (*b" P", [0, 0, 0, 0, 0, 0, 0, 0]),
    (*b" T", [0, 0, 0, 0, 0, 0, 0, 0]),
    (*b" V", [0, 0, 0, 0, 0, 0, 0, 0]),
    (*b" W", [0, 0, 0, 0, 0, 0, 0, 0]),
    (*b" X", [0, 0, 0, 0, 0, 0, 0, 0]),
    (*b" Y", [0, 0, 0, 0, 0, 0, 0, 0]),
    (*b" r", [0, 0, 0, 0, 0, 0, 0, 0]),
    (*b" t", [0, 0, 0, 0, 0, 0, 0, 0]),
    (*b" w", [0, 0, 0, 0, 0, 0, 0, 0]),
    (
        *b"-1",
        [
            -154,
            i16::MIN,
            i16::MIN,
            i16::MIN,
            i16::MIN,
            i16::MIN,
            i16::MIN,
            i16::MIN,
        ],
    ),
    (*b".3", [0, 0, 0, 0, 0, 0, 0, 0]),
    (*b"1 ", [0, 0, 0, 0, 0, 0, 0, 0]),
    (*b"2 ", [0, 0, 0, 0, 0, 0, 0, 0]),
    (*b"2.", [0, 0, 0, 0, 0, 0, 0, 0]),
    (*b"3 ", [0, 0, 0, 0, 0, 0, 0, 0]),
    (*b"A ", [0, 0, 0, 0, 0, 0, 0, 0]),
    (*b"AV", [-77, -133, -86, -113, -77, -133, -86, -113]),
    (*b"AW", [-30, -70, -49, -91, -30, -72, -49, -91]),
    (*b"AY", [-110, -161, -125, -158, -110, -161, -125, -158]),
    (
        *b"Ad",
        [
            0,
            i16::MIN,
            i16::MIN,
            i16::MIN,
            i16::MIN,
            i16::MIN,
            i16::MIN,
            i16::MIN,
        ],
    ),
    (*b"FA", [-67, -52, -58, -50, -67, -52, -58, -52]),
    (*b"LT", [-126, -157, -131, -142, -126, -157, -131, -144]),
    (*b"LV", [-126, -184, -111, -158, -126, -184, -113, -158]),
    (*b"LY", [-154, -159, -135, -150, -154, -159, -135, -150]),
    (
        *b"Mm",
        [
            0,
            i16::MIN,
            i16::MIN,
            i16::MIN,
            i16::MIN,
            i16::MIN,
            i16::MIN,
            i16::MIN,
        ],
    ),
    (*b"PA", [-103, -88, -102, -64, -101, -90, -102, -64]),
    (*b"T ", [0, 0, 0, 0, 0, 0, 0, 0]),
    (*b"Ta", [-154, -133, -155, -133, -152, -133, -153, -133]),
    (*b"Te", [-164, -164, -164, -164, -164, -164, -164, -164]),
    (*b"To", [-165, -164, -166, -166, -162, -164, -164, -164]),
    (*b"Tr", [-93, -90, -93, -93, -93, -90, -93, -93]),
    (
        *b"Tt",
        [
            0,
            i16::MIN,
            i16::MIN,
            i16::MIN,
            i16::MIN,
            i16::MIN,
            i16::MIN,
            i16::MIN,
        ],
    ),
    (*b"Ty", [-73, -70, -72, -72, -71, -72, -72, -72]),
    (*b"V ", [0, 0, 0, 0, 0, 0, 0, 0]),
    (*b"VA", [-77, -82, -84, -62, -77, -82, -86, -62]),
    (*b"Vo", [-87, -86, -94, -97, -87, -88, -96, -95]),
    (*b"W ", [0, 0, 0, 0, 0, 0, 0, 0]),
    (*b"WA", [-30, -25, -49, -36, -28, -23, -49, -36]),
    (*b"We", [-53, -52, -70, -72, -50, -49, -70, -72]),
    (*b"Wo", [-53, -52, -70, -72, -50, -49, -70, -72]),
    (*b"Y ", [0, 0, 0, 0, 0, 0, 0, 0]),
    (*b"Ya", [-148, -117, -178, -148, -148, -117, -180, -148]),
    (*b"Yo", [-142, -135, -143, -142, -142, -135, -143, -142]),
    (*b"a ", [0, 0, 0, 0, 0, 0, 0, 0]),
    (
        *b"ae",
        [
            0,
            i16::MIN,
            i16::MIN,
            i16::MIN,
            i16::MIN,
            i16::MIN,
            i16::MIN,
            i16::MIN,
        ],
    ),
    (
        *b"ah",
        [
            0,
            i16::MIN,
            i16::MIN,
            i16::MIN,
            i16::MIN,
            i16::MIN,
            i16::MIN,
            i16::MIN,
        ],
    ),
    (*b"ai", [0, 0, 0, 0, 0, 0, 0, 0]),
    (*b"al", [0, 0, 0, 0, 0, 0, 0, 0]),
    (
        *b"an",
        [
            0,
            i16::MIN,
            i16::MIN,
            i16::MIN,
            i16::MIN,
            i16::MIN,
            i16::MIN,
            i16::MIN,
        ],
    ),
    (*b"ay", [0, -20, -8, -20, 0, -34, -7, -19]),
    (
        *b"bb",
        [
            i16::MIN,
            i16::MIN,
            i16::MIN,
            i16::MIN,
            0,
            i16::MIN,
            i16::MIN,
            i16::MIN,
        ],
    ),
    (
        *b"ce",
        [
            0,
            i16::MIN,
            i16::MIN,
            i16::MIN,
            i16::MIN,
            i16::MIN,
            i16::MIN,
            i16::MIN,
        ],
    ),
    (
        *b"dv",
        [
            0,
            i16::MIN,
            i16::MIN,
            i16::MIN,
            i16::MIN,
            i16::MIN,
            i16::MIN,
            i16::MIN,
        ],
    ),
    (*b"e ", [0, 0, 0, 0, 0, 0, 0, 0]),
    (
        *b"ea",
        [
            0,
            i16::MIN,
            i16::MIN,
            i16::MIN,
            i16::MIN,
            i16::MIN,
            i16::MIN,
            i16::MIN,
        ],
    ),
    (*b"er", [0, 0, 0, 0, 0, 0, 0, 0]),
    (*b"es", [-10, -9, -9, -9, -10, -9, -11, -11]),
    (
        *b"eu",
        [
            0,
            i16::MIN,
            i16::MIN,
            i16::MIN,
            i16::MIN,
            i16::MIN,
            i16::MIN,
            i16::MIN,
        ],
    ),
    (*b"ex", [-32, -32, -32, -32, -30, -30, -32, -32]),
    (
        *b"ht",
        [
            0,
            i16::MIN,
            i16::MIN,
            i16::MIN,
            i16::MIN,
            i16::MIN,
            i16::MIN,
            i16::MIN,
        ],
    ),
    (
        *b"hu",
        [
            0,
            i16::MIN,
            i16::MIN,
            i16::MIN,
            i16::MIN,
            i16::MIN,
            i16::MIN,
            i16::MIN,
        ],
    ),
    (*b"ia", [-9, -11, -9, -9, -11, -11, -11, -11]),
    (*b"it", [-5, -5, 5, 5, -5, -5, 3, 3]),
    (*b"iv", [0, 0, 0, 0, 0, 0, 0, 0]),
    (*b"l ", [0, 0, 0, 0, 0, 0, 0, 0]),
    (*b"le", [0, -21, 0, -20, 0, -19, 0, -19]),
    (
        *b"mm",
        [
            0,
            i16::MIN,
            i16::MIN,
            i16::MIN,
            i16::MIN,
            i16::MIN,
            i16::MIN,
            i16::MIN,
        ],
    ),
    (
        *b"nc",
        [
            0,
            i16::MIN,
            i16::MIN,
            i16::MIN,
            i16::MIN,
            i16::MIN,
            i16::MIN,
            i16::MIN,
        ],
    ),
    (*b"o ", [0, 0, 0, 0, 0, 0, 0, 0]),
    (*b"r ", [0, 0, 0, 0, 0, 0, 0, 0]),
    (*b"ra", [-61, -49, -61, -44, -49, -44, -44, -29]),
    (*b"re", [-28, -25, -24, -18, -25, -25, -15, -15]),
    (*b"ri", [0, 0, 0, 0, 0, 0, 0, 0]),
    (*b"rv", [31, 5, 31, -5, 32, 34, 32, 38]),
    (*b"se", [-11, -11, -15, -15, -13, -13, -17, -17]),
    (*b"st", [-12, -11, -15, -15, -12, -13, -17, -17]),
    (*b"t ", [0, 0, 0, 0, 0, 0, 0, 0]),
    (
        *b"te",
        [
            -10,
            i16::MIN,
            i16::MIN,
            i16::MIN,
            i16::MIN,
            i16::MIN,
            i16::MIN,
            i16::MIN,
        ],
    ),
    (
        *b"th",
        [
            0,
            i16::MIN,
            i16::MIN,
            i16::MIN,
            i16::MIN,
            i16::MIN,
            i16::MIN,
            i16::MIN,
        ],
    ),
    (*b"ti", [0, 0, 0, 0, 0, 0, 0, 0]),
    (*b"tl", [0, 0, 0, 0, 0, 0, 0, 0]),
    (
        *b"ts",
        [
            -8,
            i16::MIN,
            i16::MIN,
            i16::MIN,
            i16::MIN,
            i16::MIN,
            i16::MIN,
            i16::MIN,
        ],
    ),
    (
        *b"tt",
        [
            0,
            i16::MIN,
            i16::MIN,
            i16::MIN,
            i16::MIN,
            i16::MIN,
            i16::MIN,
            i16::MIN,
        ],
    ),
    (
        *b"tu",
        [
            0,
            i16::MIN,
            i16::MIN,
            i16::MIN,
            i16::MIN,
            i16::MIN,
            i16::MIN,
            i16::MIN,
        ],
    ),
    (
        *b"ue",
        [
            0,
            i16::MIN,
            i16::MIN,
            i16::MIN,
            i16::MIN,
            i16::MIN,
            i16::MIN,
            i16::MIN,
        ],
    ),
    (
        *b"uu",
        [
            0,
            i16::MIN,
            i16::MIN,
            i16::MIN,
            i16::MIN,
            i16::MIN,
            i16::MIN,
            i16::MIN,
        ],
    ),
    (
        *b"va",
        [
            -7,
            i16::MIN,
            i16::MIN,
            i16::MIN,
            i16::MIN,
            i16::MIN,
            i16::MIN,
            i16::MIN,
        ],
    ),
    (*b"ve", [-20, 0, -20, 0, -19, -15, -19, -3]),
    (*b"wa", [-7, -7, -22, -22, -7, -7, -21, -21]),
    (*b"xt", [5, 5, 13, 13, 5, 5, 13, 13]),
    (*b"y ", [0, 0, 0, 0, 0, 0, 0, 0]),
];

// Regular Cambria hmtx advances for printable ASCII, in 2048 units per em.
// Verified against glyph origins from Word for Mac.
const WORD_CAMBRIA_ASCII_UNITS: [u16; 95] = [
    451, 585, 805, 1268, 1036, 1822, 1408, 485, 782, 782, 875, 1134, 420, 680, 420, 1004, 1134,
    1134, 1134, 1134, 1134, 1134, 1134, 1134, 1134, 1134, 540, 540, 1134, 1134, 1134, 865, 1813,
    1276, 1252, 1152, 1355, 1178, 1099, 1251, 1406, 664, 628, 1289, 1099, 1670, 1394, 1338, 1163,
    1338, 1272, 1016, 1214, 1327, 1236, 1887, 1170, 1168, 1101, 717, 1004, 717, 1134, 759, 583,
    1000, 1121, 903, 1136, 999, 620, 1012, 1130, 569, 545, 1074, 556, 1704, 1143, 1087, 1139, 1120,
    847, 880, 693, 1131, 1032, 1586, 990, 1032, 931, 793, 648, 793, 1459,
];

// Yu Gothic Light hmtx advances for printable ASCII, in 2048 units per em.
const WORD_YU_GOTHIC_LIGHT_ASCII_UNITS: [u16; 95] = [
    584, 610, 756, 1098, 1098, 1522, 1399, 379, 694, 694, 885, 1417, 451, 854, 451, 936, 1098,
    1098, 1098, 1098, 1098, 1098, 1098, 1098, 1098, 1098, 500, 500, 1417, 1417, 1417, 975, 1733,
    1251, 1323, 1325, 1466, 1196, 1176, 1419, 1468, 510, 737, 1356, 1153, 1835, 1475, 1432, 1290,
    1432, 1298, 1219, 1214, 1450, 1251, 1753, 1251, 1251, 1190, 694, 1098, 694, 1024, 1024, 1024,
    1067, 1106, 979, 1106, 1055, 608, 1047, 1106, 457, 535, 993, 457, 1686, 1106, 1061, 1106, 1106,
    668, 969, 608, 1106, 899, 1475, 899, 899, 850, 694, 694, 694, 1417,
];

impl WordAsciiMetrics {
    /// Source-matched pair origins in the original Word PDFs. For example,
    /// Yu Mincho's 10.5pt W/o pitch is 2013 - 123 design units. Unobserved
    /// pairs and faces retain host kerning until their requested-face value
    /// is known; confirmed zero adjustments also bypass host measurement.
    #[inline]
    pub(crate) fn pair_kerning_px(self, left: u8, right: u8) -> Option<f64> {
        match (self, left, right) {
            (Self::Aptos(..), left, right) if left.is_ascii_digit() && right.is_ascii_digit() => {
                Some(0.0)
            }
            (Self::Aptos(unit_px, face), left, right) => {
                let index = WORD_APTOS_PAIR_UNITS
                    .binary_search_by_key(&[left, right], |(pair, _)| *pair)
                    .ok()?;
                let units = WORD_APTOS_PAIR_UNITS[index].1[face];
                (units != i16::MIN).then_some(unit_px * f64::from(units))
            }
            (Self::Calibri(unit_px, false), left, right)
                if (b' '..=b'~').contains(&left) && (b' '..=b'~').contains(&right) =>
            {
                let units = WORD_CALIBRI_PAIR_UNITS
                    [usize::from(left - b' ') * 95 + usize::from(right - b' ')];
                (units != i16::MIN).then_some(unit_px * f64::from(units))
            }
            // Regular-face kerning from adjacent glyph origins in the
            // archived Word Mac kern-default probe, minus the hmtx advance.
            (Self::Century(unit_px, _), left, right) => {
                let units = match (left, right) {
                    (b'A', b'V') => -228,
                    (b'T', b'o') => -188,
                    (b'1', b'1') => -112,
                    (b'W', b'a') => -152,
                    _ => return None,
                };
                Some(unit_px * f64::from(units))
            }
            (Self::Cambria(unit_px), left, right) => {
                let units = match (left, right) {
                    (b'A', b'V') => -121,
                    (b'1', b'1') => 0,
                    (b'V', b'x') => -99,
                    (b'T', b'o') => -167,
                    (b'o', b'x') => -30,
                    (b'T', b'x') => -71,
                    (b'W', b'a') => -89,
                    _ => return None,
                };
                Some(unit_px * f64::from(units))
            }
            (Self::YuMincho(unit_px, _), left, right)
                if (b' '..=b'~').contains(&left) && (b' '..=b'~').contains(&right) =>
            {
                let units = WORD_YU_MINCHO_PAIR_UNITS
                    [usize::from(left - b' ') * 95 + usize::from(right - b' ')];
                (units != i16::MIN).then_some(unit_px * f64::from(units))
            }
            // Frozen Word for Mac header/footer origins, including actual spaces:
            // tests/word-oracle/mac-bold-header-footer-origins.json. Unobserved pairs,
            // italic faces and Windows retain their existing host fallback.
            (Self::YuMinchoBold(_, true, _), left, right)
                if matches!(
                    (left, right),
                    (b' ', b'F')
                        | (b' ', b'H')
                        | (b' ', b'P')
                        | (b' ', b'T')
                        | (b'A', b'D')
                        | (b'A', b'G')
                        | (b'A', b'R')
                        | (b'C', b'T')
                        | (b'D', b' ')
                        | (b'D', b'E')
                        | (b'E', b' ')
                        | (b'E', b'A')
                        | (b'E', b'C')
                        | (b'E', b'D')
                        | (b'E', b'R')
                        | (b'F', b'O')
                        | (b'G', b'E')
                        | (b'H', b'A')
                        | (b'H', b'E')
                        | (b'I', b'O')
                        | (b'I', b'T')
                        | (b'L', b'E')
                        | (b'N', b' ')
                        | (b'O', b' ')
                        | (b'O', b'N')
                        | (b'O', b'O')
                        | (b'O', b'T')
                        | (b'P', b'A')
                        | (b'R', b'E')
                        | (b'S', b'E')
                        | (b'S', b'H')
                        | (b'T', b'E')
                        | (b'T', b'I')
                        | (b'T', b'L')
                        | (b'T', b'W')
                        | (b'W', b'O')
                ) =>
            {
                Some(0.0)
            }
            (Self::YuMinchoBold(unit_px, _, _), b'W', b'o') => Some(-123.0 * unit_px),
            (Self::YuMinchoBold(_, _, _), left, right)
                if matches!(
                    (left, right),
                    (b'H', b'e')
                        | (b'e', b'l')
                        | (b'l', b'l')
                        | (b'l', b'o')
                        | (b'o', b' ')
                        | (b' ', b'W')
                        | (b'o', b'r')
                        | (b'r', b'l')
                        | (b'l', b'd')
                        | (b'd', b' ')
                        | (b' ', b'H')
                ) =>
            {
                Some(0.0)
            }
            _ => None,
        }
    }

    #[inline]
    pub(crate) fn advance_px(self, ascii: u8) -> Option<f64> {
        if !(b' '..=b'~').contains(&ascii) {
            return None;
        }
        match self {
            Self::Fixed(advance) => Some(advance),
            Self::ArialWindows(_) | Self::ArialWindowsStyled(..) => None,
            Self::YuGothicLight(unit_px) => {
                // Numeric hmtx facts in the unchanged numbering Word PDF.
                // Unobserved characters and other Yu Gothic faces keep fallback.
                let units = match ascii {
                    b' ' => 584.0,
                    b's' => 969.0,
                    b'o' => 1061.0,
                    b'm' => 1686.0,
                    b'e' => 1055.0,
                    b't' => 608.0,
                    b'h' | b'n' => 1106.0,
                    b'i' => 457.0,
                    b'g' => 1047.0,
                    _ => return None,
                };
                Some(unit_px * units)
            }
            Self::YuGothicLightBold(unit_px) => {
                let units = WORD_YU_GOTHIC_LIGHT_ASCII_UNITS[usize::from(ascii - b' ')];
                let bold_units = if ascii == b' ' {
                    0.0
                } else {
                    2048.0 * MAC_SYNTHETIC_BOLD_EM
                };
                Some(unit_px * (f64::from(units) + bold_units))
            }
            Self::Aptos(unit_px, face) => {
                let units = WORD_APTOS_ASCII_UNITS[face][usize::from(ascii - b' ')];
                Some(unit_px * f64::from(units))
            }
            Self::Calibri(unit_px, bold) => {
                let units = if bold {
                    WORD_CALIBRI_BOLD_ASCII_UNITS[usize::from(ascii - b' ')]
                } else {
                    WORD_CALIBRI_ASCII_UNITS[usize::from(ascii - b' ')]
                };
                // Calibri's tabular figures share a 1038-unit advance.
                // Word's shifted-script PDF confirms this for 1 and 2.
                let units = if cfg!(target_arch = "wasm32") && units == 0 && ascii.is_ascii_digit()
                {
                    1038
                } else {
                    units
                };
                (units != 0).then_some(unit_px * f64::from(units))
            }
            Self::Cambria(unit_px) => {
                let units = WORD_CAMBRIA_ASCII_UNITS[usize::from(ascii - b' ')];
                Some(unit_px * f64::from(units))
            }
            Self::TimesNewRoman(unit_px, bold, italic) => {
                // Windows hmtx facts validated against both Word boundary
                // sweeps. Unobserved glyphs retain host font measurement.
                let units = match (ascii, bold, italic) {
                    (b'a', false, false) => 909.0,
                    (b'a', _, _) => 1024.0,
                    (b's', _, _) => 797.0,
                    (b'd', true, false) => 1139.0,
                    (b'd', _, _) => 1024.0,
                    (b'Y', true, true) => 1251.0,
                    (b'Y', false, true) => 1139.0,
                    (b'Y', _, false) => 1479.0,
                    _ => return None,
                };
                Some(unit_px * units)
            }
            Self::Bookman(unit_px) => {
                // Fourteen source-matched hmtx mappings in Word Mac's math
                // PDF. Other characters and style variants keep host widths.
                let units = match ascii {
                    b' ' | b'.' | b'f' => 655.0,
                    b'0' | b'1' | b'2' | b'3' => 1270.0,
                    b'M' => 1884.0,
                    b'c' | b's' => 1065.0,
                    b'i' => 614.0,
                    b'o' => 1147.0,
                    b'r' => 901.0,
                    b't' => 778.0,
                    _ => return None,
                };
                Some(unit_px * units)
            }
            Self::NotoSans(unit_px) => {
                // Fifteen scalar mappings in the unchanged Mac Noto Sans PDF.
                // These 2048-upem advances differ from Noto Sans JP's subset.
                let units = match ascii {
                    b'0'..=b'9' => 1128.0,
                    b'(' | b')' => 724.0,
                    b',' => 512.0,
                    b'.' => 549.0,
                    b' ' => 532.0,
                    _ => return None,
                };
                Some(unit_px * units)
            }
            Self::NotoSansJp(unit_px) => {
                // Numeric hmtx facts from the 15 observed ASCII characters in
                // the unchanged Noto JP Word PDF (1000 units/em). ToUnicode
                // maps the subset's character codes to these Unicode values.
                let units = match ascii {
                    b'0'..=b'9' => 555.0,
                    b'(' | b')' => 338.0,
                    b',' | b'.' => 278.0,
                    b' ' => 224.0,
                    _ => return None,
                };
                Some(unit_px * units)
            }
            Self::Century(unit_px, WordLayoutPlatform::Windows)
            | Self::CenturyBold(unit_px, WordLayoutPlatform::Windows) => {
                let units = WINDOWS_CENTURY_ASCII_UNITS[usize::from(ascii - b' ')];
                // Word for Windows synthesizes Century Bold by adding
                // one design unit to every cell, including the space.
                let extra = u16::from(matches!(self, Self::CenturyBold(..)));
                Some(unit_px * (f64::from(units) + f64::from(extra)))
            }
            Self::Century(unit_px, WordLayoutPlatform::Mac)
            | Self::CenturyBold(unit_px, WordLayoutPlatform::Mac) => {
                let units = CENTURY_ASCII_UNITS[usize::from(ascii - b' ')];
                // Word for Mac emboldens Century's regular glyphs. A space
                // has no outline to widen, and unknown widths stay with the host.
                let bold_units = if matches!(self, Self::CenturyBold(..)) && ascii != b' ' {
                    2048.0 * MAC_SYNTHETIC_BOLD_EM
                } else {
                    0.0
                };
                (units > 0).then_some(unit_px * (f64::from(units) + bold_units))
            }
            Self::YuMincho(unit_px, _) | Self::YuMinchoBold(unit_px, _, _) => {
                // The Word for Mac alignment fixture's YuMincho-Regular subset
                // supplies these 2048-upem hmtx advances for ASCII punctuation.
                let units = match (self, ascii) {
                    (Self::YuMincho(_, true), b'(' | b')') => 883,
                    (Self::YuMincho(_, true), b'-') => 805,
                    // Word advances for browser fallback glyphs. Native can measure its fonts.
                    (Self::YuMincho(_, true), b'j') if cfg!(target_arch = "wasm32") => 589,
                    (Self::YuMincho(_, true), b'q') if cfg!(target_arch = "wasm32") => 1143,
                    (Self::YuMincho(_, true), b'z') if cfg!(target_arch = "wasm32") => 949,
                    _ => YU_MINCHO_ASCII_UNITS[usize::from(ascii - b' ')],
                };
                // The original Word headers/footer leave ASCII spaces unemboldened.
                // Resolve the platform/style once with the cached metrics.
                let plain_space = ascii == b' ' && matches!(self, Self::YuMinchoBold(_, true, _));
                let synthetic_units = match self {
                    Self::YuMinchoBold(_, _, extra_units) if !plain_space => extra_units,
                    _ => 0.0,
                };
                (units > 0).then_some(unit_px * (f64::from(units) + synthetic_units))
            }
        }
    }
}

// Source-resolved regular Yu Mincho origins in 20 original Word PDFs. Only
// horizontal, unscaled words with zero tracking and enabled kerning are used.
// Retain the previously observed space-boundary facts as well. Unknown pairs
// keep host measurement; the read-only lookup allocates nothing at runtime.
static WORD_YU_MINCHO_PAIR_UNITS: [i16; 95 * 95] = {
    let pairs: [(u8, u8, i16); 193] = [
        (b' ', b'H', 0),
        (b' ', b'W', 0),
        (b'0', b'.', 0),
        (b'1', b'.', 0),
        (b'1', b'0', 0),
        (b'1', b'1', 0),
        (b'1', b'2', 0),
        (b'1', b'3', 0),
        (b'1', b'4', 0),
        (b'1', b'5', 0),
        (b'1', b'6', 0),
        (b'1', b'7', 0),
        (b'1', b'8', 0),
        (b'1', b'9', 0),
        (b'2', b'.', 0),
        (b'2', b'0', 0),
        (b'2', b'1', 0),
        (b'2', b'2', 0),
        (b'2', b'3', 0),
        (b'2', b'4', 0),
        (b'2', b'5', 0),
        (b'2', b'6', 0),
        (b'2', b'7', 0),
        (b'2', b'8', 0),
        (b'2', b'9', 0),
        (b'3', b'.', 0),
        (b'3', b'0', 0),
        (b'3', b'1', 0),
        (b'3', b'2', 0),
        (b'3', b'3', 0),
        (b'3', b'4', 0),
        (b'3', b'5', 0),
        (b'3', b'6', 0),
        (b'3', b'7', 0),
        (b'3', b'8', 0),
        (b'3', b'9', 0),
        (b'4', b'.', 0),
        (b'4', b'0', 0),
        (b'4', b'1', 0),
        (b'4', b'2', 0),
        (b'4', b'3', 0),
        (b'4', b'4', 0),
        (b'4', b'5', 0),
        (b'4', b'6', 0),
        (b'4', b'7', 0),
        (b'4', b'8', 0),
        (b'4', b'9', 0),
        (b'5', b'.', 0),
        (b'5', b'0', 0),
        (b'5', b'1', 0),
        (b'5', b'2', 0),
        (b'5', b'3', 0),
        (b'5', b'4', 0),
        (b'5', b'5', 0),
        (b'5', b'6', 0),
        (b'5', b'7', 0),
        (b'5', b'8', 0),
        (b'5', b'9', 0),
        (b'6', b'.', 0),
        (b'6', b'0', 0),
        (b'7', b'.', 0),
        (b'8', b'.', 0),
        (b'9', b'.', 0),
        (b'A', b'A', 0),
        (b'B', b'B', 0),
        (b'B', b'o', 0),
        (b'C', b'e', 0),
        (b'E', b'n', 0),
        (b'F', b'o', -61),
        (b'H', b'e', 0),
        (b'H', b'o', 0),
        (b'I', b'n', 0),
        (b'L', b'o', 0),
        (b'N', b'o', 0),
        (b'P', b'a', -92),
        (b'R', b'i', 0),
        (b'R', b'o', 0),
        (b'S', b'e', 0),
        (b'T', b'a', -174),
        (b'W', b'o', -123),
        (b'a', b'b', 0),
        (b'a', b'c', 0),
        (b'a', b'f', 0),
        (b'a', b'g', 0),
        (b'a', b'i', 0),
        (b'a', b'm', 0),
        (b'a', b'p', 0),
        (b'a', b'r', 0),
        (b'a', b's', 0),
        (b'b', b'e', 0),
        (b'b', b'l', 0),
        (b'b', b'o', 0),
        (b'c', b'c', 0),
        (b'c', b'e', 0),
        (b'c', b'h', 0),
        (b'c', b't', 0),
        (b'c', b'u', 0),
        (b'd', b' ', 0),
        (b'd', b'a', 0),
        (b'd', b'i', 0),
        (b'd', b'n', 0),
        (b'd', b'y', 0),
        (b'e', b'.', 0),
        (b'e', b'a', 0),
        (b'e', b'c', 0),
        (b'e', b'd', 0),
        (b'e', b'f', 0),
        (b'e', b'l', 0),
        (b'e', b'n', 0),
        (b'e', b'r', 0),
        (b'e', b'x', 0),
        (b'f', b'e', 0),
        (b'f', b'i', 0),
        (b'f', b'o', 0),
        (b'f', b't', 0),
        (b'g', b'e', 0),
        (b'g', b'h', 0),
        (b'g', b'r', 0),
        (b'h', b'e', 0),
        (b'h', b'i', 0),
        (b'h', b't', 0),
        (b'i', b'c', 0),
        (b'i', b'g', 0),
        (b'i', b'l', 0),
        (b'i', b'n', 0),
        (b'i', b'o', 0),
        (b'i', b's', 0),
        (b'i', b't', 0),
        (b'l', b'a', 0),
        (b'l', b'd', 0),
        (b'l', b'e', 0),
        (b'l', b'i', 0),
        (b'l', b'l', 0),
        (b'l', b'o', 0),
        (b'l', b'y', 0),
        (b'm', b'a', 0),
        (b'm', b'b', 0),
        (b'm', b'o', 0),
        (b'n', b'c', 0),
        (b'n', b'd', 0),
        (b'n', b'e', 0),
        (b'n', b'g', 0),
        (b'n', b'l', 0),
        (b'n', b'o', 0),
        (b'n', b't', 0),
        (b'n', b'u', 0),
        (b'o', b' ', 0),
        (b'o', b'c', 0),
        (b'o', b'd', 0),
        (b'o', b'f', 0),
        (b'o', b'l', 0),
        (b'o', b'n', 0),
        (b'o', b'o', 0),
        (b'o', b'r', 0),
        (b'o', b's', 0),
        (b'o', b't', 0),
        (b'o', b'u', 0),
        (b'o', b'w', 0),
        (b'o', b'x', 0),
        (b'p', b'a', 0),
        (b'p', b'h', 0),
        (b'p', b'o', 0),
        (b'p', b'r', 0),
        (b'p', b'y', 0),
        (b'r', b'a', 0),
        (b'r', b'e', 0),
        (b'r', b'i', 0),
        (b'r', b'l', 0),
        (b'r', b'o', 0),
        (b'r', b'y', 0),
        (b's', b'd', 0),
        (b's', b'e', 0),
        (b's', b'i', 0),
        (b's', b'o', 0),
        (b's', b'p', 0),
        (b's', b't', 0),
        (b't', b'a', 0),
        (b't', b'e', 0),
        (b't', b'h', 0),
        (b't', b'i', 0),
        (b't', b'n', 0),
        (b't', b'o', 0),
        (b't', b'r', 0),
        (b't', b's', 0),
        (b't', b'w', 0),
        (b'u', b'm', 0),
        (b'u', b'n', 0),
        (b'u', b'p', 0),
        (b'w', b'i', 0),
        (b'w', b'o', 0),
        (b'w', b's', 0),
        (b'x', b'i', 0),
        (b'y', b',', -113),
    ];
    let mut units = [i16::MIN; 95 * 95];
    let mut index = 0;
    while index < pairs.len() {
        let (left, right, adjustment) = pairs[index];
        units[(left - b' ') as usize * 95 + (right - b' ') as usize] = adjustment;
        index += 1;
    }
    units
};

// Numeric hmtx facts from YuMincho-Regular subsets embedded in the Word for
// Mac glyph corpus and the ASCII punctuation fixture. Zero leaves unobserved
// characters to host measurement. Index is printable ASCII minus 0x20.
const YU_MINCHO_ASCII_UNITS: [u16; 95] = [
    532, 655, 809, 1110, 1110, 1870, 1522, 469, 883, 883, 928, 1454, 559, 805, 559, 963, 1110,
    1110, 1110, 1110, 1110, 1110, 1110, 1110, 1110, 1110, 590, 590, 1454, 1454, 1454, 1061, 1774,
    1448, 1411, 1495, 1706, 1313, 1235, 1653, 1686, 733, 0, 0, 1309, 0, 1645, 1735, 1358, 0, 1405,
    1145, 1487, 0, 0, 2013, 1378, 0, 0, 883, 1110, 883, 1106, 1024, 1024, 981, 1141, 948, 1149,
    1004, 682, 1073, 1159, 588, 0, 1036, 549, 1743, 1190, 1096, 1163, 0, 795, 838, 709, 1157, 993,
    1477, 969, 997, 0, 883, 795, 883, 1397,
];

// Regular Century on Windows. Preserve fractional hmtx advances even for
// letters absent from the Mac PDF subsets, e.g. 'l' is 645/2048 em.
const WINDOWS_CENTURY_ASCII_UNITS: [u16; 95] = [
    569, 606, 797, 1139, 1139, 1706, 1669, 418, 682, 682, 1024, 1241, 569, 682, 569, 569, 1139,
    1139, 1139, 1139, 1139, 1139, 1139, 1139, 1139, 1139, 569, 569, 1241, 1241, 1241, 909, 1509,
    1479, 1479, 1479, 1593, 1479, 1366, 1593, 1706, 834, 1139, 1593, 1366, 1933, 1669, 1593, 1366,
    1593, 1479, 1290, 1366, 1669, 1479, 2009, 1442, 1442, 1251, 682, 1241, 682, 1241, 1024, 682,
    1139, 1139, 909, 1176, 1024, 682, 1100, 1251, 645, 606, 1214, 645, 1821, 1251, 1024, 1176,
    1139, 909, 948, 797, 1251, 1100, 1593, 1100, 1100, 985, 682, 1241, 682, 1241,
];

// Numeric hmtx facts from regular Century's MacRomanEncoding subsets in the
// unchanged math, scroll-offset-repro, trust-beneficiary-sale-keep-next and
// wrong-num Word PDFs and the archived line-pitch and kern-default probes.
// B is from Word for Mac’s Century.ttf; distribute-single confirms its width
// at the right edge of a distributed line.
// Zero keeps host metrics.
const CENTURY_ASCII_UNITS: [u16; 95] = [
    569, 0, 0, 0, 0, 0, 0, 0, 682, 682, 0, 1241, 0, 0, 569, 0, 1139, 1139, 1139, 1139, 1139, 1139,
    1139, 1139, 1139, 1139, 0, 0, 0, 0, 0, 0, 0, 1479, 1479, 1479, 0, 0, 0, 0, 0, 0, 0, 0, 1366,
    1933, 1669, 0, 0, 0, 1479, 0, 1366, 0, 1479, 2009, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1139, 1139, 909,
    0, 1024, 682, 0, 1251, 645, 0, 0, 0, 1821, 1251, 1024, 1176, 0, 909, 948, 797, 1251, 0, 1593,
    1100, 1100, 0, 0, 0, 0, 0,
];

#[inline]
/// Pairs with a space from the legacy `kern` tables of Arial, Times New
/// Roman and Century, in 2048ths of an em. The host does not kern them (the
/// first two faces' GPOS leaves them out); Word for Mac does (word-mac-probe-kern-default and
/// word-mac-probe-line-pitch: Arial ` A` closes 0.55pt at 10pt). Numeric
/// table facts for the four styles of each face.
fn legacy_space_kerning_units(family: &str, bold: bool, italic: bool, left: u8, right: u8) -> i16 {
    let pairs: &[(u8, u8, i16)] = match (family, bold, italic) {
        ("Arial", false, false) => &[
            (b' ', b'A', -113),
            (b' ', b'T', -37),
            (b' ', b'Y', -37),
            (b'A', b' ', -113),
            (b'L', b' ', -76),
            (b'P', b' ', -37),
            (b'T', b' ', -37),
            (b'Y', b' ', -37),
        ],
        ("Arial", true, false) => &[
            (b' ', b'A', -76),
            (b' ', b'Y', -37),
            (b'A', b' ', -76),
            (b'L', b' ', -37),
            (b'P', b' ', -37),
            (b'Y', b' ', -37),
        ],
        ("Arial", false, true) => &[
            (b' ', b'A', -76),
            (b' ', b'Y', -37),
            (b'A', b' ', -76),
            (b'F', b' ', -37),
            (b'L', b' ', -37),
            (b'P', b' ', -76),
            (b'Y', b' ', -37),
        ],
        ("Arial", true, true) => &[
            (b' ', b'A', -76),
            (b' ', b'Y', -37),
            (b'A', b' ', -76),
            (b'L', b' ', -37),
            (b'P', b' ', -76),
            (b'Y', b' ', -37),
        ],
        ("Times New Roman", false, false) => &[
            (b' ', b'A', -113),
            (b' ', b'T', -37),
            (b' ', b'V', -37),
            (b' ', b'W', -37),
            (b' ', b'Y', -76),
            (b'A', b' ', -113),
            (b'L', b' ', -76),
            (b'P', b' ', -76),
            (b'T', b' ', -37),
            (b'V', b' ', -37),
            (b'W', b' ', -37),
            (b'Y', b' ', -76),
        ],
        ("Times New Roman", true, false) => &[
            (b' ', b'A', -113),
            (b' ', b'T', -37),
            (b' ', b'V', -37),
            (b' ', b'W', -37),
            (b' ', b'Y', -76),
            (b'A', b' ', -113),
            (b'F', b' ', -76),
            (b'L', b' ', -113),
            (b'P', b' ', -113),
            (b'T', b' ', -37),
            (b'V', b' ', -37),
            (b'W', b' ', -37),
            (b'Y', b' ', -76),
            (b'r', b' ', -37),
        ],
        ("Times New Roman", false, true) => &[
            (b' ', b'A', -37),
            (b'A', b' ', -37),
            (b'L', b' ', -37),
            (b'P', b' ', -37),
            (b'T', b' ', -37),
            (b'V', b' ', -37),
        ],
        ("Times New Roman", true, true) => &[
            (b' ', b'A', -76),
            (b' ', b'W', -37),
            (b' ', b'Y', -37),
            (b'A', b' ', -113),
            (b'F', b' ', -37),
            (b'L', b' ', -76),
            (b'P', b' ', -76),
            (b'V', b' ', -37),
            (b'W', b' ', -37),
            (b'Y', b' ', -76),
        ],
        ("Century", false, false) => &[
            (b' ', b'A', -113),
            (b' ', b'Y', -76),
            (b'A', b' ', -113),
            (b'L', b' ', -37),
            (b'P', b' ', -37),
        ],
        _ => return 0,
    };
    pairs
        .iter()
        .find(|(l, r, _)| *l == left && *r == right)
        .map_or(0, |(_, _, units)| *units)
}

// Original Windows Word Times/Mincho controls retain the Latin font's
// legacy kern before a balanced half-em space. The opposite boundary uses
// the fixed half-em cell, and other requested East Asian faces are separate.
pub(crate) fn word_windows_balanced_leading_space_kerning_px(
    font_descriptor: &str,
    left: u8,
) -> Option<f64> {
    if word_layout_platform() != WordLayoutPlatform::Windows {
        return None;
    }
    let WordAsciiMetrics::TimesNewRoman(unit_px, _, _) = word_ascii_metrics(font_descriptor)?
    else {
        return None;
    };
    let (bold, italic) = font_descriptor_style(font_descriptor);
    Some(
        f64::from(legacy_space_kerning_units(
            "Times New Roman",
            bold,
            italic,
            left,
            b' ',
        )) * unit_px,
    )
}

/// The kerning of an ASCII pair with a space in a face whose legacy `kern`
/// table has space pairs its GPOS lacks, on Word for Mac. `None` leaves the
/// pair to the host.
pub(crate) fn word_mac_legacy_space_kerning_px(
    font_descriptor: &str,
    left: u8,
    right: u8,
) -> Option<f64> {
    if word_layout_platform() != WordLayoutPlatform::Mac || (left != b' ' && right != b' ') {
        return None;
    }
    let (size_pt, family) = split_font_descriptor(font_descriptor)?;
    let family = family.trim_matches(|ch| ch == '\'' || ch == '"');
    if !matches!(family, "Arial" | "Times New Roman" | "Century")
        || !size_pt.is_finite()
        || size_pt <= 0.0
    {
        return None;
    }
    let (bold, italic) = font_descriptor_style(font_descriptor);
    let em_px = f64::from(size_pt) * 96.0 / 72.0;
    Some(
        f64::from(legacy_space_kerning_units(
            family, bold, italic, left, right,
        )) * em_px
            / 2048.0,
    )
}

pub(crate) fn aptos_ascii_metrics(
    family: &str,
    em_px: f64,
    bold: bool,
    italic: bool,
) -> Option<WordAsciiMetrics> {
    let family_offset = match family {
        "Aptos" => 0,
        "Aptos Display" => 4,
        _ => return None,
    };
    let face = family_offset + 2 * usize::from(bold) + usize::from(italic);
    Some(WordAsciiMetrics::Aptos(em_px / 2048.0, face))
}

pub(crate) fn word_ascii_metrics(font_descriptor: &str) -> Option<WordAsciiMetrics> {
    word_ascii_metrics_for_platform(font_descriptor, word_layout_platform())
}

pub(crate) fn word_ascii_metrics_for_platform(
    font_descriptor: &str,
    platform: WordLayoutPlatform,
) -> Option<WordAsciiMetrics> {
    #[cfg(test)]
    WORD_FIXED_ASCII_DESCRIPTOR_LOOKUPS.with(|count| count.set(count.get() + 1));
    WORD_FIXED_ASCII_ADVANCE.with(|cell| {
        let mut cached = cell.borrow_mut();
        if let Some((descriptor, cached_platform, advance)) = cached.as_ref() {
            if descriptor == font_descriptor && *cached_platform == platform {
                return *advance;
            }
        }
        let advance = parse_word_ascii_metrics(font_descriptor, platform);
        if let Some((descriptor, cached_platform, cached_advance)) = cached.as_mut() {
            descriptor.clear();
            descriptor.push_str(font_descriptor);
            *cached_platform = platform;
            *cached_advance = advance;
        } else {
            *cached = Some((font_descriptor.to_owned(), platform, advance));
        }
        advance
    })
}

fn parse_word_ascii_metrics(
    font_descriptor: &str,
    platform: WordLayoutPlatform,
) -> Option<WordAsciiMetrics> {
    #[cfg(test)]
    WORD_FIXED_ASCII_DESCRIPTOR_PARSES.with(|count| count.set(count.get() + 1));
    let (size_pt, family) = split_font_descriptor(font_descriptor)?;
    let family = family.trim_matches(|ch| ch == '\'' || ch == '"');
    let family = if platform == WordLayoutPlatform::Windows {
        windows_metric_family(family)
    } else {
        family
    };
    if !size_pt.is_finite() || size_pt <= 0.0 {
        return None;
    }
    let em_px = f64::from(size_pt) * 96.0 / 72.0;
    let (bold, italic) = font_descriptor_style(font_descriptor);
    match family {
        "SimSun" | "宋体" if platform == WordLayoutPlatform::Windows && !bold => {
            Some(WordAsciiMetrics::Fixed(em_px * 0.5))
        }
        "Arial" if platform == WordLayoutPlatform::Windows && !bold && !italic => {
            Some(WordAsciiMetrics::ArialWindows(em_px / 2048.0))
        }
        "Arial" if platform == WordLayoutPlatform::Windows => {
            Some(WordAsciiMetrics::ArialWindowsStyled(
                em_px / 2048.0,
                usize::from(bold) | (usize::from(italic) << 1),
            ))
        }
        "ＭＳ 明朝"
        | "MS 明朝"
        | "MS Mincho"
        | "ＭＳ明朝"
        | "Mincho"
        | "ＭＳ ゴシック"
        | "MS ゴシック"
        | "MS Gothic"
        | "ＭＳゴシック" => Some(WordAsciiMetrics::Fixed(
            em_px
                * if bold && platform == WordLayoutPlatform::Mac {
                    0.52
                } else if bold && platform == WordLayoutPlatform::Windows {
                    // The MS Mincho and MS Gothic half-width letters
                    // both gain the same 1/256 em as a full cell.
                    129.0 / 256.0
                } else {
                    0.5
                },
        )),
        "游明朝" | "Yu Mincho" | "YuMincho" | "YuMincho-Regular" => Some(if bold {
            WordAsciiMetrics::YuMinchoBold(
                em_px / 2048.0,
                !italic && platform == WordLayoutPlatform::Mac,
                if platform == WordLayoutPlatform::Mac {
                    2048.0 * MAC_SYNTHETIC_BOLD_EM
                } else {
                    1.0
                },
            )
        } else {
            WordAsciiMetrics::YuMincho(
                em_px / 2048.0,
                !italic && platform == WordLayoutPlatform::Mac,
            )
        }),
        "游ゴシック Light" | "Yu Gothic Light" | "YuGothic-Light" if !bold && !italic => {
            Some(WordAsciiMetrics::YuGothicLight(em_px / 2048.0))
        }
        "游ゴシック Light" | "Yu Gothic Light" | "YuGothic-Light"
            if bold && !italic && platform == WordLayoutPlatform::Mac =>
        {
            Some(WordAsciiMetrics::YuGothicLightBold(em_px / 2048.0))
        }
        "Times New Roman" if platform == WordLayoutPlatform::Windows => Some(
            WordAsciiMetrics::TimesNewRoman(em_px / 2048.0, bold, italic),
        ),
        "Century" if !italic || platform == WordLayoutPlatform::Windows => Some(if bold {
            WordAsciiMetrics::CenturyBold(em_px / 2048.0, platform)
        } else {
            WordAsciiMetrics::Century(em_px / 2048.0, platform)
        }),
        "Bookman Old Style" if !bold && !italic => Some(WordAsciiMetrics::Bookman(em_px / 2048.0)),
        "Calibri" if !italic => Some(WordAsciiMetrics::Calibri(em_px / 2048.0, bold)),
        // Browser hosts may substitute Cambria. Native painting retains the
        // selected face's existing advance and pair-kerning measurements.
        "Cambria"
            if cfg!(target_arch = "wasm32")
                && platform == WordLayoutPlatform::Mac
                && !bold
                && !italic =>
        {
            Some(WordAsciiMetrics::Cambria(em_px / 2048.0))
        }
        "Aptos" | "Aptos Display" if platform == WordLayoutPlatform::Mac => {
            aptos_ascii_metrics(family, em_px, bold, italic)
        }
        "Noto Sans" if !bold && !italic => Some(WordAsciiMetrics::NotoSans(em_px / 2048.0)),
        "Noto Sans JP" | "NotoSansJP" if !bold && !italic => {
            Some(WordAsciiMetrics::NotoSansJp(em_px / 1000.0))
        }
        _ => None,
    }
}

/// Whether `family` is one of Word's fixed-pitch Japanese faces: ＭＳ 明朝 and
/// ＭＳ ゴシック under their Japanese, English and PostScript names. Their
/// proportional siblings (ＭＳ Ｐ明朝, ＭＳ Ｐゴシック, MS UI Gothic) are not.
pub fn is_word_monospace_family(family: &str) -> bool {
    let family = metric_family_for_platform(family.trim().trim_matches(['\'', '"']));
    matches!(
        family,
        "ＭＳ 明朝"
            | "MS 明朝"
            | "MS Mincho"
            | "ＭＳ明朝"
            | "Mincho"
            | "MS-Mincho"
            | "ＭＳ ゴシック"
            | "MS ゴシック"
            | "MS Gothic"
            | "ＭＳゴシック"
            | "MS-Gothic"
    )
}

thread_local! {
    static WORD_MONOSPACE_EM: std::cell::RefCell<Option<(String, WordLayoutPlatform, Option<f64>)>> =
        const { std::cell::RefCell::new(None) };
}

/// The em size in px of `font_descriptor` when its requested (first) family
/// is a Word fixed-pitch face ([`is_word_monospace_family`]), else `None`.
/// Cached for the last descriptor: the wrap loop asks once per grapheme.
pub fn word_monospace_em_px(font_descriptor: &str) -> Option<f64> {
    let platform = word_layout_platform();
    WORD_MONOSPACE_EM.with(|cell| {
        let mut cached = cell.borrow_mut();
        if let Some((descriptor, cached_platform, em)) = cached.as_ref() {
            if descriptor == font_descriptor && *cached_platform == platform {
                return *em;
            }
        }
        let em = parse_word_monospace_em_px(font_descriptor);
        *cached = Some((font_descriptor.to_owned(), platform, em));
        em
    })
}

#[cfg(test)]
thread_local! {
    pub(crate) static WORD_MONOSPACE_DESCRIPTOR_PARSES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

fn parse_word_monospace_em_px(font_descriptor: &str) -> Option<f64> {
    #[cfg(test)]
    WORD_MONOSPACE_DESCRIPTOR_PARSES.with(|count| count.set(count.get() + 1));
    split_font_descriptor(font_descriptor)
        .filter(|(size_pt, family)| {
            size_pt.is_finite() && *size_pt > 0.0 && is_word_monospace_family(family)
        })
        .map(|(size_pt, _)| f64::from(size_pt) * 96.0 / 72.0)
}

/// The double-byte (full-width) characters of code page 932 that lie outside
/// the CJK blocks [`word_monospace_cell_em`] matches by range: the symbols,
/// Greek, Cyrillic, box drawing and NEC special characters of JIS X 0208 and
/// its Windows extensions. Taken from the decode direction of CP932 (every
/// double-byte sequence and the scalar it maps to, user-defined area
/// excluded), so encode-only best fits such as `¢` and `−` are not in it.
/// Sorted and non-overlapping, for a binary search.
///
/// ＭＳ 明朝 and ＭＳ ゴシック draw all of these on a full cell. A host that
/// substitutes a proportional face measures many of them narrower: Hiragino
/// sets `“` at 0.49em, `×` at 0.68em and `‐` at 0.33em, where Word for Mac's
/// PDFs of ＭＳ 明朝 text advance `‐` and `π` by one em.
#[rustfmt::skip]
const CP932_DOUBLE_BYTE_SYMBOLS: &[(u32, u32)] = &[
    (0x00A7, 0x00A8), (0x00B0, 0x00B1), (0x00B4, 0x00B4), (0x00B6, 0x00B6), (0x00D7, 0x00D7),
    (0x00F7, 0x00F7), (0x0391, 0x03A1), (0x03A3, 0x03A9), (0x03B1, 0x03C1), (0x03C3, 0x03C9),
    (0x0401, 0x0401), (0x0410, 0x044F), (0x0451, 0x0451), (0x2010, 0x2010), (0x2015, 0x2015),
    (0x2018, 0x2019), (0x201C, 0x201D), (0x2020, 0x2021), (0x2025, 0x2026), (0x2030, 0x2030),
    (0x2032, 0x2033), (0x203B, 0x203B), (0x2103, 0x2103), (0x2116, 0x2116), (0x2121, 0x2121),
    (0x212B, 0x212B), (0x2160, 0x2169), (0x2170, 0x2179), (0x2190, 0x2193), (0x21D2, 0x21D2),
    (0x21D4, 0x21D4), (0x2200, 0x2200), (0x2202, 0x2203), (0x2207, 0x2208), (0x220B, 0x220B),
    (0x2211, 0x2211), (0x221A, 0x221A), (0x221D, 0x2220), (0x2225, 0x2225), (0x2227, 0x222C),
    (0x222E, 0x222E), (0x2234, 0x2235), (0x223D, 0x223D), (0x2252, 0x2252), (0x2260, 0x2261),
    (0x2266, 0x2267), (0x226A, 0x226B), (0x2282, 0x2283), (0x2286, 0x2287), (0x22A5, 0x22A5),
    (0x22BF, 0x22BF), (0x2312, 0x2312), (0x2460, 0x2473), (0x2500, 0x2503), (0x250C, 0x250C),
    (0x250F, 0x2510), (0x2513, 0x2514), (0x2517, 0x2518), (0x251B, 0x251D), (0x2520, 0x2520),
    (0x2523, 0x2525), (0x2528, 0x2528), (0x252B, 0x252C), (0x252F, 0x2530), (0x2533, 0x2534),
    (0x2537, 0x2538), (0x253B, 0x253C), (0x253F, 0x253F), (0x2542, 0x2542), (0x254B, 0x254B),
    (0x25A0, 0x25A1), (0x25B2, 0x25B3), (0x25BC, 0x25BD), (0x25C6, 0x25C7), (0x25CB, 0x25CB),
    (0x25CE, 0x25CF), (0x25EF, 0x25EF), (0x2605, 0x2606), (0x2640, 0x2640), (0x2642, 0x2642),
    (0x266A, 0x266A), (0x266D, 0x266D), (0x266F, 0x266F),
];

const CP932_SYMBOL_FIRST: u32 = CP932_DOUBLE_BYTE_SYMBOLS[0].0;
const CP932_SYMBOL_LAST: u32 = CP932_DOUBLE_BYTE_SYMBOLS[CP932_DOUBLE_BYTE_SYMBOLS.len() - 1].1;
const CP932_SYMBOL_WORDS: usize = ((CP932_SYMBOL_LAST - CP932_SYMBOL_FIRST) / 64 + 1) as usize;

// Build the lookup from the decoder-checked ranges so there is only one
// source for the repertoire. A lookup touches at most one word of the bitmap.
const CP932_SYMBOL_BITMAP: [u64; CP932_SYMBOL_WORDS] = {
    let mut bitmap = [0; CP932_SYMBOL_WORDS];
    let mut index = 0;
    while index < CP932_DOUBLE_BYTE_SYMBOLS.len() {
        let (start, end) = CP932_DOUBLE_BYTE_SYMBOLS[index];
        let mut offset = start - CP932_SYMBOL_FIRST;
        while offset <= end - CP932_SYMBOL_FIRST {
            bitmap[(offset / 64) as usize] |= 1 << (offset % 64);
            offset += 1;
        }
        index += 1;
    }
    bitmap
};

fn is_cp932_double_byte_symbol(scalar: u32) -> bool {
    let offset = scalar.wrapping_sub(CP932_SYMBOL_FIRST);
    CP932_SYMBOL_BITMAP
        .get((offset / 64) as usize)
        .is_some_and(|word| word & (1 << (offset % 64)) != 0)
}

/// The cell a single-scalar grapheme occupies in a Word fixed-pitch face, in
/// em: 1 for the double-byte repertoire of code page 932 (CJK ideographs,
/// kana, CJK symbols and punctuation, enclosed CJK and compatibility
/// characters, full-width forms, and the JIS symbols, Greek, Cyrillic and box
/// drawing of [`CP932_DOUBLE_BYTE_SYMBOLS`]) and ½ for ASCII and half-width
/// katakana. These faces set every glyph on that grid, so the advance follows
/// from the character alone and Word's line breaks do not depend on which face
/// a host substitutes for a missing ＭＳ 明朝 (jlsi/jade#469). Other characters
/// return `None` and keep the host measurement.
#[inline]
pub fn word_monospace_cell_em(grapheme: &str) -> Option<f64> {
    // ASCII, kana (U+3000..=U+30FF) and the most frequent CJK ideographs
    // (U+4E00..=U+9FFF) need no scalar decoding. Exact slice lengths keep
    // combining sequences and variation selectors on the shaping path.
    match grapheme.as_bytes() {
        [b' '..=b'~'] => Some(0.5),
        [_] | [] => None,
        [0xe3, 0x80..=0x83, _] | [0xe4, 0xb8..=0xbf, _] | [0xe5..=0xe9, _, _] => Some(1.0),
        _ => other_monospace_cell_em(grapheme),
    }
}

fn other_monospace_cell_em(grapheme: &str) -> Option<f64> {
    // A multi-scalar cluster still needs host shaping. Check its byte
    // length against the first scalar without decoding a second one.
    let ch = grapheme.chars().next()?;
    if grapheme.len() != ch.len_utf8() {
        return None;
    }
    match ch as u32 {
        0xFF61..=0xFF9F => Some(0.5),
        0x2010 // JIS hyphen, a full cell in MS Mincho (Word math.docx).
        | 0x31F0..=0x31FF
        | 0x3200..=0x33FF
        | 0x3400..=0x4DBF
        | 0xF900..=0xFAFF
        | 0xFF01..=0xFF60
        | 0xFFE0..=0xFFE6
        | 0x20000..=0x2FFFD => Some(1.0),
        scalar if is_cp932_double_byte_symbol(scalar) => Some(1.0),
        _ => None,
    }
}

/// In the proportional Japanese fonts the balanced grid follows
/// character classes. Even an em-wide kana such as MS PGothic の
/// gets one interval, while its half-em brackets get two.
pub(crate) fn windows_proportional_single_interval(grapheme: &str) -> bool {
    grapheme.starts_with(|c: char| {
        matches!(c,
            '\u{2015}' | '\u{2026}' | '\u{3000}'..='\u{3007}'
                | '\u{3040}'..='\u{30fa}' | '\u{30fc}'..='\u{30ff}'
        )
    })
}

/// On Windows the Latin-1 range takes one tracking interval even
/// when the MS face gives a symbol (e.g. × or ÷) an em-wide glyph.
/// Both the JIS parallel sign and its double-vertical-line spelling
/// take two. Greek, Cyrillic and geometric shapes follow the cell.
pub(crate) fn windows_double_grid_interval(grapheme: &str) -> bool {
    grapheme.starts_with(|c| c > '\u{ff}')
        && (grapheme == "‖" || word_monospace_cell_em(grapheme) == Some(1.0))
}

/// The advance Word gives `grapheme` set in `font_descriptor` when the face is
/// fixed-pitch and the character's cell is known ([`word_monospace_cell_em`]).
pub fn word_monospace_advance_px(font_descriptor: &str, grapheme: &str) -> Option<f64> {
    let cell = word_monospace_cell_em(grapheme)?;
    Some(word_monospace_em_px(font_descriptor)? * cell)
}

/// Width of the number inserted before a generated TOC heading. Word
/// selects the tab from the TOC style before it lays out the page.
pub fn windows_toc_label_width_twips(
    font_descriptor: &str,
    east_asia: Option<&str>,
    text: &str,
) -> Option<i64> {
    let em = font_em_px(font_descriptor)?;
    let metrics = word_ascii_metrics(font_descriptor);
    // A Latin face explicitly chosen for both scripts can suppress
    // the East Asian / number spacing while Word sizes the field.
    let gap = if east_asia == Some("Times New Roman") {
        0.0
    } else {
        em / 4.0
    };
    let mut width = 0.0;
    let mut previous = None;
    for ch in text.chars() {
        let asian = !ch.is_ascii();
        if previous.is_some_and(|before| before != asian) && !ch.is_ascii_punctuation() {
            width += gap;
        }
        width += if asian {
            em
        } else {
            // Measure punctuation and tabular digits independently of
            // the text shaper, which is not attached during field update.
            let letter = match ch {
                'A'..='Z' => Some(ch as usize - 'A' as usize),
                'a'..='z' => Some(ch as usize - 'a' as usize + 26),
                _ => None,
            };
            // hmtx advances of the regular A-Z and a-z list labels.
            const TIMES: [u16; 52] = [
                1479, 1366, 1366, 1479, 1251, 1139, 1479, 1479, 682, 797, 1479, 1251, 1821, 1479,
                1479, 1139, 1479, 1366, 1139, 1251, 1479, 1479, 1933, 1479, 1479, 1251, 909, 1024,
                909, 1024, 909, 682, 1024, 1024, 569, 569, 1024, 569, 1593, 1024, 1024, 1024, 1024,
                682, 797, 569, 1024, 1024, 1479, 1024, 1024, 909,
            ];
            const ARIAL: [u16; 52] = [
                1366, 1366, 1479, 1479, 1366, 1251, 1593, 1479, 569, 1024, 1366, 1139, 1706, 1479,
                1593, 1366, 1593, 1479, 1366, 1251, 1479, 1366, 1933, 1366, 1366, 1251, 1139, 1139,
                1024, 1139, 1139, 569, 1139, 1139, 455, 455, 1024, 455, 1706, 1139, 1139, 1139,
                1139, 682, 1024, 569, 1139, 1024, 1479, 1024, 1024, 1024,
            ];
            match metrics {
                Some(WordAsciiMetrics::TimesNewRoman(unit, _, _)) => {
                    unit * match ch {
                        '.' | ',' | ' ' => 512.0,
                        '(' | ')' | '-' => 682.0,
                        _ => letter.map_or(1024.0, |i| f64::from(TIMES[i])),
                    }
                }
                Some(
                    WordAsciiMetrics::ArialWindows(unit)
                    | WordAsciiMetrics::ArialWindowsStyled(unit, _),
                ) => {
                    unit * match ch {
                        '.' | ',' | ' ' => 569.0,
                        '(' | ')' | '-' => 682.0,
                        _ => letter.map_or(1139.0, |i| f64::from(ARIAL[i])),
                    }
                }
                _ => metrics
                    .and_then(|m| m.advance_px(ch as u8))
                    .unwrap_or(em * 0.5),
            }
        };
        previous = (!ch.is_ascii_punctuation()).then_some(asian);
    }
    Some((width * 15.0).round() as i64)
}

// MS PGothic uses a 256-unit em with proportional kana and punctuation.
// These advances are used by the Mac profile even when the host substitutes
// a fixed-pitch Japanese face. Zero entries leave unsupported glyphs to it.
const MS_PGOTHIC_ASCII_UNITS: [u16; 95] = [
    78, 56, 128, 128, 128, 128, 152, 52, 78, 78, 128, 128, 52, 128, 52, 128, 128, 128, 128, 128,
    128, 128, 128, 128, 128, 128, 52, 52, 128, 128, 128, 116, 171, 162, 163, 170, 166, 145, 141,
    174, 164, 63, 139, 153, 138, 190, 164, 181, 158, 181, 160, 154, 151, 164, 162, 190, 154, 151,
    145, 86, 129, 86, 106, 78, 106, 122, 127, 128, 127, 128, 78, 118, 128, 54, 56, 118, 54, 188,
    128, 130, 127, 127, 89, 118, 90, 128, 122, 166, 118, 122, 117, 60, 60, 60, 106,
];
const MS_PGOTHIC_PUNCTUATION_UNITS: [u16; 33] = [
    170, 170, 170, 256, 256, 256, 256, 256, 128, 128, 128, 128, 128, 128, 128, 128, 128, 128, 256,
    256, 128, 128, 256, 256, 256, 256, 256, 256, 256, 256, 256, 256, 256,
];
const MS_PGOTHIC_KANA_UNITS: [u16; 191] = [
    191, 241, 206, 242, 154, 181, 192, 231, 206, 242, 256, 256, 216, 231, 151, 209, 242, 251, 204,
    229, 196, 226, 196, 196, 246, 251, 256, 256, 236, 246, 236, 236, 221, 231, 206, 244, 245, 231,
    231, 196, 226, 231, 241, 256, 256, 256, 256, 256, 256, 246, 246, 246, 256, 256, 256, 256, 256,
    256, 256, 256, 256, 228, 256, 251, 251, 206, 216, 256, 216, 251, 186, 221, 206, 191, 221, 256,
    216, 221, 256, 256, 256, 219, 246, 211, 211, 211, 0, 0, 256, 256, 128, 128, 188, 179, 256, 256,
    194, 230, 167, 211, 193, 241, 190, 229, 207, 239, 211, 236, 246, 247, 206, 241, 238, 246, 204,
    228, 256, 256, 230, 230, 231, 247, 234, 251, 206, 226, 196, 236, 233, 246, 188, 221, 236, 227,
    246, 166, 181, 241, 233, 211, 238, 181, 256, 256, 256, 196, 221, 221, 206, 226, 226, 242, 242,
    242, 236, 244, 244, 231, 171, 250, 184, 230, 206, 251, 208, 246, 161, 186, 207, 191, 256, 218,
    221, 196, 241, 256, 256, 206, 221, 246, 186, 199, 233, 246, 247, 236, 128, 246, 191, 191, 256,
];
const MS_PGOTHIC_WIDTH_FORMS_UNITS: [u16; 159] = [
    256, 256, 256, 256, 256, 256, 256, 128, 128, 256, 256, 170, 256, 170, 256, 175, 175, 175, 175,
    175, 175, 175, 175, 175, 175, 128, 128, 256, 256, 256, 256, 256, 183, 199, 190, 194, 182, 162,
    198, 197, 70, 155, 193, 161, 239, 197, 206, 182, 206, 194, 190, 158, 197, 183, 251, 167, 166,
    166, 128, 256, 128, 128, 256, 128, 147, 154, 144, 154, 144, 76, 148, 159, 64, 64, 152, 64, 240,
    159, 155, 155, 154, 97, 146, 86, 159, 131, 199, 133, 127, 130, 128, 256, 128, 256, 128, 128,
    113, 113, 113, 113, 113, 140, 134, 114, 123, 120, 132, 134, 129, 112, 128, 164, 158, 145, 160,
    153, 163, 144, 167, 138, 159, 134, 170, 151, 163, 165, 142, 135, 154, 154, 154, 118, 165, 153,
    148, 166, 126, 163, 132, 140, 157, 164, 155, 116, 169, 130, 156, 170, 164, 133, 143, 131, 168,
    145, 143, 151, 144, 64, 59,
];

fn is_ms_pgothic(family: &str) -> bool {
    matches!(
        family,
        "ＭＳ Ｐゴシック" | "ＭＳＰゴシック" | "MS P Gothic" | "MS PGothic" | "MS-PGothic"
    )
}

fn ms_pgothic_size_pt(font_descriptor: &str) -> Option<f32> {
    let (size_pt, family) = split_font_descriptor(font_descriptor)?;
    (size_pt.is_finite() && size_pt > 0.0 && is_ms_pgothic(family.trim_matches(['\'', '"'])))
        .then_some(size_pt)
}

/// Word's PDF and XPS subsets can retain U+0020 but omit U+3000. Both
/// layout and the printer need the original advance for that blank.
pub(crate) fn windows_ideographic_space_em(family: &str) -> Option<f64> {
    if family.eq_ignore_ascii_case("Meiryo UI") {
        // Meiryo UI 6.51, all four styles. Meiryo itself uses a full em.
        Some(1360.0 / 2048.0)
    } else if is_ms_pgothic(family) {
        Some(f64::from(MS_PGOTHIC_PUNCTUATION_UNITS[0]) / 256.0)
    } else {
        None
    }
}

fn ms_pgothic_advance_px(font_descriptor: &str, grapheme: &str) -> Option<f64> {
    // Most descriptors don't use this override. Reuse the family match
    // for adjacent graphemes instead of parsing the same font for each one.
    thread_local! {
        static LAST: std::cell::RefCell<Option<(String, Option<f32>)>> = const { std::cell::RefCell::new(None) };
    }
    let size_pt = if font_descriptor.len() > 1024 {
        ms_pgothic_size_pt(font_descriptor)
    } else {
        LAST.with(|last| {
            let mut last = last.borrow_mut();
            if let Some((descriptor, size)) = last.as_ref() {
                if descriptor == font_descriptor {
                    return *size;
                }
            }
            let size = ms_pgothic_size_pt(font_descriptor);
            *last = Some((font_descriptor.to_owned(), size));
            size
        })
    }?;
    let mut chars = grapheme.chars();
    let codepoint = chars.next()? as usize;
    if chars.next().is_some() {
        return None;
    }
    let units = match codepoint {
        0x0020..=0x007e => MS_PGOTHIC_ASCII_UNITS[codepoint - 0x0020],
        0x3000..=0x3020 => MS_PGOTHIC_PUNCTUATION_UNITS[codepoint - 0x3000],
        0x3041..=0x30ff => MS_PGOTHIC_KANA_UNITS[codepoint - 0x3041],
        0x3400..=0x4dbf | 0x4e00..=0x9fff | 0xf900..=0xfaff => 256,
        0xff01..=0xff9f => MS_PGOTHIC_WIDTH_FORMS_UNITS[codepoint - 0xff01],
        _ => return None,
    };
    (units != 0).then_some(f64::from(units) * f64::from(size_pt) / 192.0)
}

#[cfg(test)]
thread_local! {
    pub(crate) static WORD_FIXED_CJK_DESCRIPTOR_PARSES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Full-em CJK faces whose default wide glyphs retain fixed advance in Word.
/// Proportional faces and unknown descriptors keep their host shaping path.
pub(crate) fn cached_word_fixed_east_asian_em_px(descriptor: &str) -> Option<f64> {
    thread_local! { static LAST: std::cell::RefCell<Option<(String, WordLayoutPlatform, Option<f64>)>> = const { std::cell::RefCell::new(None) }; }
    thread_local! { static FACES: std::cell::RefCell<[rustc_hash::FxHashMap<String, Option<f64>>; 2]> = Default::default(); }
    let platform = word_layout_platform();
    let platform_index = usize::from(platform == WordLayoutPlatform::Windows);
    LAST.with(|last| {
        let mut last = last.borrow_mut();
        if let Some((key, cached_platform, value)) = last.as_ref() {
            if key == descriptor && *cached_platform == platform {
                return *value;
            }
        }
        let value = FACES.with(|faces| {
            let mut caches = faces.borrow_mut();
            let faces = &mut caches[platform_index];
            if let Some(value) = faces.get(descriptor) {
                return *value;
            }
            let value = word_fixed_east_asian_em_px(descriptor);
            if faces.len() >= 128 {
                faces.clear();
            }
            // Do not retain arbitrarily large public descriptors.
            if descriptor.len() <= 1024 {
                faces.insert(descriptor.to_owned(), value);
            }
            value
        });
        match last.as_mut() {
            Some((key, cached_platform, cached)) => {
                key.clear();
                key.push_str(descriptor);
                *cached_platform = platform;
                *cached = value;
            }
            None => *last = Some((descriptor.to_owned(), platform, value)),
        }
        value
    })
}

pub(crate) fn word_fixed_east_asian_em_px(font_descriptor: &str) -> Option<f64> {
    #[cfg(test)]
    WORD_FIXED_CJK_DESCRIPTOR_PARSES.with(|count| count.set(count.get() + 1));
    let (size_pt, family) = split_font_descriptor(font_descriptor)?;
    if !size_pt.is_finite() || size_pt <= 0.0 {
        return None;
    }
    let family = family.trim_matches(|ch| ch == '\'' || ch == '"');
    let family = metric_family_for_platform(family);
    // In Word for Windows these faces set wide Japanese characters,
    // including brackets and stops, on full cells even with
    // compressPunctuation and useFELayout. SimSun uses half-width
    // Latin cells. The other faces here keep proportional Latin text.
    if word_layout_platform() == WordLayoutPlatform::Windows
        && matches!(
            family,
            "HG丸ｺﾞｼｯｸM-PRO"
                | "HGMaruGothicMPRO"
                | "SimSun"
                | "宋体"
                | "Microsoft YaHei"
                | "微软雅黑"
                | "Microsoft YaHei UI"
                | "Gungsuh"
                // The Windows substitute for the CJK family is MS Mincho.
                | "Noto Sans CJK JP"
                | "Noto Sans JP"
                | "NotoSansJP"
                | "Yu Gothic"
                | "游ゴシック"
                | "YuGothic"
                | "Meiryo"
                | "メイリオ"
        )
    {
        return Some(f64::from(size_pt) * 96.0 / 72.0);
    }
    matches!(
        family,
        "ＭＳ 明朝"
            | "MS 明朝"
            | "MS Mincho"
            | "ＭＳ明朝"
            | "Mincho"
            | "ＭＳ ゴシック"
            | "MS ゴシック"
            | "MS Gothic"
            | "ＭＳゴシック"
            | "游明朝"
            | "Yu Mincho"
            | "YuMincho"
            | "YuMincho-Regular"
    )
    .then_some(f64::from(size_pt) * 96.0 / 72.0)
}

/// Numeric non-ASCII advances verified in original Word Mac PDF subsets.
/// The regular MS Mincho and Yu Gothic Light U+2026 glyphs both have a 1em
/// hmtx advance, despite selecting the HAnsi slot (General Punctuation).
/// Calibri Bold's U+2014 has 1854/2048em in both original section headings.
/// Regular Noto Sans U+25CB has 1237/2048em in the original Yokohama title.
/// The inline emoji probe gives the text heart a half-em in MS Mincho
/// and a full em in Yu Mincho.
/// This is an observed face metric, not a Unicode-wide width assumption.
/// Unknown characters/faces/styles retain the host measurement.
#[inline]
pub fn word_observed_unicode_advance_px(font_descriptor: &str, grapheme: &str) -> Option<f64> {
    if !matches!(grapheme, "…" | "—" | "○" | "\u{a0}" | "△" | "♥") {
        return None;
    }
    let (size_pt, family) = split_font_descriptor(font_descriptor)?;
    if !size_pt.is_finite() || size_pt <= 0.0 {
        return None;
    }
    let family = family.trim_matches(|ch| ch == '\'' || ch == '"');
    let family = metric_family_for_platform(family);
    if grapheme == "△" {
        return matches!(family, "Cambria Math" | "CambriaMath")
            .then_some(f64::from(size_pt) * 96.0 / 72.0 * 1482.0 / 2048.0);
    }
    if grapheme == "\u{a0}" {
        let units = match family {
            "游明朝" | "Yu Mincho" | "YuMincho" | "YuMincho-Regular" => YU_MINCHO_ASCII_UNITS[0],
            "游ゴシック Light" | "Yu Gothic Light" | "YuGothic-Light" => 584,
            _ => return None,
        };
        return Some(f64::from(size_pt) * 96.0 / 72.0 * f64::from(units) / 2048.0);
    }
    let (bold, italic) = font_descriptor_style(font_descriptor);
    if grapheme == "—" {
        return (bold && !italic && family == "Calibri")
            .then_some(f64::from(size_pt) * 96.0 / 72.0 * 1854.0 / 2048.0);
    }
    if bold || italic {
        return None;
    }
    if grapheme == "♥" {
        let cell = match family {
            "ＭＳ 明朝" | "MS 明朝" | "MS Mincho" | "ＭＳ明朝" | "MS-Mincho" | "Mincho" => {
                0.5
            }
            "游明朝" | "Yu Mincho" | "YuMincho" | "YuMincho-Regular" => 1.0,
            _ => return None,
        };
        return Some(f64::from(size_pt) * 96.0 / 72.0 * cell);
    }
    if grapheme == "○" {
        return (family == "Noto Sans")
            .then_some(f64::from(size_pt) * 96.0 / 72.0 * 1237.0 / 2048.0);
    }
    match family {
        "ＭＳ 明朝"
        | "MS 明朝"
        | "MS Mincho"
        | "ＭＳ明朝"
        | "MS-Mincho"
        | "游ゴシック Light"
        | "Yu Gothic Light"
        | "YuGothic-Light" => Some(f64::from(size_pt) * 96.0 / 72.0),
        _ => None,
    }
}

/// How far Word for Mac 16.114 closes a pair of kana in Yu Mincho where it
/// shapes the run: every pair it closes on the 88 pages of a pleading, in
/// 2048ths of an em. The face macOS has closes fewer pairs, and by less, so a
/// host's own measurement is no substitute.
pub(crate) fn word_mac_kana_pair_kerning_px(
    font_descriptor: &str,
    previous: &str,
    current: &str,
) -> Option<f64> {
    let units = match (previous, current) {
        ("す", "。") | ("ず", "、") => -307.0,
        ("ぎ", "、") => -266.0,
        ("え", "で" | "て") => -143.0,
        ("プ", "ル") | ("っ", "て") | ("げ", "の" | "た" | "が" | "る") | ("ダ", "ク") => {
            -123.0
        }
        ("し", "て") | ("ど", "の" | "う") => -102.0,
        ("す", "べ") => -82.0,
        _ => return None,
    };
    match word_ascii_metrics_for_platform(font_descriptor, WordLayoutPlatform::Mac)? {
        WordAsciiMetrics::YuMincho(unit_px, _) | WordAsciiMetrics::YuMinchoBold(unit_px, _, _) => {
            Some(units * unit_px)
        }
        _ => None,
    }
}

/// Whether a face has its kerning pairs in GPOS alone. Word for Mac 16.118
/// reads those with `enableOpenTypeFeatures`, on by default from compatibility
/// mode 15: with `w:kern`, `Wo` in 10.5pt Yu Mincho is 9.69pt apart then and
/// 10.32pt otherwise. Faces with a `kern` table are always kerned.
pub(crate) fn word_mac_face_lacks_kern_table(font_descriptor: &str) -> bool {
    split_font_descriptor(font_descriptor).is_some_and(|(_, family)| {
        matches!(
            family
                .split(',')
                .next()
                .unwrap_or_default()
                .trim()
                .trim_matches(['\'', '"']),
            "Yu Mincho"
                | "游明朝"
                | "YuMincho"
                | "YuMincho-Regular"
                | "Yu Mincho Light"
                | "游明朝 Light"
                | "Yu Mincho Demibold"
                | "游明朝 Demibold"
                | "Yu Gothic"
                | "游ゴシック"
                | "YuGothic"
                | "Yu Gothic Light"
                | "游ゴシック Light"
                | "YuGothic-Light"
                | "Yu Gothic Medium"
                | "游ゴシック Medium"
        )
    })
}

/// Whether a CSS font shorthand asks for a bold and an italic face.
pub(crate) fn font_descriptor_style(font_descriptor: &str) -> (bool, bool) {
    let mut bold = false;
    let mut italic = false;
    for token in font_descriptor.split_whitespace() {
        if token.ends_with("pt") && token[..token.len() - 2].parse::<f32>().is_ok() {
            break;
        }
        match token {
            "bold" | "bolder" | "700" | "800" | "900" => bold = true,
            "italic" | "oblique" => italic = true,
            _ => {}
        }
    }
    (bold, italic)
}

// A leading ASCII size token terminates the original style scan immediately.
// Keep Unicode whitespace and arbitrary prefixes on the existing parser path.
#[inline]
fn synthetic_bold_descriptor_needs_style_scan(font_descriptor: &str) -> bool {
    let bytes = font_descriptor.as_bytes();
    if !bytes.first().is_some_and(u8::is_ascii_digit) {
        return true;
    }
    let end = bytes
        .iter()
        .position(u8::is_ascii_whitespace)
        .unwrap_or(bytes.len());
    let first = &font_descriptor[..end];
    !(first.is_ascii() && first.ends_with("pt"))
}

// Original Windows Word size sweeps retain full cells, half-width kana and
// ideographic gaps. Their half-device-pixel ems are reproduced by realizing
// each cell on the 600dpi font grid and quantizing its requested advance on
// a 1024-unit measurement grid. The independent 25.5pt controls distinguish
// this from rounding a 1000-unit scale, which accumulates false expansion.
// Entries are full cell, half cell and ideographic space respectively.
pub(crate) fn word_windows_cjk_extra_advances_px(font_descriptor: &str) -> [f64; 3] {
    let (bold, italic) = font_descriptor_style(font_descriptor);
    if bold {
        let extra = word_windows_cjk_synthetic_bold_extra_advance_px(font_descriptor);
        return [extra, extra, 0.0];
    }
    if italic {
        return [0.0; 3];
    }
    let Some((size_pt, family)) = split_font_descriptor(font_descriptor) else {
        return [0.0; 3];
    };
    let family = family
        .split(',')
        .next()
        .unwrap_or_default()
        .trim()
        .trim_matches(['\'', '"']);
    let family = windows_metric_family(family);
    if !size_pt.is_finite()
        || size_pt <= 0.0
        || !(is_word_monospace_family(family)
            || matches!(family, "Yu Mincho" | "游明朝" | "游明朝体" | "YuMincho"))
    {
        return [0.0; 3];
    }
    let nominal = f64::from(size_pt) * 600.0 / 72.0;
    let half_device = (nominal.fract() - 0.5).abs() <= 1e-6;
    // Independent MS Mincho half-point controls retain printer quantization
    // for full cells and ideographic gaps outside half-device ems. Integer
    // sizes, including the preserved 22pt original, have a different PDF
    // advance and retain their existing policy. Half-width kana outside
    // half-device ems also need separate screen/print investigation.
    if !half_device {
        let half_point = (f64::from(size_pt).fract() - 0.5).abs() <= 1e-6;
        if !(half_point
            && matches!(
                family,
                "MS Mincho"
                    | "ＭＳ 明朝"
                    | "MS 明朝"
                    | "ＭＳ明朝"
                    | "Yu Mincho"
                    | "游明朝"
                    | "游明朝体"
                    | "YuMincho"
            ))
        {
            return [0.0; 3];
        }
    }
    let realized = nominal.round();
    let cell_extra = |cell: f64| {
        let cell_nominal = nominal * cell;
        let cell_realized = (realized * cell).round();
        let units_per_pixel = (1024.0 / cell_realized).floor();
        if units_per_pixel <= 0.0 {
            return 0.0;
        }
        let advance = (cell_nominal * units_per_pixel).round() / units_per_pixel;
        (advance - cell_nominal) * 96.0 / 600.0
    };
    let full = cell_extra(1.0);
    let half = if half_device { cell_extra(0.5) } else { 0.0 };
    [full, half, full]
}

pub(crate) fn word_windows_cjk_synthetic_bold_extra_advance_px(font_descriptor: &str) -> f64 {
    if !synthetic_bold_descriptor_needs_style_scan(font_descriptor)
        || !font_descriptor_style(font_descriptor).0
    {
        return 0.0;
    }
    let Some((size_pt, family)) = split_font_descriptor(font_descriptor) else {
        return 0.0;
    };
    let family = family
        .split(',')
        .next()
        .unwrap_or_default()
        .trim()
        .trim_matches(['\'', '"']);
    let family = windows_metric_family(family);
    // Inherited Yu Mincho controls from Windows Word 16.0.19127.20936
    // retain 1/1024 em per bold CJK cell. The 12/14/20/40pt long runs
    // distinguish it from both nominal cells and MS Mincho's heavier bold.
    if matches!(family, "Yu Mincho" | "游明朝" | "游明朝体" | "YuMincho")
        && size_pt.is_finite()
        && size_pt > 0.0
    {
        return f64::from(size_pt) * 96.0 / 72.0 / 1024.0;
    }
    // Windows Word 16.0.19127's MS Mincho and MS Gothic synthetic bold CJK advances:
    // The long original EMF/PDF sweeps at 9, 10.5, 12, 20 and 40pt retain
    // the full CJK cell plus 1/256 em. The former short-run 1/200 estimate
    // accumulates horizontal drift. Real Latin bold and half cells are separate.
    if matches!(
        family,
        "MS Mincho"
            | "ＭＳ 明朝"
            | "MS 明朝"
            | "ＭＳ明朝"
            | "MS Gothic"
            | "ＭＳ ゴシック"
            | "MS ゴシック"
            | "ＭＳゴシック"
    ) && size_pt.is_finite()
        && size_pt > 0.0
    {
        f64::from(size_pt) * 96.0 / 72.0 / 256.0
    } else {
        0.0
    }
}

const MAC_SYNTHETIC_BOLD_EM: f64 = 0.02;

/// Extra advance, in px, that Word for Mac gives a glyph it emboldens itself:
/// 1/50 em for a bold run in a face without a bold style (Yu Mincho, MS
/// Mincho, MS Gothic, SimSun, Yu Gothic Light, Century and Nova Mono, which Word
/// for Mac has without one, and Arial Unicode MS, whose bold 12pt kanji Word for
/// Mac 16.118 sets at 12.24pt).
/// Word for Mac 16.113 sets bold 10.5pt `第1条（目的）` in either face at a
/// 10.71pt pitch and the 16pt title at 16.32pt. Windows CJK uses the
/// separate, smaller observed advance above; half cells retain their own policy.
#[inline]
pub fn word_synthetic_bold_extra_advance_px(font_descriptor: &str) -> f64 {
    if word_layout_platform() != WordLayoutPlatform::Mac {
        return 0.0;
    }
    if !synthetic_bold_descriptor_needs_style_scan(font_descriptor) {
        return 0.0;
    }
    let bold = font_descriptor
        .split_whitespace()
        .take_while(|token| !token.ends_with("pt"))
        .any(|token| token == "bold" || token == "700");
    if !bold {
        return 0.0;
    }
    let Some((size_pt, family)) = split_font_descriptor(font_descriptor) else {
        return 0.0;
    };
    let family = family
        .trim()
        .trim_matches(|ch| ch == '\'' || ch == '"')
        .trim();
    let synthesized = matches!(
        family,
        "游明朝"
            | "Yu Mincho"
            | "YuMincho"
            | "ＭＳ 明朝"
            | "MS 明朝"
            | "MS Mincho"
            | "ＭＳ明朝"
            | "ＭＳ Ｐ明朝"
            | "MS P明朝"
            | "ＭＳＰ明朝"
            | "MS PMincho"
            | "Mincho"
            | "ＭＳ ゴシック"
            | "MS ゴシック"
            | "MS Gothic"
            | "ＭＳゴシック"
            | "ＭＳ Ｐゴシック"
            | "MS P Gothic"
            | "ＭＳＰゴシック"
            | "MS PGothic"
            | "Century"
            | "Arial Unicode MS"
            | "ArialUnicodeMS"
            | "游ゴシック Light"
            | "Yu Gothic Light"
            | "YuGothic-Light"
            | "SimSun"
            | "宋体"
            | "Nova Mono"
    );
    if synthesized {
        f64::from(size_pt) * 96.0 / 72.0 * MAC_SYNTHETIC_BOLD_EM
    } else {
        0.0
    }
}

/// Word gives a line set in an East Asian font 1.3 times the font's own
/// ascent+descent, splitting the extra 30% evenly above and below the glyphs
/// and rounding each half to whole font units
/// ([`word_east_asian_font_half_leading_units`]).
/// Measured on Word for Mac 16.113 print output with no document grid, 10.5,
/// 12 and 20pt: MS Mincho/MS Gothic (1.0 em box) → 1.298×, Yu Mincho/Yu Gothic
/// (1.102 em box) → 1.434×, while Times New Roman and Century lines keep their
/// own 1.15×/1.20× box. MS Mincho at 10.5pt is where this meets the older
/// `12pt × 1.1375 = 13.65pt` FE floor, which therefore stays as a floor.
pub const WORD_EAST_ASIAN_FONT_LINE_BOX_MULTIPLIER: f32 = 1.3;

/// The `hhea` ascent, descent and units per em of the East Asian faces Word
/// ships.
///
/// Word's line box depends on the requested face, not on whichever local
/// face or metric-compatible stand-in ends up drawing it, so these are kept as
/// shared layout input instead of being measured from the host. Values come
/// from the fonts bundled with Word for Mac (`yumin.ttf`, `YuGoth*.ttc`,
/// `msmincho.ttc`, `msgothic.ttc`).
pub fn word_east_asian_font_vertical_units(family: &str) -> Option<(f32, f32, f32)> {
    let family = family
        .trim()
        .trim_matches(|ch| ch == '\'' || ch == '"')
        .trim();
    let family = metric_family_for_platform(family);
    match family {
        // Captured Windows Word Malgun Gothic: OS/2/hhea 2229/-495,
        // 2048 units per em. Keep Mac's independently measured policy.
        "Malgun Gothic" if word_layout_platform() == WordLayoutPlatform::Windows => {
            Some((2229.0, 495.0, 2048.0))
        }
        // Source-matched Arial Unicode MS subsets in the unchanged Word Mac
        // rich-paste-cr and unicode-segmentation PDFs: hhea 2189/-555,
        // 2048 units/em, no line gap; also present in the macOS font.
        "Arial Unicode MS" | "ArialUnicodeMS"
            if word_layout_platform() == WordLayoutPlatform::Mac =>
        {
            Some((2189.0, 555.0, 2048.0))
        }
        // Windows Word uses OS/2 usWinAscent/Descent, matching the hhea
        // box in the Noto Sans JP subset embedded by Word for Mac.
        // Both faces in each Windows BIZ UD collection use these hhea and
        // OS/2 extents, including the proportional versions.
        "BIZ UDGothic" | "BIZ UDゴシック"
        | "BIZ UDPGothic" | "BIZ UDPゴシック"
        | "BIZ UDMincho Medium" | "BIZ UD明朝 Medium"
        | "BIZ UDPMincho Medium" | "BIZ UDP明朝 Medium"
        | "BIZ UDMincho" | "BIZ UD明朝"
        | "BIZ UDPMincho" | "BIZ UDP明朝"
            if word_layout_platform()==WordLayoutPlatform::Windows => Some((1802.0,246.0,2048.0)),
        "Noto Sans JP" | "NotoSansJP" => Some((1160.0, 288.0, 1000.0)),
        // Both captured Word installations substitute MS Mincho for this
        // missing face. Its 12pt lines are 15.6pt apart.
        "Noto Sans CJK JP" => Some((220.0, 36.0, 256.0)),
        // macOS Hiragino Kaku Gothic ProN and Pro, W3 and W6: hhea 880/-120,
        // 1000 units/em in every weight. Word's East Asian box excludes the
        // face's 500-unit Latin line gap.
        "ヒラギノ角ゴ ProN W3"
        | "Hiragino Kaku Gothic ProN W3"
        | "Hiragino Kaku Gothic ProN"
        | "ヒラギノ角ゴ ProN W6"
        | "Hiragino Kaku Gothic ProN W6"
        | "Hiragino Kaku Gothic Pro W3"
        | "ヒラギノ角ゴ Pro W6"
        | "Hiragino Kaku Gothic Pro W6"
            if word_layout_platform() == WordLayoutPlatform::Mac =>
        {
            Some((880.0, 120.0, 1000.0))
        }
        // macOS Hiragino Mincho ProN W3 and W6 have the same hhea box as
        // Kaku Gothic. Word excludes the Latin line gap here too.
        "ヒラギノ明朝 ProN"
        | "ヒラギノ明朝 ProN W3"
        | "ヒラギノ明朝 ProN W6"
        | "Hiragino Mincho ProN"
        | "Hiragino Mincho ProN W3"
        | "Hiragino Mincho ProN W6"
            if word_layout_platform() == WordLayoutPlatform::Mac =>
        {
            Some((880.0, 120.0, 1000.0))
        }
        // The embedded hhea boxes and line advances agree on both platforms.
        "メイリオ" | "Meiryo" => Some((2171.0, 901.0, 2048.0)),
        "Meiryo UI" => Some((2171.0, 430.0, 2048.0)),
        "Microsoft YaHei" | "微软雅黑" => Some((2167.0, 536.0, 2048.0)),
        "Microsoft YaHei UI" if word_layout_platform() == WordLayoutPlatform::Windows => {
            Some((2080.0, 521.0, 2048.0))
        }
        "Osaka" if word_layout_platform() == WordLayoutPlatform::Mac => Some((256.0, 64.0, 256.0)),
        "Gungsuh" => Some((879.0, 145.0, 1024.0)),
        // SimSun's 36-unit line gap is left out, like Yu Mincho's.
        "宋体" | "SimSun" | "HG丸ｺﾞｼｯｸM-PRO" | "HGMaruGothicMPRO" => {
            Some((220.0, 36.0, 256.0))
        }
        "ｺﾞｼｯｸ" if word_layout_platform() == WordLayoutPlatform::Windows => {
            Some((220.0, 36.0, 256.0))
        }
        "新宋体" | "NSimSun" | "HGP明朝E" | "HGPMinchoE"
        | "HGP創英角ｺﾞｼｯｸUB" | "HGPSoeiKakugothicUB"
            if word_layout_platform() == WordLayoutPlatform::Mac =>
        {
            Some((220.0, 36.0, 256.0))
        }
        // Windows Word 16.0.19127 sizes the Yu faces by their OS/2 usWin box:
        // 10.5/12/20pt Yu Mincho probes, with and without useFELayout, give
        // 1.673em single spacing and 1.188em ascent, and Yu Gothic lines at
        // 9/10/10.5/11/12/20pt have the baseline and pitch of theirs.
        _ if word_layout_platform() == WordLayoutPlatform::Windows
            && word_yu_win_units(family).is_some() =>
        {
            word_yu_win_units(family)
        }
        "游明朝"
        | "Yu Mincho"
        | "YuMincho"
        | "游明朝 Light"
        | "Yu Mincho Light"
        | "游明朝 Demibold"
        | "Yu Mincho Demibold"
        | "游ゴシック"
        | "Yu Gothic"
        | "YuGothic"
        | "游ゴシック Light"
        | "Yu Gothic Light"
        | "游ゴシック Medium"
        | "Yu Gothic Medium" => Some((1802.0, 455.0, 2048.0)),
        "ＭＳ 明朝"
        | "MS 明朝"
        | "MS Mincho"
        | "ＭＳ明朝"
        | "ＭＳ Ｐ明朝"
        | "MS P明朝"
        | "ＭＳＰ明朝"
        | "MS PMincho"
        // Word for Mac 16.113 sets `w:eastAsia="Mincho"` in MS Mincho
        // (`trust-beneficiary-sale-keep-next`).
        | "Mincho"
        | "ＭＳ ゴシック"
        | "MS ゴシック"
        | "MS Gothic"
        | "ＭＳゴシック"
        | "ＭＳ Ｐゴシック"
        | "MS P Gothic"
        | "ＭＳＰゴシック"
        | "MS PGothic" => Some((220.0, 36.0, 256.0)),
        _ => None,
    }
}

/// Word's single line height, in points, for East Asian text drawn with
/// `font_descriptor` (a CSS font shorthand such as `bold 10.50pt '游明朝', …`).
/// `None` when the requested face is not one Word's metrics are known for.
pub fn word_east_asian_font_line_height_pt(font_descriptor: &str) -> Option<f32> {
    let (size_pt, family) = split_font_descriptor(font_descriptor)?;
    let (ascent, descent, units_per_em) = word_east_asian_font_vertical_units(family)?;
    let half_leading = word_east_asian_font_half_leading_units(ascent, descent);
    Some(size_pt * (ascent + descent + 2.0 * half_leading) / units_per_em)
}

/// The leading Word adds above, and again below, an East Asian face's
/// glyphs: 15% of its ascent+descent, rounded to whole font units. Word for
/// Mac 16.113 advances 30 single-spaced lines of MS Mincho by 1.29688em
/// (332/256: 38 units each side) at every size from 9 to 16pt, and of Yu
/// Mincho/Yu Gothic by 1.43311em (2935/2048: 339 units).
fn word_east_asian_font_half_leading_units(ascent: f32, descent: f32) -> f32 {
    ((ascent + descent) * (WORD_EAST_ASIAN_FONT_LINE_BOX_MULTIPLIER - 1.0) / 2.0).round()
}

/// The ascent and descent, in px, of Word's line box for a glyph drawn with
/// `font_descriptor`: the face's own ascent and descent, each widened by half
/// of the extra 30% (see [`WORD_EAST_ASIAN_FONT_LINE_BOX_MULTIPLIER`]). Word
/// for Mac puts a 10.5pt Yu Mincho baseline 10.97pt below the line top, and
/// an MS Mincho one 10.6pt below. `None` for faces without known metrics.
pub fn word_east_asian_font_vertical_metrics_px(font_descriptor: &str) -> Option<(f64, f64)> {
    let (size_pt, family) = split_font_descriptor(font_descriptor)?;
    let (ascent, descent, units_per_em) = word_east_asian_font_vertical_units(family)?;
    let half_leading = word_east_asian_font_half_leading_units(ascent, descent);
    let size_px = f64::from(size_pt) * 96.0 / 72.0 / f64::from(units_per_em);
    Some((
        f64::from(ascent + half_leading) * size_px,
        f64::from(descent + half_leading) * size_px,
    ))
}

/// A list label contributes above the baseline; the body's descent remains.
/// Meiryo's source-matched Mac contract subsets supply hhea 2171/-901 at
/// 2048 units/em. Windows Meiryo has the same hhea and OS/2 usWin box;
/// its Word EMF label also raises the first body baseline. Keep this label
/// observation separate from body line sizing.
pub fn word_numbering_font_ascent_px(font_descriptor: &str) -> Option<f64> {
    let (size_pt, family) = split_font_descriptor(font_descriptor)?;
    if matches!(family.trim_matches(['\'', '"']), "Meiryo" | "メイリオ") {
        let half_leading = word_east_asian_font_half_leading_units(2171.0, 901.0);
        return Some(f64::from(size_pt) * 96.0 / 72.0 * f64::from(2171.0 + half_leading) / 2048.0);
    }
    word_font_vertical_metrics_px(font_descriptor).map(|(ascent, _)| ascent)
}

/// Combine a first-line label with body metrics without importing its descent.
pub fn line_font_box_with_numbering_ascent(
    body: (f64, f64),
    label_ascent: Option<f64>,
) -> (f64, f64) {
    label_ascent
        .filter(|ascent| ascent.is_finite() && *ascent >= 0.0)
        .map_or(body, |ascent| (body.0.max(ascent), body.1))
}

/// Whether a paragraph's lines take Word's East Asian font line box: the
/// paragraph has auto single spacing, no document grid it snaps to, and Word
/// sizes East Asian lines from their faces ([`word_sizes_east_asian_lines_from_faces`]).
pub fn word_east_asian_font_line_box_applies(
    spacing: Option<&Spacing>,
    snap_to_grid: bool,
    document_uses_east_asian_layout: bool,
) -> bool {
    word_sizes_east_asian_lines_from_faces(document_uses_east_asian_layout)
        && !snap_to_grid
        && !spacing_sets_line_height(spacing)
}

/// Whether Word sizes lines of East Asian text from the face's own 1.3× line
/// box ([`WORD_EAST_ASIAN_FONT_LINE_BOX_MULTIPLIER`]).
///
/// Word for Mac 16.113 always does: with `w:useFELayout` removed (and
/// compatibility mode 15) an 11pt MS Mincho line is still 14.24pt, and
/// `yokohama_page6` (10.5pt MS Mincho, no `useFELayout`) prints 13.65pt
/// lines. Windows Word 16.0.19127 also uses the known face's box without
/// `w:useFELayout` (controlled Arial/TNR/MS Mincho/Yu Mincho probes).
pub fn word_sizes_east_asian_lines_from_faces(_document_uses_east_asian_layout: bool) -> bool {
    // Word for Windows 16.0.19127 uses the same known-face path even without
    // useFELayout: Arial, Times New Roman, MS Mincho and Yu Mincho probes
    // at 10.5/12/20pt keep their first baseline and single-line advances.
    true
}

/// The single line height, in em, Word gives a line set in a Latin face it
/// ships: the face's `hhea` ascent + descent + line gap, which Word for Mac
/// 16.113 prints for single, 1.15 and 1.5 auto spacing at 11 and 12pt
/// (Calibri 13.44pt at 11pt, Cambria 12.88pt, Arial and Times New Roman
/// 12.64pt, Century 13.2pt). Word for Windows reads the same height from
/// `usWin*` plus the external leading for these faces. Aptos uses its hhea
/// box on both platforms: Windows Word 16.0.19127.20936 originals at 12/20pt
/// preserve the 1923-unit first baseline and 2500-unit single-line pitch.
///
/// Like [`word_east_asian_font_vertical_units`], this depends on the
/// requested face, not on the host's stand-in for it.
pub fn word_latin_font_line_height_em(family: &str) -> Option<f32> {
    let (ascent, descent) = word_latin_font_vertical_units(family, None)?;
    Some((ascent + descent) / 2048.0)
}

/// A normal space in a known Latin face is a single word-spacing opportunity
/// in Windows justification. A preceding CJK fallback glyph does not turn it
/// into an additional ideographic opportunity. Balanced half-em spaces are
/// handled separately by the caller. Unknown faces retain the existing policy.
pub fn word_windows_justification_space_is_latin(font_descriptor: &str) -> bool {
    if word_layout_platform() != WordLayoutPlatform::Windows {
        return false;
    }
    let Some((_, family)) = split_font_descriptor(font_descriptor) else {
        return false;
    };
    let family = family.trim().trim_matches(['\'', '"']);
    // Original Century/Bookman mixed lines retain the boundary before a
    // following space. This policy is independent of their known line boxes.
    if matches!(
        windows_metric_family(family),
        "Century" | "Bookman Old Style"
    ) {
        return false;
    }
    word_latin_font_vertical_units(family, Some(font_descriptor)).is_some()
}

/// The ascent (`hhea` ascender + line gap) and descent, in 2048-unit em, of
/// the Latin faces in [`word_latin_font_line_height_em`]. Word sets the line
/// gap above the glyphs: the first baseline of a Times New Roman page is
/// 1912/2048 em below the top margin, not 1825/2048.
fn word_latin_font_vertical_units(
    family: &str,
    font_descriptor: Option<&str>,
) -> Option<(f32, f32)> {
    let family = family
        .trim()
        .trim_matches(|ch| ch == '\'' || ch == '"')
        .trim();
    match family {
        "Calibri" | "Calibri Light" => Some((1950.0, 550.0)),
        "Cambria" => Some((1946.0, 455.0)),
        "Cambria Math" if word_layout_platform() == WordLayoutPlatform::Mac => {
            Some((1946.0, 455.0))
        }
        "Arial" => Some((1854.0 + external_leading(67.0), 434.0)),
        // Word 16.0.19127 uses Arial for Latin text when Arial Unicode MS
        // is missing. Japanese text resolves separately to MS Mincho.
        "Arial Unicode MS" if word_layout_platform() == WordLayoutPlatform::Windows => {
            Some((1854.0 + external_leading(67.0), 434.0))
        }
        // Word for Mac includes Geeza Pro's 300 units of hhea leading in
        // the ascent. Normalize the 2212-unit em to the table's 2048 units.
        "Geeza Pro" if word_layout_platform() == WordLayoutPlatform::Mac => {
            Some((2280.0 * 2048.0 / 2212.0, 732.0 * 2048.0 / 2212.0))
        }
        // Word for Mac puts the hhea leading above these Indic faces.
        // Kohinoor uses a 1000-unit em.
        "Kohinoor Devanagari" | "Kohinoor Bangla" | "Kohinoor Telugu"
            if word_layout_platform() == WordLayoutPlatform::Mac =>
        {
            Some((1150.0 * 2048.0 / 1000.0, 350.0 * 2048.0 / 1000.0))
        }
        "Kohinoor Gujarati" if word_layout_platform() == WordLayoutPlatform::Mac => {
            Some((1050.0 * 2048.0 / 1000.0, 450.0 * 2048.0 / 1000.0))
        }
        "Devanagari Sangam MN" if word_layout_platform() == WordLayoutPlatform::Mac => {
            Some((2180.0, 874.0))
        }
        // Original Windows Devanagari probes select Nirmala UI 1.46.
        // Its embedded hhea and OS/2 Win metrics agree at 2210/514.
        "Devanagari Sangam MN" if word_layout_platform() == WordLayoutPlatform::Windows => {
            Some((2210.0, 514.0))
        }
        "Tamil Sangam MN" if word_layout_platform() == WordLayoutPlatform::Mac => {
            Some((1340.0, 717.0))
        }
        "Kannada Sangam MN" if word_layout_platform() == WordLayoutPlatform::Mac => {
            Some((2687.0, 646.0))
        }
        "Malayalam Sangam MN" if word_layout_platform() == WordLayoutPlatform::Mac => {
            Some((1904.0, 768.0))
        }
        "Gurmukhi Sangam MN" if word_layout_platform() == WordLayoutPlatform::Mac => {
            Some((2045.0, 613.0))
        }
        // Oriya Sangam MN has a 1747-unit em.
        "Oriya Sangam MN" if word_layout_platform() == WordLayoutPlatform::Mac => {
            Some((2009.0 * 2048.0 / 1747.0, 611.0 * 2048.0 / 1747.0))
        }
        // Retained Windows Word Thai probes requested in Thonburi select
        // Leelawadee UI. Its original embedded program has identical hhea
        // and OS/2 Win boxes: 2210/514 at 2048 units per em. Keep Mac's
        // separately observed Angsana substitution unchanged.
        "Thonburi" if word_layout_platform() == WordLayoutPlatform::Windows => {
            Some((2210.0, 514.0))
        }
        // Word substitutes Times New Roman when Liberation Serif is absent.
        "Times New Roman" | "Liberation Serif" => Some((1825.0 + external_leading(87.0), 443.0)),
        // Century's Windows usWinDescent is 442, one unit less than
        // the hhea descent. The extra unit belongs above the baseline.
        "Century" if word_layout_platform() == WordLayoutPlatform::Windows => Some((2020.0, 442.0)),
        "Century" => Some((2019.0, 443.0)),
        // All four original Windows Word Bookman XPS faces retain this hhea
        // box. Keep Mac's existing host-measured line metrics unchanged.
        "Bookman Old Style" if word_layout_platform() == WordLayoutPlatform::Windows => {
            // Its usWin box is 1831/473 with 100 units of external leading.
            Some((1829.0 + external_leading(100.0), 475.0))
        }
        // Unchanged Word Mac Noto PDF: hhea 2189/-600, no gap, 2048 upem.
        "Noto Sans" => Some((2189.0, 600.0)),
        // Word for Mac uses the Angsana New hhea line box for both
        // Angsana New and Thai text requested in Thonburi.
        "Angsana New" | "Thonburi" if word_layout_platform() == WordLayoutPlatform::Mac => {
            let style = font_descriptor.map_or((false, false), font_descriptor_style);
            let (ascent, descent) = match style {
                (false, false) => (3854.0, 1679.0),
                (true, false) => (3949.0, 1724.0),
                (false, true) => (3854.0, 1636.0),
                (true, true) => (4066.0, 1725.0),
            };
            Some((ascent / 2.0, descent / 2.0))
        }
        "Ayuthaya" if word_layout_platform() == WordLayoutPlatform::Mac => {
            Some((2241.0 * 2048.0 / 2100.0, 674.0 * 2048.0 / 2100.0))
        }
        "Sukhumvit Set" if word_layout_platform() == WordLayoutPlatform::Mac => {
            Some((1113.0 * 2048.0 / 1000.0, 474.0 * 2048.0 / 1000.0))
        }
        "Krungthep" if word_layout_platform() == WordLayoutPlatform::Mac => {
            Some((2587.0 * 2048.0 / 2560.0, 672.0 * 2048.0 / 2560.0))
        }
        "Silom" if word_layout_platform() == WordLayoutPlatform::Mac => {
            Some((959.0 * 2048.0 / 1000.0, 316.0 * 2048.0 / 1000.0))
        }
        "Tahoma" => Some((2049.0, 423.0)),
        "Verdana" => Some((2059.0, 430.0)),
        // Both Word 16.118 for Mac and 16.0.19127 for Windows use these
        // hhea metrics. Lato has a 2000-unit em, including paragraph marks.
        "Lato" => Some((1974.0 * 2048.0 / 2000.0, 426.0 * 2048.0 / 2000.0)),
        "Nova Mono" => Some((2215.0, 639.0)),
        // Windows Word's Segoe UI and Segoe UI Symbol use identical
        // hhea and usWin boxes. A single bullet can set an entire row's pitch.
        "Segoe UI" if word_layout_platform() == WordLayoutPlatform::Windows => {
            Some((2210.0, 514.0))
        }
        "Segoe UI Symbol" => Some((2210.0, 514.0)),
        "Arial Black" => Some((2254.0, 634.0)),
        // Word for Mac uses hhea; Windows Word 16.0.19127.20936 uses
        // Courier New 6.95's identical usWin box (1705/615, 2048 upem).
        // Both give an 11.895pt single-line pitch at 10.5pt, rather than
        // the generic 1.3em fallback. Keep the existing Mac metrics exact.
        "Courier New" | "'Courier New'" => Some((1705.0, 615.0)),
        "Aptos" | "Aptos Display" => Some((1923.0, 577.0)),
        // Word for Mac 16.118 sizes lines in these from hhea, in all four styles.
        "Georgia" if word_layout_platform() == WordLayoutPlatform::Mac => Some((1878.0, 449.0)),
        "Trebuchet MS" if word_layout_platform() == WordLayoutPlatform::Mac => {
            Some((1923.0, 455.0))
        }
        // Word for Mac 16.118 adds 0.2em above Helvetica's hhea box (0.77/0.23em).
        "Helvetica" if word_layout_platform() == WordLayoutPlatform::Mac => {
            Some((0.97 * 2048.0, 0.23 * 2048.0))
        }
        // Word for Mac 16.118 sets these in Times New Roman and Courier New.
        "Times" if word_layout_platform() == WordLayoutPlatform::Mac => {
            word_latin_font_vertical_units("Times New Roman", font_descriptor)
        }
        "Courier" if word_layout_platform() == WordLayoutPlatform::Mac => {
            word_latin_font_vertical_units("Courier New", font_descriptor)
        }
        _ if word_layout_platform() == WordLayoutPlatform::Windows => {
            // Word resolves family names without ASCII case sensitivity.
            // Keep exact names on the existing fast path and leave Mac's
            // established family policies unchanged.
            [
                "Calibri",
                "Calibri Light",
                "Cambria",
                "Arial",
                "Times New Roman",
                "Century",
                "Tahoma",
                "Bookman Old Style",
                "Verdana",
                "Courier New",
                "Aptos",
                "Aptos Display",
            ]
            .into_iter()
            .find(|known| family.eq_ignore_ascii_case(known))
            .and_then(|known| word_latin_font_vertical_units(known, font_descriptor))
        }
        _ => {
            let (bold, italic) = font_descriptor.map_or((false, false), font_descriptor_style);
            crate::font_resolver::host_face_line_box(family, bold, italic)
                .map(|face| (face.ascent * 2048.0, face.descent * 2048.0))
        }
    }
}

/// Whether Word's line box for text set in `family` is known.
pub(crate) fn word_font_family_is_known(family: &str) -> bool {
    word_east_asian_font_vertical_units(family).is_some()
        || word_latin_font_vertical_units(family, None).is_some()
}

/// The ascent and descent, in px, of Word's line box for a glyph drawn with
/// `font_descriptor`: an East Asian face's
/// ([`word_east_asian_font_vertical_metrics_px`]) or a Latin face's
/// ([`word_latin_font_vertical_units`]). `None` for faces without known
/// metrics, which keep the drawing face's.
pub fn word_font_vertical_metrics_px(font_descriptor: &str) -> Option<(f64, f64)> {
    if let Some(metrics) = word_east_asian_font_vertical_metrics_px(font_descriptor) {
        return Some(metrics);
    }
    let (size_pt, family) = split_font_descriptor(font_descriptor)?;
    let (ascent, descent) = word_latin_font_vertical_units(family, Some(font_descriptor))?;
    let size_px = f64::from(size_pt) * 96.0 / 72.0 / 2048.0;
    Some((f64::from(ascent) * size_px, f64::from(descent) * size_px))
}

/// [`word_font_vertical_metrics_px`] of a run with a character scale of
/// `text_scale` percent (`w:w`), see [`word_mac_scaled_extent_pt`].
pub fn word_scaled_font_vertical_metrics_px(
    font_descriptor: &str,
    text_scale: Option<f32>,
) -> Option<(f64, f64)> {
    word_mac_scaled_extent_pt(font_descriptor, text_scale)
        .map(|(ascent, descent)| (ascent * 96.0 / 72.0, descent * 96.0 / 72.0))
        .or_else(|| word_font_vertical_metrics_px(font_descriptor))
}

/// The ascent and descent, in points, that differ for scaled text: Word for
/// Mac 16.118 gives it the face's OS/2 usWin box instead of its `hhea` one.
/// 10pt Yu Mincho lines are 14.33pt apart at 100% and 16.73pt at 85% or 99%.
fn word_mac_scaled_extent_pt(font_descriptor: &str, text_scale: Option<f32>) -> Option<(f64, f64)> {
    if word_layout_platform() != WordLayoutPlatform::Mac
        || text_scale.is_none_or(|scale| scale == 100.0)
    {
        return None;
    }
    let (size_pt, family) = split_font_descriptor(font_descriptor)?;
    let (ascent, descent, units_per_em) = word_yu_win_units(family)?;
    let half_leading = word_east_asian_font_half_leading_units(ascent, descent);
    let size = f64::from(size_pt) / f64::from(units_per_em);
    Some((
        f64::from(ascent + half_leading) * size,
        f64::from(descent + half_leading) * size,
    ))
}

/// The OS/2 usWin ascent and descent and the units per em of the Yu faces.
fn word_yu_win_units(family: &str) -> Option<(f32, f32, f32)> {
    let family = metric_family_for_platform(family.trim().trim_matches(['\'', '"']).trim());
    match family {
        "游明朝" | "Yu Mincho" | "YuMincho" | "游明朝 Light" | "Yu Mincho Light"
        | "游明朝 Demibold" | "Yu Mincho Demibold" => Some((2038.0, 598.0, 2048.0)),
        "游ゴシック" | "Yu Gothic" | "YuGothic" => Some((2017.0, 619.0, 2048.0)),
        "游ゴシック Light" | "Yu Gothic Light" | "YuGothic-Light" => {
            Some((2026.0, 610.0, 2048.0))
        }
        "游ゴシック Medium" | "Yu Gothic Medium" => Some((2028.0, 608.0, 2048.0)),
        _ => None,
    }
}

fn word_windows_alignment_font_units(family: &str) -> Option<(f64, f64, f64)> {
    let family = family.trim().trim_matches(['\'', '"']);
    // Windows ascent, descent, and external leading in 2048 font units.
    Some(match family.to_ascii_lowercase().as_str() {
        "arial" => (1854.0, 434.0, external_leading(67.0)),
        "calibri" | "calibri light" => (1950.0, 550.0, 0.0),
        "cambria" => (1946.0, 455.0, 0.0),
        "times new roman" => (1825.0, 443.0, external_leading(87.0)),
        _ => return None,
    })
}

/// The Windows font box and its external leading used on a flexible line.
pub fn word_windows_flexible_alignment_font_box_px(
    font_descriptor: &str,
) -> Option<(f64, f64, f64)> {
    let (size_pt, family) = split_font_descriptor(font_descriptor)?;
    let (ascent, descent, leading) = word_windows_alignment_font_units(family)?;
    let scale = f64::from(size_pt) * 96.0 / 72.0 / 2048.0;
    Some((ascent * scale, descent * scale, leading * scale))
}

/// The Windows font box used to place aligned text on its printer grid.
pub fn word_windows_exact_alignment_font_box_px(font_descriptor: &str) -> Option<(f64, f64)> {
    let (size_pt, family) = split_font_descriptor(font_descriptor)?;
    let (ascent, descent, _) = word_windows_alignment_font_units(family)?;
    let em_dots = (f64::from(size_pt) * 600.0 / 72.0).round();
    let device_units = em_dots / 2048.0;
    let px_per_dot = 96.0 / 600.0;
    Some((
        (ascent * device_units).floor() * px_per_dot,
        descent * device_units * px_per_dot,
    ))
}

/// The top offset and thickness of a Windows Word note separator rule.
/// Word 16.0.19127.20936 uses the requested face's OS/2 strikeout position
/// and size, relative to its normal line baseline. These are font-table
/// units, not fitted coordinates from any particular document.
pub fn word_windows_note_rule_metrics_px(font_descriptor: &str) -> Option<(f64, f64)> {
    if word_layout_platform() != WordLayoutPlatform::Windows {
        return None;
    }
    let (size_pt, family) = split_font_descriptor(font_descriptor)?;
    let family = family.trim().trim_matches(['\'', '"']).to_ascii_lowercase();
    let (units, position, thickness) = match family.as_str() {
        "arial" | "century" => (2048.0, 530.0, 102.0),
        "yu mincho" | "yumincho" | "游明朝" | "yu mincho light" | "游明朝 light"
        | "yu mincho demibold" | "游明朝 demibold" => (2048.0, 858.0, 94.0),
        "ms mincho" | "ms pmincho" | "ms 明朝" | "ms p明朝" | "ＭＳ 明朝" | "ＭＳ明朝"
        | "ＭＳ Ｐ明朝" | "ＭＳＰ明朝" | "ｍｓ 明朝" | "ｍｓ明朝" | "ｍｓ ｐ明朝"
        | "ｍｓｐ明朝" => (256.0, 66.0, 13.0),
        _ => return None,
    };
    let (ascent, _) = word_font_vertical_metrics_px(font_descriptor)?;
    let scale = f64::from(size_pt) * 96.0 / 72.0 / units;
    Some((ascent - position * scale, thickness * scale))
}
/// Regular Latin faces whose legacy Windows control wrapping is captured.
/// This eligibility does not select a line box; control metrics stay separate.
pub(crate) fn word_windows_latin_control_font(font_descriptor: &str) -> bool {
    if word_layout_platform() != WordLayoutPlatform::Windows {
        return false;
    }
    let Some((size_pt, family)) = split_font_descriptor(font_descriptor) else {
        return false;
    };
    let family = family.trim_matches(['\'', '"']).trim();
    let (bold, italic) = font_descriptor_style(font_descriptor);
    !bold
        && !italic
        && size_pt.is_finite()
        && size_pt > 0.0
        && [
            "Arial",
            "ArialMT",
            "Verdana",
            "Courier New",
            "CourierNewPSMT",
        ]
        .iter()
        .any(|known| family.eq_ignore_ascii_case(known))
}

/// The retained 8-page Windows Verdana/Courier source gives isolated ZWNJ
/// a 2400/2048-em line box on the same 600dpi physical font grid.
pub(crate) fn word_windows_zwnj_line_height_px(font_descriptor: &str) -> Option<f64> {
    if !word_windows_latin_control_font(font_descriptor) {
        return None;
    }
    let (size_pt, family) = split_font_descriptor(font_descriptor)?;
    let family = family.trim_matches(['\'', '"']).trim();
    if !["Verdana", "Courier New", "CourierNewPSMT"]
        .iter()
        .any(|known| family.eq_ignore_ascii_case(known))
    {
        return None;
    }
    let device_em = (f64::from(size_pt) * 600.0 / 72.0).round();
    (device_em > 0.0).then_some(device_em * 96.0 / 600.0 * 2400.0 / 2048.0)
}

/// Arial ZWJ-only line height measured from the versioned Windows Word control
/// fixture. Keep its nonprinting line box independent of Mac's control metrics.
pub(crate) fn word_windows_join_control_line_height_px(font_descriptor: &str) -> Option<f64> {
    if word_layout_platform() != WordLayoutPlatform::Windows {
        return None;
    }
    let (size_pt, family) = split_font_descriptor(font_descriptor)?;
    let family = family.trim_matches(['\'', '"']).trim();
    let (bold, italic) = font_descriptor_style(font_descriptor);
    if bold
        || italic
        || !(family.eq_ignore_ascii_case("Arial") || family.eq_ignore_ascii_case("ArialMT"))
        || !size_pt.is_finite()
        || size_pt <= 0.0
    {
        return None;
    }
    // The retained Word PDF realizes 10.5pt Arial as 10.56pt on its
    // 600dpi font grid. The invisible line box uses that same physical em;
    // using the nominal em accumulates vertical drift across soft lines.
    let device_em = (f64::from(size_pt) * 600.0 / 72.0).round();
    (device_em > 0.0).then_some(device_em * 96.0 / 600.0 * 1.2)
}

pub(crate) fn word_mac_join_control_line_height_px(
    font_descriptor: &str,
    control: &str,
) -> Option<f64> {
    let (size_pt, family) = split_font_descriptor(font_descriptor)?;
    let family = family.trim_matches(['\'', '"']).trim();
    let units = match (control, family) {
        // Word uses the Arial line box for an isolated Geeza Pro zero-width space.
        ("\u{200b}", "Geeza Pro") => {
            let (ascent, descent) = word_latin_font_vertical_units("Arial", None)?;
            ascent + descent
        }
        // These ZWJ lines use the same effective box as Calibri.
        ("\u{200d}", "Arial" | "Calibri" | "Cambria" | "Times New Roman") => {
            let (ascent, descent) = word_latin_font_vertical_units("Calibri", None)?;
            ascent + descent
        }
        // Measured from the baseline advance across an isolated ZWNJ line.
        ("\u{200c}", "Verdana") => 2365.0,
        ("\u{200c}", "Courier New") => 2400.0,
        _ => return None,
    };
    Some(f64::from(size_pt) * 96.0 / 72.0 * f64::from(units) / 2048.0)
}

/// The font box Word for Mac gives an emoji cluster, in px: the face that
/// draws it is Apple Color Emoji (hhea 800/-250, 800 units/em) whatever the
/// run names, so its line is taller than the run's own face makes it
/// (`toc-caption-edge-cases`: a 10.5pt Arial caption with 🧭 is 2.1pt taller
/// at 1.15 lines). `None` off Mac and for other clusters.
#[inline]
pub fn word_mac_emoji_vertical_metrics_px(
    grapheme: &str,
    font_descriptor: &str,
) -> Option<(f64, f64)> {
    if word_layout_platform() != WordLayoutPlatform::Mac || !is_emoji_presentation_cluster(grapheme)
    {
        return None;
    }
    let (size_pt, _) = split_font_descriptor(font_descriptor)?;
    let em = f64::from(size_pt) * 96.0 / 72.0;
    Some((em, em * 250.0 / 800.0))
}

/// The advance Word for Mac gives an emoji cluster, in px: one em of the
/// run's size, Apple Color Emoji's 800-unit advance, where the host measures
/// its own emoji face wider (`toc-caption-edge-cases`: 🧭 at 10.5pt advances
/// 10.5pt). `None` off Mac and for other clusters.
#[inline]
pub fn word_mac_emoji_advance_px(grapheme: &str, font_descriptor: &str) -> Option<f64> {
    if word_layout_platform() != WordLayoutPlatform::Mac || !is_emoji_presentation_cluster(grapheme)
    {
        return None;
    }
    emoji_advance_px(font_descriptor)
}

// In the high ANSI slot Word resolves the geometric symbols missing
// from Calibri and Aptos to Courier New (1229 design units at 2048 upem).
// An explicit East Asia hint selects a different slot before this lookup.
#[inline]
pub(crate) fn word_windows_courier_symbol_advance_px(
    grapheme: &str,
    high_ansi_descriptor: &str,
) -> Option<f64> {
    if !matches!(grapheme, "■" | "▲" | "▼" | "◘" | "◙") {
        return None;
    }
    let (size, family) = split_font_descriptor(high_ansi_descriptor)?;
    matches!(family.trim_matches(['\'', '"']), "Calibri" | "Aptos")
        .then(|| f64::from(size) * 96.0 / 72.0 * 1229.0 / 2048.0)
}

/// Word for Mac 16.118 and Windows 16.0.19127.20936 use Cambria Math
/// (2459/2048 em) for circled numbers missing from the high-ANSI face.
/// On Windows, Arial Unicode MS was unavailable and Aptos supplied ①..⑩.
/// An East Asian font hint selects the Japanese face before this lookup.
#[inline]
pub(crate) fn word_circled_number_advance_px(
    grapheme: &str,
    high_ansi_descriptor: &str,
    platform: WordLayoutPlatform,
) -> Option<f64> {
    // Exactly one circled number U+2460..U+2473 in UTF-8.
    if !matches!(grapheme.as_bytes(), [0xe2, 0x91, 0xa0..=0xb3]) {
        return None;
    }
    let (size, family) = split_font_descriptor(high_ansi_descriptor)?;
    let family = family.trim_matches(['\'', '"']);
    (matches!(family, "Century" | "Times New Roman" | "Arial")
        || platform == WordLayoutPlatform::Windows
            && (matches!(
                family,
                "Arial Unicode MS" | "Segoe UI" | "Garamond" | "Verdana" | "Georgia"
            ) || (family == "Aptos" && grapheme.as_bytes()[2] >= 0xaa)))
        .then(|| f64::from(size) * 96.0 / 72.0 * 2459.0 / 2048.0)
}

/// These advances are independent of the host's substitute font.
#[inline]
pub(crate) fn word_substitute_advance_px(
    font_descriptor: &str,
    grapheme: &str,
    high_ansi_descriptor: &str,
    mac_paragraph: bool,
) -> Option<f64> {
    let mac = word_layout_platform() == WordLayoutPlatform::Mac;
    if mac {
        if let Some(width) = ms_pgothic_advance_px(font_descriptor, grapheme) {
            return Some(width);
        }
        if is_emoji_presentation_cluster(grapheme) {
            return emoji_advance_px(font_descriptor);
        }
        if let Some(width) = word_mac_angsana_advance_px(font_descriptor, grapheme) {
            return Some(width);
        }
    } else if grapheme == "　" {
        let (size, family) = split_font_descriptor(font_descriptor)?;
        let em = windows_ideographic_space_em(family.trim_matches(['\'', '"']))?;
        return (size.is_finite() && size > 0.0).then_some(f64::from(size) * 96.0 / 72.0 * em);
    }
    // Word measures this symbol in the authored high-ANSI Cambria Math
    // face even when the paragraph classifies it as East Asian.
    if mac_paragraph && grapheme == "△" {
        return word_observed_unicode_advance_px(high_ansi_descriptor, grapheme);
    }
    None
}

/// Word's Angsana New advances, in the font's 4096-unit em. Browsers may
/// fall back to a system Thai face when Angsana New is available only to Office.
fn word_mac_angsana_advance_px(font_descriptor: &str, grapheme: &str) -> Option<f64> {
    const THAI_ADVANCES: [u16; 96] = [
        0, 1622, 1630, 1860, 1630, 1638, 1982, 1290, 1454, 1753, 1659, 1802, 2073, 2138, 1720,
        1741, 1548, 2146, 2134, 2187, 1638, 1642, 1618, 1843, 1556, 1884, 1843, 1843, 1602, 1602,
        1901, 1901, 1696, 1720, 1405, 1401, 1618, 1618, 1700, 1450, 1597, 1806, 1802, 1913, 1864,
        1614, 1520, 1638, 1466, 0, 1167, 1167, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1803, 688, 1544,
        1401, 1253, 1409, 1196, 1741, 0, 0, 0, 0, 0, 0, 0, 0, 1753, 1647, 1655, 2327, 2089, 2097,
        2163, 1749, 2195, 2056, 1671, 1929, 3342, 0, 0, 0, 0,
    ];
    const BOLD_THAI_ADVANCES: [u16; 96] = [
        0, 1569, 1700, 1855, 1655, 1716, 2044, 1327, 1556, 1745, 1651, 1925, 2159, 2232, 1819,
        1839, 1581, 2154, 2298, 2224, 1683, 1712, 1630, 1831, 1569, 1884, 1810, 1819, 1696, 1696,
        2023, 2023, 1774, 1782, 1516, 1430, 1585, 1569, 1790, 1475, 1708, 1810, 1720, 1892, 2327,
        1569, 1532, 1802, 1434, 0, 1163, 1163, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1803, 713, 1458,
        1028, 950, 1192, 1229, 1384, 0, 0, 0, 0, 0, 0, 0, 0, 1462, 1556, 1466, 2167, 2040, 2032,
        2081, 1458, 2109, 2060, 1589, 2011, 3363, 0, 0, 0, 0,
    ];
    let first = grapheme.chars().next()?;
    if !matches!(first, ' ' | '\u{0e00}'..='\u{0e5f}') {
        return None;
    }
    let (size, family) = split_font_descriptor(font_descriptor)?;
    let family = family.trim_matches(['\'', '"']);
    if !family.eq_ignore_ascii_case("Angsana New") && !family.eq_ignore_ascii_case("Thonburi") {
        return None;
    }
    let (bold, italic) = font_descriptor_style(font_descriptor);
    let advance = if grapheme == " " {
        // The Word trace for Thonburi has Cambria's 451/2048 space advance.
        // Express it in the 4096-unit em used for the Thai glyphs below.
        if family.eq_ignore_ascii_case("Thonburi") {
            902
        } else {
            676
        }
    } else {
        let mut total = 0;
        for ch in grapheme.chars() {
            if !matches!(ch, '\u{0e01}'..='\u{0e3a}' | '\u{0e3f}'..='\u{0e5b}') {
                return None;
            }
            let index = ch as usize - 0x0e00;
            let units = match (bold, italic, ch) {
                (false, true, '\u{0e16}') => 1614,
                (false, true, '\u{0e1d}') => 1597,
                (false, true, '\u{0e33}') => 1188,
                (false, true, '\u{0e3f}') => 1802,
                (true, true, '\u{0e10}') => 1487,
                (true, true, '\u{0e1f}') => 2003,
                (true, true, '\u{0e3f}') => 1835,
                (true, _, _) => BOLD_THAI_ADVANCES[index],
                (false, _, _) => THAI_ADVANCES[index],
            };
            total += u32::from(units);
        }
        total
    };
    Some(f64::from(advance) * f64::from(size) * 96.0 / (72.0 * 4096.0))
}

fn emoji_advance_px(font_descriptor: &str) -> Option<f64> {
    let (size_pt, _) = split_font_descriptor(font_descriptor)?;
    Some(f64::from(size_pt) * 96.0 / 72.0)
}

/// A grapheme drawn as a colour emoji: one with a pictograph from the
/// supplementary emoji blocks, or an emoji variation selector.
fn is_emoji_presentation_cluster(grapheme: &str) -> bool {
    grapheme
        .chars()
        .any(|ch| matches!(ch as u32, 0x1F000..=0x1FAFF) || ch == '\u{FE0F}')
}

/// The em square in CSS pixels, independent of a glyph's horizontal advance.
pub fn font_em_px(font_descriptor: &str) -> Option<f64> {
    let (size_pt, _) = split_font_descriptor(font_descriptor)?;
    let em = f64::from(size_pt) * 96.0 / 72.0;
    (em.is_finite() && em > 0.0).then_some(em)
}

/// Glyph ascent/descent without the paragraph leading used by horizontal lines.
/// Upright vertical glyphs occupy an em cell; its baseline uses the face's hhea.
pub fn word_vertical_glyph_metrics_px(font_descriptor: &str) -> Option<(f64, f64)> {
    let (size_pt, family) = split_font_descriptor(font_descriptor)?;
    if let Some((ascent, descent, units)) = word_east_asian_font_vertical_units(family) {
        let scale = f64::from(size_pt) * 96.0 / 72.0 / f64::from(units);
        return Some((f64::from(ascent) * scale, f64::from(descent) * scale));
    }
    word_font_vertical_metrics_px(font_descriptor)
}

/// The Windows Word vertical track has extra leading compared with its
/// horizontal single-spaced line, across the measured Arial sizes.
pub fn windows_turned_cell_pitch(line_height: f64) -> f64 {
    line_height * 1.0275
}

/// Windows Word's turned table columns include leading across the vertical
/// writing axis. These face-specific em ratios are stable across point sizes.
pub(crate) fn windows_word_turned_cell_pitch_px(font_descriptor: &str) -> Option<f64> {
    let (_, family) = split_font_descriptor(font_descriptor)?;
    let family = metric_family_for_platform(family.trim_matches(['\'', '"']));
    let ratio = match family {
        "Arial" | "Times New Roman" => 2420.0 / 2048.0,
        "Aptos" | "Aptos Display" | "Calibri" => 2564.0 / 2048.0,
        "MS Mincho" => 344.0 / 256.0,
        "Yu Gothic" => 3510.0 / 2048.0,
        _ => return None,
    };
    Some(font_em_px(font_descriptor)? * ratio)
}

/// [`word_latin_font_line_height_em`] for a CSS font shorthand, in points.
pub fn word_latin_font_line_height_pt(font_descriptor: &str) -> Option<f32> {
    let (size_pt, family) = split_font_descriptor(font_descriptor)?;
    let (ascent, descent) = word_latin_font_vertical_units(family, Some(font_descriptor))?;
    Some(size_pt * ((ascent + descent) / 2048.0))
}

/// The ascent and descent, in points, Word gives text set in
/// `font_descriptor`'s face: a Latin face's ([`word_latin_font_vertical_units`])
/// or, when `east_asian_faces_size_lines`, an East Asian face's 1.3× box
/// ([`word_east_asian_font_vertical_metrics_px`]) even when it sets Latin
/// text: Word for Mac 16.113 advances `Abc` set in 10.5pt MS Mincho 13.6138pt
/// a line, like `あいう`.
pub fn word_face_vertical_extent_pt(
    font_descriptor: &str,
    east_asian_faces_size_lines: bool,
) -> Option<(f32, f32)> {
    let east_asian = east_asian_faces_size_lines
        .then(|| word_east_asian_font_vertical_metrics_px(font_descriptor))
        .flatten();
    let (ascent_px, descent_px) = match east_asian {
        Some(metrics) => metrics,
        None => {
            let (size_pt, family) = split_font_descriptor(font_descriptor)?;
            let (ascent, descent) = word_latin_font_vertical_units(family, Some(font_descriptor))?;
            let size_px = f64::from(size_pt) * 96.0 / 72.0 / 2048.0;
            (f64::from(ascent) * size_px, f64::from(descent) * size_px)
        }
    };
    Some(((ascent_px * 0.75) as f32, (descent_px * 0.75) as f32))
}

/// Word's single line for text set in `font_descriptor`'s face
/// ([`word_face_vertical_extent_pt`]), in points.
pub fn word_face_line_height_pt(
    font_descriptor: &str,
    east_asian_faces_size_lines: bool,
) -> Option<f32> {
    let (ascent, descent) =
        word_face_vertical_extent_pt(font_descriptor, east_asian_faces_size_lines)?;
    Some(ascent + descent)
}

/// How far a character border (`w:bdr`) pushes the line out above and below
/// the run's text, in points: its width plus its `w:space`. Word for Mac
/// 16.113 grows a 7pt Century line from 8.42pt by 1pt (0.5pt border), 3pt
/// (1.5pt border) and 7pt (0.5pt border, 3pt space), and lowers its baseline
/// by the same amount per side.
pub fn word_run_border_extent_pt(properties: Option<&RunProperties>) -> f32 {
    properties
        .and_then(|properties| properties.border.as_ref())
        .filter(|border| border.is_visible())
        .map_or(0.0, |border| {
            border.size_eighths.unwrap_or(0) as f32 / 8.0 + border.space.unwrap_or(0) as f32
        })
}

/// How far below the baseline, in px, the underline of `kind` (`w:u@w:val`)
/// that jade draws under `font_px` text reaches: the rule's centre sits 0.15em
/// down and its weight is 0.05em (at least 1px, doubled for the heavy kinds);
/// `double` adds a second rule a gap below, the wavy kinds swing by their
/// amplitude. Mirrors the editor's `stroke_underline_with_kind`.
pub fn underline_depth_px(font_px: f64, kind: Option<&str>) -> f64 {
    let kind = kind.unwrap_or("single");
    if kind == "none" || !font_px.is_finite() || font_px <= 0.0 {
        return 0.0;
    }
    let base = (font_px * 0.05).max(1.0);
    let heavy = matches!(
        kind,
        "thick"
            | "dottedHeavy"
            | "dashedHeavy"
            | "dashLongHeavy"
            | "dashDotHeavy"
            | "dashDotDotHeavy"
            | "wavyHeavy"
    );
    let weight = if heavy { base * 2.0 } else { base };
    let centre = font_px * 0.15;
    let amplitude = (font_px * 0.10).clamp(1.0, 3.0);
    match kind {
        "double" => centre + weight + base * 2.0 + weight / 2.0,
        "wave" | "wavyHeavy" => centre + amplitude + weight / 2.0,
        "wavyDouble" => centre + weight * 2.5 + amplitude + weight / 2.0,
        _ => centre + weight / 2.0,
    }
}

/// `w:compat/w:spaceForUL` (ECMA-376 Part 1 §17.15.3.46): how far below the
/// baseline, in points, an underlined run's East Asian text needs its line to
/// reach so the underline ([`underline_depth_px`]) stays inside it; 0 for a
/// run that is not underlined. `font_descriptor` is the run's East Asian
/// descriptor, which carries its size.
///
/// The underline usually fits in the descent Word already gives East Asian
/// faces (MS Mincho's line box reaches 0.29em below the baseline, Yu
/// Mincho's 0.39em, a single rule 0.175em), so only deep kinds such as
/// `double` (0.33em) make the line taller — `yokohama_page1`'s single
/// underlines keep Word's 13.5pt pitch.
pub fn word_space_for_underline_depth_pt(
    properties: Option<&RunProperties>,
    font_descriptor: &str,
) -> f32 {
    let Some(properties) = properties else {
        return 0.0;
    };
    if properties.underline != Some(true) {
        return 0.0;
    }
    let Some((size_pt, _)) = split_font_descriptor(font_descriptor) else {
        return 0.0;
    };
    let font_px = f64::from(size_pt) * 96.0 / 72.0;
    (underline_depth_px(font_px, properties.underline_kind.as_deref()) * 72.0 / 96.0) as f32
}

/// How far a paragraph border edge (`w:pBdr`) pushes the text after it away,
/// in points: its `w:space` plus its width. Word for Mac 16.113 sets a 10pt
/// Calibri paragraph with a 1pt top border 4pt from it 5pt lower, and the one
/// after a 1pt bottom border 6pt from it 7pt lower.
pub fn word_paragraph_border_extent_pt(edge: Option<&BorderEdge>) -> f32 {
    if let Some(edge) = edge.filter(|edge| edge.is_visible()) {
        word_paragraph_border_width_pt(edge) + edge.space.unwrap_or(0) as f32
    } else {
        word_paragraph_invisible_border_padding_pt(edge)
    }
}

/// Windows Word keeps the padding of a horizontal paragraph edge marked none.
pub fn word_paragraph_invisible_border_padding_pt(edge: Option<&BorderEdge>) -> f32 {
    edge.filter(|edge| {
        edge.val.as_deref() == Some("none") && word_layout_platform() == WordLayoutPlatform::Windows
    })
    .and_then(|edge| edge.space)
    .unwrap_or(0) as f32
}

/// Painted width of a paragraph border, excluding its spacing.
pub fn word_paragraph_border_width_pt(edge: &BorderEdge) -> f32 {
    if word_layout_platform() != WordLayoutPlatform::Windows {
        return edge.size_eighths.unwrap_or(0) as f32 / 8.0;
    }
    let Some(size) = edge.size_eighths else {
        return 0.0;
    };
    let rule = size.max(2) as f32 / 8.0;
    match edge.val.as_deref() {
        None | Some("single") => rule,
        Some(value) => crate::border_styles::BorderLineStyle::parse(value).map_or(rule, |style| {
            word_windows_paragraph_border_band_pt(style, rule)
        }),
    }
}

/// How thick Word for Windows 16.0.19127 draws a paragraph border of authored
/// width `rule` (pt), measured for every style at `w:sz` 2 to 48. The thin
/// rules and gaps of the small- and large-gap families have fixed widths; the
/// other families repeat the authored one.
fn word_windows_paragraph_border_band_pt(
    style: crate::border_styles::BorderLineStyle,
    rule: f32,
) -> f32 {
    use crate::border_styles::BorderLineStyle::*;
    match style {
        Single | Thick | Dashed | DashSmallGap | Dotted | DotDash | DotDotDash | Outset | Inset => {
            rule
        }
        Double | ThinThickThinMediumGap => 3.0 * rule,
        Triple => 5.0 * rule,
        ThinThickMediumGap | ThickThinMediumGap => 2.0 * rule,
        ThinThickSmallGap | ThickThinSmallGap => rule + 1.5,
        ThinThickThinSmallGap => rule + 3.0,
        ThinThickLargeGap | ThickThinLargeGap => rule + 2.25,
        ThinThickThinLargeGap => 2.0 * rule + 3.0,
        // The edges of the 3-D styles double from 3pt on (3.75pt at 2.25pt,
        // 6pt at 3pt).
        ThreeDEmboss | ThreeDEngrave if rule < 3.0 => rule + 1.5,
        ThreeDEmboss | ThreeDEngrave => rule + 3.0,
        DashDotStroked => 3.0,
        // Only the 1.5pt wave is drawn heavier.
        Wave if rule == 1.5 => 3.75,
        Wave => 3.0,
        DoubleWave => 5.25,
    }
}

/// How far a `w:between` border pushes apart two paragraphs that share a
/// border box ([`word_paragraphs_share_border_box`]), in points: its width plus
/// its `w:space` on both sides. Word for Mac 16.113 leaves 5pt for a 1pt
/// border 2pt away, 9pt for one 4pt away and 3pt for a 3pt one 0pt away.
pub fn word_paragraph_between_border_extent_pt(edge: Option<&BorderEdge>) -> f32 {
    if let Some(edge) = edge.filter(|edge| edge.is_visible()) {
        word_paragraph_border_width_pt(edge) + 2.0 * edge.space.unwrap_or(0) as f32
    } else {
        2.0 * word_paragraph_invisible_border_padding_pt(edge)
    }
}

fn word_windows_paragraph_border_edges_match(
    upper: Option<&BorderEdge>,
    lower: Option<&BorderEdge>,
    preserve_nil: bool,
) -> bool {
    let participates = |edge: &&BorderEdge| {
        edge.is_visible() || (preserve_nil && edge.val.as_deref() == Some("nil"))
    };
    match (upper.filter(participates), lower.filter(participates)) {
        (None, None) => true,
        (Some(upper), Some(lower)) => {
            let BorderEdge {
                val,
                size_eighths,
                space,
                color,
                theme_color,
            } = upper;
            val == &lower.val
                && size_eighths == &lower.size_eighths
                && space.unwrap_or_default() == lower.space.unwrap_or_default()
                && color == &lower.color
                && theme_color == &lower.theme_color
        }
        _ => false,
    }
}

/// Whether Word draws two adjacent paragraphs in one border box: both have
/// matching borders, side indents, and hanging indents. Word for Windows
/// treats omitted edge spacing as zero and keeps outer `nil` edges distinct
/// from omitted edges. A positive first-line indent stays inside the box.
/// The upper paragraph then
/// leaves out its bottom border and the lower one its top border, with the
/// `w:between` border, if any, between them. Word for Mac 16.113 sets the
/// second of two boxed paragraphs at the plain pitch, and one indented by
/// 0.5in in a box of its own.
pub fn word_paragraphs_share_border_box(
    upper: Option<&ParagraphProperties>,
    lower: Option<&ParagraphProperties>,
) -> bool {
    let (Some(upper), Some(lower)) = (upper, lower) else {
        return false;
    };
    let (Some(borders), Some(lower_borders)) = (upper.borders.as_ref(), lower.borders.as_ref())
    else {
        return false;
    };
    // Defaults that turn every border off reach every paragraph. They make no
    // box, and taking one for granted would tie the paragraphs to each other.
    if borders.leave_no_mark() && lower_borders.leave_no_mark() {
        return false;
    }
    let matching_borders = borders == lower_borders
        || (word_layout_platform() == WordLayoutPlatform::Windows
            && [
                (&borders.top, &lower_borders.top),
                (&borders.bottom, &lower_borders.bottom),
                (&borders.left, &lower_borders.left),
                (&borders.right, &lower_borders.right),
            ]
            .into_iter()
            .all(|(upper, lower)| {
                word_windows_paragraph_border_edges_match(upper.as_ref(), lower.as_ref(), true)
            })
            && word_windows_paragraph_border_edges_match(
                borders.between.as_ref(),
                lower_borders.between.as_ref(),
                false,
            ));
    if !matching_borders {
        return false;
    }
    let box_indents = |properties: &ParagraphProperties| {
        let indent = properties.indent.as_ref();
        (
            indent.and_then(|indent| indent.start.or(indent.left)),
            indent.and_then(|indent| indent.end.or(indent.right)),
            indent.and_then(|indent| indent.start_chars.or(indent.left_chars)),
            indent.and_then(|indent| indent.end_chars.or(indent.right_chars)),
            indent.and_then(|indent| indent.hanging).unwrap_or_default(),
            indent
                .and_then(|indent| indent.hanging_chars)
                .unwrap_or_default(),
        )
    };
    box_indents(upper) == box_indents(lower)
}

/// The ascent and descent, in points, Word gives a run: the largest of its
/// Latin slot face's ([`word_face_vertical_extent_pt`]) when it draws a visible
/// character outside the East Asian slot, and of its East Asian face's when it
/// draws one in it and `east_asian_faces_size_lines`
/// ([`word_sizes_east_asian_lines_from_faces`]), each pushed out by
/// `border_extent_pt` ([`word_run_border_extent_pt`]).
///
/// `Ok(None)` when the run draws nothing visible; `Err(())` when a face it
/// draws with has no known Word metrics, so the caller keeps its estimate.
#[allow(clippy::result_unit_err)]
pub fn word_run_vertical_extent_pt(
    slots: (bool, bool),
    font_descriptor_latin: &str,
    font_descriptor_east_asia: &str,
    east_asian_faces_size_lines: bool,
    border_extent_pt: f32,
) -> Result<Option<(f32, f32)>, ()> {
    WordRunFaces::new(
        font_descriptor_latin,
        font_descriptor_east_asia,
        east_asian_faces_size_lines,
    )
    .run_vertical_extent_pt(slots, border_extent_pt)
}

/// A run style's Latin and East Asian face metrics, as
/// [`word_run_vertical_extent_pt`] and [`word_east_asian_font_line_height_pt`]
/// read them, parsed from its font descriptors once so a renderer can keep
/// them per style instead of per run.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WordRunFaces {
    east_asian_faces_size_lines: bool,
    latin: Option<(f32, f32)>,
    east_asia: Option<(f32, f32)>,
    /// [`word_east_asian_font_line_height_pt`] of the East Asian face.
    pub east_asian_line_pt: Option<f32>,
}

impl WordRunFaces {
    pub fn new(
        font_descriptor_latin: &str,
        font_descriptor_east_asia: &str,
        east_asian_faces_size_lines: bool,
    ) -> Self {
        Self {
            east_asian_faces_size_lines,
            latin: word_face_vertical_extent_pt(font_descriptor_latin, east_asian_faces_size_lines),
            east_asia: east_asian_faces_size_lines
                .then(|| word_face_vertical_extent_pt(font_descriptor_east_asia, true))
                .flatten(),
            east_asian_line_pt: word_east_asian_font_line_height_pt(font_descriptor_east_asia),
        }
    }

    /// These faces in a run scaled to `text_scale` percent (`w:w`).
    pub fn with_text_scale(
        mut self,
        font_descriptor_latin: &str,
        font_descriptor_east_asia: &str,
        text_scale: Option<f32>,
    ) -> Self {
        if !self.east_asian_faces_size_lines {
            return self;
        }
        let scaled = |descriptor: &str| {
            word_mac_scaled_extent_pt(descriptor, text_scale)
                .map(|(ascent, descent)| (ascent as f32, descent as f32))
        };
        self.latin = scaled(font_descriptor_latin).or(self.latin);
        if let Some((ascent, descent)) = scaled(font_descriptor_east_asia) {
            self.east_asia = Some((ascent, descent));
            self.east_asian_line_pt = Some(ascent + descent);
        }
        self
    }

    /// [`word_face_line_height_pt`] of the Latin face these faces were built
    /// with: the same ascent + descent, without parsing the descriptor again.
    pub fn latin_line_height_pt(&self) -> Option<f32> {
        self.latin.map(|(ascent, descent)| ascent + descent)
    }

    /// [`word_run_vertical_extent_pt`] for a run drawing `slots` in these faces.
    #[allow(clippy::result_unit_err)]
    pub fn run_vertical_extent_pt(
        &self,
        (uses_latin, uses_east_asian): (bool, bool),
        border_extent_pt: f32,
    ) -> Result<Option<(f32, f32)>, ()> {
        let mut extent: Option<(f32, f32)> = None;
        let mut include = |metrics: Option<(f32, f32)>| -> Result<(), ()> {
            let (ascent, descent) = metrics.ok_or(())?;
            extent =
                Some(extent.map_or((ascent, descent), |(a, d)| (a.max(ascent), d.max(descent))));
            Ok(())
        };
        if uses_latin {
            include(self.latin)?;
        }
        if uses_east_asian {
            if !self.east_asian_faces_size_lines {
                return Err(());
            }
            include(self.east_asia)?;
        }
        Ok(extent.map(|(ascent, descent)| (ascent + border_extent_pt, descent + border_extent_pt)))
    }

    /// [`Self::run_vertical_extent_pt`] for a run whose East Asian text
    /// reserves `underline_depth_pt` below its baseline
    /// ([`word_space_for_underline_depth_pt`]).
    #[allow(clippy::result_unit_err)]
    pub fn run_vertical_extent_with_underline_pt(
        &self,
        slots: (bool, bool),
        border_extent_pt: f32,
        underline_depth_pt: f32,
    ) -> Result<Option<(f32, f32)>, ()> {
        let extent = self.run_vertical_extent_pt(slots, border_extent_pt)?;
        if !slots.1 || underline_depth_pt <= 0.0 {
            return Ok(extent);
        }
        Ok(extent
            .map(|(ascent, descent)| (ascent, descent.max(underline_depth_pt + border_extent_pt))))
    }
}

/// Word's single line for a paragraph's runs ([`word_run_vertical_extent_pt`]):
/// the largest ascent plus the largest descent, which need not come from the
/// same run. Word for Mac 16.113 sets 10.5pt MS Mincho `ああ` next to 7pt
/// Century digits with a 1.5pt border 2pt out 15.6pt tall: MS Mincho's
/// 10.58pt ascent over the digits' 5.01pt descent. `None` when any visible run
/// draws with a face Word's metrics are not known for.
pub fn word_tallest_single_line_height_pt(
    runs: impl IntoIterator<Item = Result<Option<(f32, f32)>, ()>>,
) -> Option<f32> {
    let mut extent: Option<(f32, f32)> = None;
    for run in runs {
        if let Some((ascent, descent)) = run.ok()? {
            extent =
                Some(extent.map_or((ascent, descent), |(a, d)| (a.max(ascent), d.max(descent))));
        }
    }
    extent.map(|(ascent, descent)| ascent + descent)
}

/// Whether a paragraph's font-sized lines can change its line height:
/// through the East Asian font line box (`word_font_line_box`, see
/// [`apply_word_east_asian_font_line_height`]) or a multiple of its tallest
/// face's single line (see [`apply_word_font_proportional_line_height`]).
/// Exact and grid-snapped lines outside the East Asian box need not
/// measure their runs' faces.
pub fn word_font_lines_affect_line_height(
    word_font_line_box: bool,
    spacing: Option<&Spacing>,
    snap_to_grid: bool,
) -> bool {
    word_font_line_box
        || (!snap_to_grid
            && (proportional_line_multiple(spacing).is_some()
                || word_minimum_line_height_pt(spacing).is_some()))
}

/// Word's line height for an auto-spaced line whose faces all have known
/// metrics: `line × single`, where `single_line_height_pt` is the tallest
/// run's single line ([`word_tallest_single_line_height_pt`]). Word for Mac
/// 16.113 advances 1.15, 1.5 and 2.0 multiples of every face's own single
/// line (Calibri 10.5pt at 2.0 → 25.64pt, MS Mincho 12pt at 1.5 → 23.35pt),
/// not of the font size, and puts the extra below the text. Minimum spacing
/// floors this font box at the authored value. Exact and grid-snapped lines,
/// and lines with an unknown face, keep `line_height_pt`.
pub fn apply_word_font_proportional_line_height(
    line_height_pt: f32,
    spacing: Option<&Spacing>,
    snap_to_grid: bool,
    single_line_height_pt: Option<f32>,
) -> f32 {
    let Some(single) = single_line_height_pt else {
        return line_height_pt;
    };
    if snap_to_grid {
        return line_height_pt;
    }
    if let Some(minimum) = word_minimum_line_height_pt(spacing) {
        return single.max(minimum).max(1.0);
    }
    let Some(multiple) = proportional_line_multiple(spacing) else {
        return line_height_pt;
    };
    (single * multiple).max(least_auto_line_pt())
}

/// Windows and Mac Word treat an exact height of zero as a minimum of zero.
#[inline]
pub fn word_line_rule(spacing: &Spacing) -> Option<&str> {
    match spacing.line_rule.as_deref() {
        Some("exact" | "exactly") if spacing.line == Some(0.0) => Some("atLeast"),
        rule => rule,
    }
}

/// Whether the paragraph's lines have an exact height.
pub fn word_line_spacing_is_exact(spacing: Option<&Spacing>) -> bool {
    matches!(spacing.and_then(word_line_rule), Some("exact" | "exactly"))
}

/// Both Windows and Mac collapse zero auto line spacing, including
/// when the implicit line rule is used. An exact or minimum zero is different.
pub fn word_lines_have_no_height(spacing: Option<&Spacing>) -> bool {
    word_auto_line_multiple(spacing) == Some(0.0)
}

/// Maintain a positive internal advance without imposing a one-point
/// floor. Word prints auto multiples as small as 1/240 of a single line.
fn least_auto_line_pt() -> f32 {
    0.001
}

/// The auto line multiple `spacing` asks for (1.0 when it sets none), or
/// `None` for exact and at-least line spacing.
/// The `w:line` multiple of an auto-spaced paragraph (1 without spacing);
/// `None` for exact and at-least spacing.
pub fn word_auto_line_multiple(spacing: Option<&Spacing>) -> Option<f64> {
    proportional_line_multiple(spacing).map(f64::from)
}

fn proportional_line_multiple(spacing: Option<&Spacing>) -> Option<f32> {
    let Some(spacing) = spacing else {
        return Some(1.0);
    };
    let Some(line) = spacing.line else {
        return Some(1.0);
    };
    match word_line_rule(spacing) {
        Some("auto") | None => Some(line.max(0.0)),
        _ => None,
    }
}

/// Both Word platforms size an unsnapped atLeast line from its fonts and only
/// then apply w:line as a lower bound. Windows Word 16.0.19127.20936 minimum/auto
/// controls independently retain the requested minimum and embedded font data.
/// This includes a zero minimum, which follows the unsnapped font pitch.
pub fn word_minimum_line_height_pt(spacing: Option<&Spacing>) -> Option<f32> {
    spacing
        .filter(|spacing| word_line_rule(spacing) == Some("atLeast"))
        .and_then(|spacing| spacing.line)
        .filter(|line| line.is_finite() && *line >= 0.0)
}

/// Word's line height, in points, for an empty paragraph whose mark is set in
/// `font_descriptor`'s Latin face, where its metrics are known
/// ([`word_latin_font_line_height_em`]). Word for Mac 16.113 sets the empty 10.5pt paragraph after the table of
/// `system-dev-contract.docx` 12.07pt tall, not on the 12.51pt East Asian
/// empty-paragraph floor ([`WORD_EAST_ASIAN_FE_EMPTY_PARAGRAPH_MIN_FONT_SIZE_PT`]).
pub fn word_empty_paragraph_line_height_pt(font_descriptor: &str) -> Option<f32> {
    word_latin_font_line_height_pt(font_descriptor)
}

/// Whether `text` has a visible character Word draws with the East Asian font
/// slot. Only such runs lend their East Asian face to the line height: a
/// Latin-only run in a document whose East Asian font is Yu Mincho keeps the
/// Latin box, and a run of ideographic spaces before 7pt digits does not raise
/// the line either ([`crate::line_wrap::wrapped_line_max_font_ascent`]).
pub fn text_uses_east_asian_font(text: &str) -> bool {
    let mut buffer = [0_u8; 4];
    text.chars().any(|ch| {
        !ch.is_ascii()
            && !ch.is_whitespace()
            && crate::line_wrap::classify_script(ch.encode_utf8(&mut buffer))
                == crate::line_wrap::ScriptCategory::EastAsia
    })
}

/// Spaces that use their own font's line box beside visible text.
/// No-break, thin and hair spaces do, even at the end of a line.
#[inline]
fn space_sizes_line(ch: char) -> bool {
    matches!(
        ch,
        '\u{a0}' | '\u{1680}' | '\u{2000}' | '\u{2001}' | '\u{2004}' | '\u{2006}'
            ..='\u{200a}' | '\u{202f}' | '\u{205f}'
    )
}

/// Blanks which contribute no height when the line also has visible text.
#[inline]
pub fn blank_text_sizes_no_line(text: &str, _platform: WordLayoutPlatform) -> bool {
    blank_line_text(text)
}

#[inline]
pub(crate) fn blank_line_text(text: &str) -> bool {
    text.chars().all(|ch| {
        if ch.is_ascii() {
            matches!(ch, ' ' | '\t'..='\r')
        } else {
            ch == '\u{200b}' || ch.is_whitespace() && !space_sizes_line(ch)
        }
    })
}

/// A live page counter is laid out with the face of the displayed digits. Its
/// value is only available at pagination time, so such a run can still have an
/// empty text buffer when computing line heights.
#[inline]
pub fn page_counter(run: &Run) -> bool {
    run.field
        .as_ref()
        .is_some_and(|field| field.kind.is_page_counter())
}

/// The characters of `run` that size its line: its own text, or the result a
/// field without any in its run shows. A page counter has none here
/// ([`page_counter`]), nor has an EQ field, whose parts have their own sizes.
#[inline]
pub fn line_sizing_text(run: &Run) -> &str {
    match run.field.as_ref() {
        Some(field) if run.text.is_empty() => field_line_sizing_text(run, field),
        _ => &run.text,
    }
}

fn field_line_sizing_text<'a>(
    run: &'a Run,
    field: &jade_docx_reader::document::RunField,
) -> &'a str {
    use jade_docx_reader::document::RunFieldKind;
    let kind = field.kind.base_kind();
    if kind.is_page_counter()
        || matches!(
            kind,
            RunFieldKind::NonDisplay { .. }
                | RunFieldKind::Ask { .. }
                | RunFieldKind::Set { .. }
                | RunFieldKind::EqDistributed { .. }
                | RunFieldKind::EqOverstrike { .. }
                | RunFieldKind::EqRuby { .. }
                | RunFieldKind::EqEnclosed { .. }
        )
    {
        return "";
    }
    run.cached_display_text()
}

/// Font slots used by a run, including neutral inline note rules. In East
/// Asian documents those rules use the East Asian face's line box, even
/// though they have no text glyphs; ordinary empty runs remain empty.
#[inline]
pub fn run_font_slots(run: &Run, east_asian_document: bool) -> (bool, bool) {
    if run.text.is_empty() && page_counter(run) {
        return (true, false);
    }
    let slots = cached_font_slots(line_sizing_text(run));
    let latin = slots.latin || slots.spacing;
    let east_asian = slots.east_asian;
    if run.note_separator.is_none() {
        return (latin, east_asian);
    }
    (
        latin || !east_asian_document,
        east_asian || east_asian_document,
    )
}

/// Which font slots the visible characters of `text` use, in one pass:
/// `(Latin, East Asian)`: a visible character outside or inside the East Asian
/// slot ([`text_uses_east_asian_font`]). Stops once both are found.
pub fn text_font_slots(text: &str) -> (bool, bool) {
    let slots = cached_font_slots(text);
    (slots.latin, slots.east_asian)
}

// Keep the font used for height separate from visible glyphs. Spaces
// with a line box use the Latin slot, including its high ANSI face.
#[derive(Clone, Copy)]
struct FontSlots {
    latin: bool,
    east_asian: bool,
    spacing: bool,
}

fn cached_font_slots(text: &str) -> FontSlots {
    // Repaints and tracked-change passes revisit the same run text. Cache the
    // pure classification by content, so edits cannot reuse stale slot flags.
    // Short strings are cheaper to classify directly; bound retained text.
    if !(16..=1024).contains(&text.len()) {
        return classify_font_slots(text);
    }
    thread_local! {
        static SLOTS: std::cell::RefCell<rustc_hash::FxHashMap<String, FontSlots>> = Default::default();
    }
    SLOTS.with(|slots| {
        let mut slots = slots.borrow_mut();
        if let Some(value) = slots.get(text) {
            return *value;
        }
        let value = classify_font_slots(text);
        if slots.len() >= 256 {
            slots.clear();
        }
        slots.insert(text.to_owned(), value);
        value
    })
}

#[cfg(test)]
fn text_font_slots_uncached(text: &str) -> (bool, bool) {
    let slots = classify_font_slots(text);
    (slots.latin, slots.east_asian)
}

fn classify_font_slots(text: &str) -> FontSlots {
    let mut spacing = false;
    let mut buffer = [0_u8; 4];
    let (mut latin, mut east_asian) = (false, false);
    for ch in text.chars() {
        match ch {
            '\u{3040}'..='\u{30ff}' | '\u{4e00}'..='\u{9fff}' => east_asian = true,
            // A zero-width break in a taller font cannot enlarge the
            // paragraph's single-line advance.
            '\u{200b}' | '\u{3000}' => continue,
            ch if ch.is_ascii() => {
                latin |= !ch.is_ascii_whitespace() && !ch.is_ascii_control();
            }
            ch => {
                if ch.is_whitespace() || ch.is_control() {
                    spacing |= space_sizes_line(ch);
                    continue;
                }
                if crate::line_wrap::classify_script(ch.encode_utf8(&mut buffer))
                    == crate::line_wrap::ScriptCategory::EastAsia
                {
                    east_asian = true;
                } else {
                    latin = true;
                }
            }
        }
        if latin && east_asian {
            break;
        }
    }
    FontSlots {
        latin,
        east_asian,
        spacing,
    }
}

/// Splits a CSS font shorthand into its point size and first family.
pub(crate) fn split_font_descriptor(font_descriptor: &str) -> Option<(f32, &str)> {
    // Metric lookups share a small set of descriptors, often alternating
    // between Latin and East Asian slots. Retain byte ranges, not borrowed
    // family strings, so the result always borrows from the caller's input.
    type Parsed = Option<(f32, usize, usize)>;
    thread_local! {
        static DESCRIPTORS: std::cell::RefCell<rustc_hash::FxHashMap<String, Parsed>> = Default::default();
    }
    if font_descriptor.len() > 1024 {
        return split_font_descriptor_uncached(font_descriptor);
    }
    DESCRIPTORS.with(|descriptors| {
        let mut descriptors = descriptors.borrow_mut();
        let parsed = if let Some(parsed) = descriptors.get(font_descriptor) {
            *parsed
        } else {
            let parsed = split_font_descriptor_uncached(font_descriptor).map(|(size, family)| {
                let start = family.as_ptr() as usize - font_descriptor.as_ptr() as usize;
                (size, start, family.len())
            });
            if descriptors.len() >= 128 {
                descriptors.clear();
            }
            descriptors.insert(font_descriptor.to_owned(), parsed);
            parsed
        };
        parsed.map(|(size, start, len)| (size, &font_descriptor[start..start + len]))
    })
}

fn split_font_descriptor_uncached(font_descriptor: &str) -> Option<(f32, &str)> {
    let mut rest = font_descriptor.trim_start();
    loop {
        let token_end = rest.find(char::is_whitespace)?;
        let token = &rest[..token_end];
        rest = rest[token_end..].trim_start();
        if let Some(size) = token.strip_suffix("pt") {
            let size_pt = size.parse::<f32>().ok()?;
            let family = rest.split(',').next()?.trim();
            return (!family.is_empty()).then_some((size_pt, family));
        }
    }
}

/// Whether glyphs set in a Word East Asian face take Word's line box
/// ascent/descent ([`word_east_asian_font_vertical_metrics_px`]): wherever
/// Word sizes the line from its fonts: auto single and multiple spacing, and
/// lines snapped to a document grid (they are then centred in the grid pitch,
/// see [`word_grid_line_centres_text`]). An 11pt Yu Mincho baseline sits the
/// same 11.4–11.6pt below the line top at single, 1.15 and 1.5 spacing.
pub fn word_east_asian_font_metrics_apply(
    spacing: Option<&Spacing>,
    document_uses_east_asian_layout: bool,
) -> bool {
    word_east_asian_font_metrics_apply_on_grid(spacing, document_uses_east_asian_layout, false)
}

/// [`word_east_asian_font_metrics_apply`] for a paragraph whose lines
/// `grid_centres_text` ([`word_grid_line_centres_text`]): an atLeast line
/// there is an auto grid line with room added above it, so its text sits in
/// Word's font box too.
pub fn word_east_asian_font_metrics_apply_on_grid(
    spacing: Option<&Spacing>,
    document_uses_east_asian_layout: bool,
    grid_centres_text: bool,
) -> bool {
    word_sizes_east_asian_lines_from_faces(document_uses_east_asian_layout)
        && (proportional_line_multiple(spacing).is_some()
            || word_minimum_line_height_pt(spacing).is_some()
            || (grid_centres_text
                && spacing.is_some_and(|spacing| word_line_rule(spacing) == Some("atLeast"))))
}

/// Whether Word centres a line's font line box in its grid pitch: lines
/// snapped to an active line grid. Word for Mac 16.113 puts a 10.5pt MS
/// Mincho baseline 12.83pt below the top of an 18pt grid line (half of
/// 18 − 13.61 plus its 10.58pt ascent), a Yu Mincho one 12.59pt, and 16pt text
/// that needs two grid lines 23.87pt below the top of the 36pt pair. Word for
/// Windows 16.0.19127 also centres the box and rounds tall lines up to whole
/// grid pitches (10.5/12/20pt Arial/TNR/MS Mincho/Yu Mincho probes).
pub fn word_grid_line_centres_text(snap_to_grid: bool, doc_grid: Option<&DocGrid>) -> bool {
    snap_to_grid && doc_grid_has_active_line_grid(doc_grid)
}

/// A character grid can set advances without setting line heights. This
/// includes cells when adjustLineHeightInTable is off and body paragraphs
/// with no line pitch (Mac 16.118 and Windows 16.0.19127).
pub fn grid_sets_line_height(snap_to_grid: bool, doc_grid: Option<&DocGrid>) -> bool {
    snap_to_grid
        && (!doc_grid_has_active_char_grid(doc_grid) || doc_grid_has_active_line_grid(doc_grid))
}

/// The line spacing of a font without a measured line box, as a share of its
/// size.
pub fn default_line_spacing_multiplier(
    uses_east_asian_layout: bool,
    doc_grid: Option<&DocGrid>,
) -> f32 {
    let on_grid = doc_grid_has_active_line_grid(doc_grid);
    if uses_east_asian_layout && !on_grid {
        WORD_EAST_ASIAN_FE_LINE_SPACING_MULTIPLIER
    } else {
        1.15
    }
}

/// Raises an auto single line height to Word's East Asian font line box when
/// `applies` ([`word_east_asian_font_line_box_applies`]).
pub fn apply_word_east_asian_font_line_height(
    line_height_pt: f32,
    applies: bool,
    east_asian_font_line_height_pt: Option<f32>,
) -> f32 {
    if !applies {
        return line_height_pt;
    }
    match east_asian_font_line_height_pt {
        Some(height) if height.is_finite() && height > line_height_pt => height,
        _ => line_height_pt,
    }
}

fn spacing_sets_line_height(spacing: Option<&Spacing>) -> bool {
    let Some(spacing) = spacing else {
        return false;
    };
    let Some(line) = spacing.line else {
        return false;
    };
    let single_auto =
        matches!(word_line_rule(spacing), Some("auto") | None) && (line - 1.0).abs() < 0.0001;
    !single_auto
}

/// Supply the pitch of an enabled section grid before applying the table
/// compatibility switch. A missing pitch in the file is a one-twip grid on
/// Windows. A pitch removed by doc_grid_for_table_cells stays disabled.
pub fn section_doc_grid(grid: &DocGrid) -> std::borrow::Cow<'_, DocGrid> {
    let mut resolved = std::borrow::Cow::Borrowed(grid);
    if word_layout_platform() == WordLayoutPlatform::Windows
        && grid.grid_type.as_deref().is_some_and(|kind| {
            ["lines", "linesAndChars", "snapToChars"]
                .iter()
                .any(|name| kind.eq_ignore_ascii_case(name))
        })
        && grid.line_pitch.is_none_or(|pt| pt < 0.05)
    {
        resolved.to_mut().line_pitch = Some(0.05);
    }
    resolved
}

pub fn doc_grid_has_active_line_grid(doc_grid: Option<&DocGrid>) -> bool {
    let Some(grid) = doc_grid else {
        return false;
    };
    if grid.line_pitch.is_none() {
        return false;
    }
    match grid.grid_type.as_deref() {
        // Word for Windows lays out the nonstandard "none" like "default".
        Some(kind) => !kind.eq_ignore_ascii_case("default") && kind != "none",
        // An omitted type saves grid dimensions without enabling a grid.
        // Even with charSpace and explicit snapToGrid, Windows Word keeps
        // the same line box as type="default".
        None => false,
    }
}

/// The pitch a `w:beforeLines`/`w:afterLines` unit measures, when the section
/// has an active line grid; see `text_extract::spacing_before_px_on_grid`. A
/// paragraph's own `w:snapToGrid` does not change it.
pub fn doc_grid_line_unit_pitch_pt(
    doc_grid: Option<&DocGrid>,
    section_content_height_pt: Option<f32>,
) -> Option<f32> {
    doc_grid_has_active_line_grid(doc_grid)
        .then(|| effective_doc_grid_line_pitch_pt(doc_grid, section_content_height_pt))
        .flatten()
}

/// When `w:linePitch` is present but tiny (e.g. `100` → 5pt), Word does not use that value as the
/// real line height; it derives pitch from the section body height and the page line grid. We
/// approximate with **body height / N** where **N** matches typical Japanese A4 body line counts.
///
/// IMPORTANT: `30.5` is still a heuristic derived from the bundled Noto Sans JP fixture and
/// Playwright parity checks. We should remove this fallback once we understand how Word derives the
/// effective section line grid for `w:docGrid w:linePitch="100"` style documents and can compute it
/// directly from parsed DOCX settings instead of tuning a constant.
const WORD_SNAP_LINES_PER_PAGE_DEFAULT: f32 = 30.5;

fn effective_doc_grid_line_pitch_pt(
    doc_grid: Option<&DocGrid>,
    section_content_height_pt: Option<f32>,
) -> Option<f32> {
    let raw_pitch = doc_grid.and_then(|g| g.line_pitch)?;
    // Windows drops the fraction of a 1/4096 point before multiplying
    // or accumulating the pitch. Even ordinary 14.6pt lines can cross
    // a printer-dot boundary after the third line if rounded later.
    if word_layout_platform() == WordLayoutPlatform::Windows
        && doc_grid.is_some_and(|g| g.grid_type.is_some())
        && raw_pitch.is_finite()
    {
        return Some(crate::windows_print::grid_pitch(raw_pitch));
    }
    // A large run consumes multiple authored grid pitches; it does not
    // replace a valid pitch with a body-height-derived estimate. Word for Mac
    // 16.118 sets 22pt Yu Mincho and 20pt Arial in two 18pt pitches.
    if raw_pitch.is_finite() && raw_pitch >= 8.0 {
        return Some(raw_pitch);
    }
    let body = section_content_height_pt?;
    if body <= 0.0 {
        return None;
    }
    let derived = body / WORD_SNAP_LINES_PER_PAGE_DEFAULT;
    Some(derived.max(raw_pitch))
}

pub fn doc_grid_has_active_char_grid(doc_grid: Option<&DocGrid>) -> bool {
    let Some(grid) = doc_grid else {
        return false;
    };
    match grid.grid_type.as_deref() {
        Some(kind) if kind.eq_ignore_ascii_case("linesAndChars") => grid.char_space.is_some(),
        Some(kind) if kind.eq_ignore_ascii_case("snapToChars") => true,
        _ => false,
    }
}

/// The section grid as it applies to paragraphs in table cells. ECMA-376
/// §17.15.3.1: unless `w:adjustLineHeightInTable` is set, the line grid pitch
/// is not added to lines in table cells, so the grid loses its line pitch
/// there. The character grid still sets cell text advances.
pub fn doc_grid_for_table_cells(
    doc_grid: Option<&DocGrid>,
    adjust_line_height_in_table: bool,
) -> Option<DocGrid> {
    let mut grid = doc_grid?.clone();
    if !adjust_line_height_in_table {
        grid.line_pitch = None;
    }
    Some(grid)
}

/// Character pitch Word uses to convert `w:*Chars` indents when an active
/// character grid applies to the paragraph: the paragraph font size widened by
/// the grid's extra character spacing (`w:docGrid/@w:charSpace`, stored in
/// points). The `indent-with-grid` Word trace records `w:firstLineChars="200"`
/// resolving to 40pt on a 12pt/8pt-spacing grid (字送り20PT).
///
/// Returns `None` when no char grid applies; the point twin recorded by Word
/// alongside the character value stays authoritative there.
pub fn char_grid_indent_char_width_pt(
    doc_grid: Option<&DocGrid>,
    snap_to_grid: bool,
    base_font_size: f32,
) -> Option<f64> {
    if !snap_to_grid || !doc_grid_has_active_char_grid(doc_grid) {
        return None;
    }
    let char_space = doc_grid.and_then(|grid| grid.char_space).unwrap_or(0.0);
    Some((base_font_size + char_space.max(0.0)) as f64)
}

pub fn resolve_effective_snap_to_grid(
    paragraph_snap_to_grid: Option<bool>,
    document_snap_to_grid_default: bool,
    doc_grid: Option<&DocGrid>,
) -> bool {
    if let Some(value) = paragraph_snap_to_grid {
        if value
            && word_layout_platform() == WordLayoutPlatform::Windows
            && !doc_grid_has_active_line_grid(doc_grid)
            && !doc_grid_has_active_char_grid(doc_grid)
        {
            // Explicit snap only opts into an enabled grid. A missing
            // grid must use the same font height for widow control as
            // for placement, just like an inactive grid with saved pitches.
            return false;
        }
        return value;
    }
    let section_grid_is_active =
        doc_grid_has_active_line_grid(doc_grid) || doc_grid_has_active_char_grid(doc_grid);
    if document_snap_to_grid_default {
        return section_grid_is_active;
    }
    section_grid_is_active
}

/// [`resolve_effective_snap_to_grid`] for the lines of a paragraph.
/// On both Word platforms an explicit zero minimum opts out of the
/// line grid. In Windows Word even a one-twip minimum restores the grid.
pub fn resolve_paragraph_snap_to_grid(
    properties: Option<&ParagraphProperties>,
    document_snap_to_grid_default: bool,
    doc_grid: Option<&DocGrid>,
) -> bool {
    let leaves_line_grid = !doc_grid_has_active_char_grid(doc_grid)
        && properties
            .and_then(|properties| properties.spacing.as_ref())
            .is_some_and(|spacing| {
                word_line_rule(spacing) == Some("atLeast") && spacing.line == Some(0.0)
                    || word_lines_have_no_height(Some(spacing))
            });
    !leaves_line_grid
        && resolve_effective_snap_to_grid(
            properties.and_then(|properties| properties.snap_to_grid),
            document_snap_to_grid_default,
            doc_grid,
        )
}

/// Resolves paragraph line height in points.
///
/// `section_content_height_pt` is the section body height in points (page height minus top and
/// bottom margins). It is used when `w:linePitch` is a placeholder and Word snaps to the
/// document grid so we can derive a credible line pitch from the body area.
pub fn resolve_line_height_points(
    base_font_size: f32,
    spacing: Option<&Spacing>,
    doc_grid: Option<&DocGrid>,
    snap_to_grid: bool,
    section_content_height_pt: Option<f32>,
    implicit_line_box_pt: Option<f32>,
) -> f32 {
    resolve_line_height_points_with_default_multiplier(
        base_font_size,
        spacing,
        doc_grid,
        snap_to_grid,
        section_content_height_pt,
        implicit_line_box_pt,
        WORD_DEFAULT_LINE_SPACING_MULTIPLIER,
    )
}

pub fn resolve_line_height_points_with_default_multiplier(
    base_font_size: f32,
    spacing: Option<&Spacing>,
    doc_grid: Option<&DocGrid>,
    snap_to_grid: bool,
    section_content_height_pt: Option<f32>,
    implicit_line_box_pt: Option<f32>,
    default_line_spacing_multiplier: f32,
) -> f32 {
    if word_lines_have_no_height(spacing) {
        return least_auto_line_pt();
    }
    // Word for Mac 16.114: under an active line grid an atLeast line is its
    // value or the auto grid line, whichever is taller, not rounded up to
    // whole grid steps.
    if word_layout_platform() == WordLayoutPlatform::Mac
        && snap_to_grid
        && doc_grid_has_active_line_grid(doc_grid)
    {
        if let Some(at_least) = spacing
            .filter(|value| word_line_rule(value) == Some("atLeast"))
            .and_then(|value| value.line)
        {
            let auto = resolve_line_height_points_with_default_multiplier(
                base_font_size,
                None,
                doc_grid,
                snap_to_grid,
                section_content_height_pt,
                implicit_line_box_pt,
                default_line_spacing_multiplier,
            );
            return auto.max(at_least);
        }
    }
    let mut line_height = base_font_size;
    let mut spacing_explicit = false;
    let single_auto_spacing = spacing.is_some_and(|value| {
        word_line_rule(value) == Some("auto")
            && value.line.is_some_and(|line| (line - 1.0).abs() < 0.0001)
    });

    if let Some(spacing) = spacing {
        if let Some(rule) = word_line_rule(spacing) {
            match rule {
                "atLeast" => {
                    if let Some(line) = spacing.line {
                        line_height = line_height.max(line);
                        spacing_explicit = true;
                    }
                }
                "exact" | "exactly" => {
                    if let Some(line) = spacing.line {
                        line_height = if word_layout_platform() == WordLayoutPlatform::Windows {
                            crate::windows_print::point_grid(line.max(0.001))
                        } else {
                            line.max(1.0)
                        };
                        spacing_explicit = true;
                    }
                }
                "auto" => {
                    if let Some(line) = spacing.line {
                        if !single_auto_spacing {
                            let candidate = base_font_size * line;
                            line_height = candidate.max(1.0);
                            spacing_explicit = true;
                        }
                    }
                }
                _ => {
                    if let Some(line) = spacing.line {
                        let candidate = base_font_size * line;
                        line_height = candidate.max(1.0);
                        spacing_explicit = true;
                    }
                }
            }
        } else if let Some(line) = spacing.line {
            let candidate = base_font_size * line;
            line_height = candidate.max(1.0);
            spacing_explicit = true;
        }
    }

    if !spacing_explicit {
        let implicit = (base_font_size * default_line_spacing_multiplier).max(base_font_size);
        line_height = line_height.max(implicit);
        if snap_to_grid {
            if let Some(line_box) =
                implicit_line_box_pt.filter(|value| value.is_finite() && *value > 0.0)
            {
                // Keep the active font's full line box as a floor only for grid-snapped documents.
                // Applying it to ordinary paragraphs over-expands legacy fixtures like yokohama_page6.
                line_height = line_height.max(line_box);
            }
        }
    }

    let exact_spacing = spacing
        .and_then(|value| word_line_rule(value))
        .is_some_and(|rule| matches!(rule, "exact" | "exactly"));
    if snap_to_grid && !exact_spacing {
        if let Some(pitch) = effective_doc_grid_line_pitch_pt(doc_grid, section_content_height_pt) {
            if pitch > 0.0 {
                // Word keeps document-grid line pitch as a floor for auto/atLeast paragraphs when
                // snap-to-grid applies to an active line grid.
                line_height = line_height.max(pitch);
                if word_layout_platform() == WordLayoutPlatform::Mac
                    && doc_grid_has_active_line_grid(doc_grid)
                {
                    // A font box taller than one grid step occupies the next
                    // whole step. Word's 14pt MS Mincho box is 18.15625pt, so
                    // an 18pt grid gives it 36pt, centred by the line geometry.
                    let multiple = proportional_line_multiple(spacing).unwrap_or(1.0);
                    let single = if spacing_explicit {
                        implicit_line_box_pt
                            .filter(|value| value.is_finite() && *value > 0.0)
                            .unwrap_or(base_font_size)
                    } else {
                        line_height
                    };
                    line_height =
                        word_grid_line_steps(f64::from(single / pitch), f64::from(multiple)) as f32
                            * pitch;
                }
            }
        }
    }

    line_height
}

#[cfg(test)]
mod monospace_tests;

#[cfg(test)]
mod tests {
    #[test]
    fn windows_tab_leader_pitch_matches_word_captures() {
        // Printer dots between leader glyphs in Word's print layout.
        let dots = |px: f64| (px / 0.16).round();
        for (size, natural_em, expected) in [
            (7.0, 0.25, 15.0),
            (9.0, 0.25, 19.0),
            (11.0, 0.25, 23.0),
            (12.0, 0.5, 50.0),
            (14.5, 0.25, 30.0),
            (22.0, 0.5, 92.0),
        ] {
            let descriptor = format!("{size}pt 'Times New Roman'");
            let natural = natural_em * size * 96.0 / 72.0;
            let advance =
                super::word_windows_measured_tab_leader_advance_px(&descriptor, ".", natural)
                    .unwrap();
            assert_eq!(dots(advance), expected, "{size}");
        }
        for (style, expected) in [("", 33), ("bold", 33), ("italic", 25), ("bold italic", 25)] {
            let descriptor = format!("{style} 12pt 'Times New Roman'");
            let advance =
                super::word_windows_tab_leader_advance_px(descriptor.trim(), "·").unwrap();
            assert_eq!(dots(advance), f64::from(expected), "{style}");
        }
        let hyphen = |descriptor: &str| {
            let natural = 11.0 * 96.0 / 72.0 * 682.0 / 2048.0;
            dots(
                super::word_windows_measured_tab_leader_advance_px(descriptor, "-", natural)
                    .unwrap(),
            )
        };
        assert_eq!(hyphen("11pt 'Times New Roman'"), 30.0);
        assert_eq!(hyphen("bold 11pt 'Times New Roman'"), 31.0);
        // `w:w` scales whole dots; `w:spacing` adds its own rounded advance.
        for (base, scale, spacing_pt, expected) in [
            (25.0, 1.5, 0.0, 38.0),
            (33.0, 0.8, 0.0, 26.0),
            (33.0, 1.5, 0.0, 50.0),
            (25.0, 1.0, 1.0, 33.0),
            (50.0, 1.0, -0.5, 46.0),
            (33.0, 1.0, 0.35, 36.0),
        ] {
            let advance = super::word_windows_styled_tab_leader_advance_px(
                base * 0.16,
                scale,
                spacing_pt * 96.0 / 72.0,
            );
            assert_eq!(dots(advance), expected);
        }
    }

    /// Word for Windows 16.0.19127.20936: `noLeading` sets Times New Roman
    /// 2268/2048 em apart instead of 2355/2048 and Arial 2288/2048, but only
    /// before compatibility mode 15.
    #[test]
    fn windows_no_leading_drops_the_external_leading_of_latin_lines() {
        use super::*;
        let previous = word_layout_platform();
        let switch = |name: &str| jade_docx_reader::settings::CompatOptions {
            options: vec![(name.into(), true)],
            ..Default::default()
        };
        let line = |face: &str, name: &str, mode| {
            set_document_external_leading(&switch(name), mode);
            let (ascent, descent) = word_latin_font_vertical_units(face, None).expect(face);
            ascent + descent
        };
        set_word_layout_platform(WordLayoutPlatform::Windows);
        for (face, with, without) in [
            ("Times New Roman", 2355.0, 2268.0),
            ("Arial", 2355.0, 2288.0),
            ("Bookman Old Style", 2404.0, 2304.0),
            ("Courier New", 2320.0, 2320.0),
        ] {
            assert_eq!(line(face, "noLeading", Some(14)), without, "{face}");
            assert_eq!(line(face, "noLeading", None), without, "{face}");
            assert_eq!(line(face, "noLeading", Some(15)), with, "{face}");
            assert_eq!(line(face, "otherOption", Some(14)), with, "{face}");
        }
        set_word_layout_platform(WordLayoutPlatform::Mac);
        assert_eq!(line("Times New Roman", "noLeading", Some(14)), 2355.0);
        set_word_layout_platform(previous);
    }

    #[test]
    fn windows_subtracts_overlapping_space_in_twips_before_rounding_to_the_grid() {
        use super::*;
        use crate::windows_print::vertical_advance_px;
        let previous = word_layout_platform();
        set_word_layout_platform(WordLayoutPlatform::Windows);
        let grid = |twips: f64| vertical_advance_px(twips / 15.0);
        assert_ne!(grid(3.0) - grid(1.0), grid(2.0));
        assert_eq!(collapsed_spacing_before(grid(3.0), grid(1.0)), grid(2.0));
        assert_eq!(collapsed_spacing_before(grid(1.0), grid(3.0)), 0.0);
        set_word_layout_platform(WordLayoutPlatform::Mac);
        assert_eq!(
            collapsed_spacing_before(grid(3.0), grid(1.0)),
            grid(3.0) - grid(1.0)
        );
        set_word_layout_platform(previous);
    }

    #[test]
    fn windows_control_line_box_preserves_platform_and_regular_face_boundaries() {
        use super::*;
        let previous = word_layout_platform();
        set_word_layout_platform(WordLayoutPlatform::Windows);
        for face in ["14pt Arial", "14pt ARIAL", "14pt 'ArialMT'"] {
            let height = word_windows_join_control_line_height_px(face).expect("regular Arial");
            // Original Word realizes the requested 14pt em as 14.04pt.
            assert!((height - 22.464).abs() < 1e-9);
        }
        // Original source16 uses 10.5pt Arial, printed at 10.56pt.
        assert!(
            (word_windows_join_control_line_height_px("10.5pt Arial").unwrap() - 16.896).abs()
                < 1e-9
        );
        for face in [
            "bold 14pt Arial",
            "italic 14pt Arial",
            "14pt Calibri",
            "0pt Arial",
            "0.001pt Arial",
        ] {
            assert!(
                word_windows_join_control_line_height_px(face).is_none(),
                "{face}"
            );
        }
        set_word_layout_platform(WordLayoutPlatform::Mac);
        assert!(word_windows_join_control_line_height_px("14pt Arial").is_none());
        set_word_layout_platform(previous);
    }

    #[test]
    fn isolated_windows_zwnj_metrics_keep_mac_and_unmeasured_faces_unchanged() {
        use super::*;
        let previous = word_layout_platform();
        for platform in [WordLayoutPlatform::Mac, WordLayoutPlatform::Windows] {
            set_word_layout_platform(platform);
            for face in [
                "10.5pt Verdana",
                "18pt Verdana",
                "14pt 'Courier New'",
                "48pt 'Courier New'",
            ] {
                assert_eq!(
                    word_windows_zwnj_line_height_px(face).is_some(),
                    platform == WordLayoutPlatform::Windows,
                    "{platform:?} {face}"
                );
            }
            for face in [
                "10.5pt Arial",
                "bold 18pt Verdana",
                "italic 14pt 'Courier New'",
                "14pt 'Nirmala UI'",
                "0pt Verdana",
                "0.001pt Verdana",
            ] {
                assert!(
                    word_windows_zwnj_line_height_px(face).is_none(),
                    "{platform:?} {face}"
                );
            }
        }
        set_word_layout_platform(previous);
    }

    /// First baseline and pitch of 20pt lines in Word for Mac 16.118 PDFs, whose
    /// coordinates are rounded to 0.24pt.
    #[test]
    fn mac_lines_in_common_latin_faces_match_word() {
        use super::*;
        let previous = word_layout_platform();
        for (family, baseline, pitch) in [
            ("Georgia", 18.48, 22.68),
            ("Trebuchet MS", 18.72, 23.16),
            ("Helvetica", 19.44, 24.0),
            ("Times", 18.72, 22.92),
            ("Courier", 16.56, 22.68),
        ] {
            let descriptor = format!("20.00pt '{family}'");
            set_word_layout_platform(WordLayoutPlatform::Mac);
            let (ascent, _) = word_font_vertical_metrics_px(&descriptor).unwrap();
            let line = word_latin_font_line_height_pt(&descriptor).unwrap();
            assert!((ascent * 0.75 - baseline).abs() < 0.15, "{family} {ascent}");
            assert!((f64::from(line) - pitch).abs() < 0.15, "{family} {line}");
            set_word_layout_platform(WordLayoutPlatform::Windows);
            assert!(word_font_vertical_metrics_px(&descriptor).is_none());
        }
        set_word_layout_platform(previous);
    }

    #[test]
    fn explicit_text_box_multiple_uses_the_font_box_without_changing_windows_body_policy() {
        use super::*;
        struct Restore(WordLayoutPlatform);
        impl Drop for Restore {
            fn drop(&mut self) {
                set_word_layout_platform(self.0);
            }
        }
        let _restore = Restore(word_layout_platform());
        let spacing = Spacing {
            after: Some(10.0),
            line: Some(1.15),
            line_rule: Some("auto".into()),
            ..Spacing::default()
        };
        for platform in [WordLayoutPlatform::Mac, WordLayoutPlatform::Windows] {
            set_word_layout_platform(platform);
            let sizing = WordProportionalLineSizing::for_text_box(Some(&spacing)).unwrap();
            assert!((sizing.line_height_px(Some(16.0), 14.0) - 18.4).abs() < 1e-6);
            assert_eq!(sizing.line_height_px(None, 14.0), 14.0);
            let body = WordProportionalLineSizing::new(Some(&spacing), false, true);
            if platform == WordLayoutPlatform::Mac {
                assert_eq!(body, Some(sizing));
            } else {
                assert!(body.is_none());
            }
        }
    }

    #[test]
    fn text_box_multiple_keeps_implicit_and_exact_spacing_on_existing_paths() {
        use super::*;
        assert!(WordProportionalLineSizing::for_text_box(None).is_none());
        assert!(WordProportionalLineSizing::for_text_box(Some(&Spacing {
            after: Some(10.0),
            ..Spacing::default()
        }))
        .is_none());
        for rule in ["exact", "exactly"] {
            assert!(WordProportionalLineSizing::for_text_box(Some(&Spacing {
                line: Some(14.0),
                line_rule: Some(rule.into()),
                ..Spacing::default()
            }))
            .is_none());
        }
    }

    #[test]
    fn windows_bookman_line_box_uses_original_hhea_and_preserves_mac() {
        use super::*;
        let previous = word_layout_platform();
        for prefix in ["", "bold ", "italic ", "bold italic "] {
            for family in [
                "Bookman Old Style",
                "bookman old style",
                "BOOKMAN OLD STYLE",
            ] {
                let descriptor = format!("{prefix}12.00pt '{family}'");
                set_word_layout_platform(WordLayoutPlatform::Windows);
                assert_eq!(
                    word_font_vertical_metrics_px(&descriptor),
                    Some((1929.0 * 16.0 / 2048.0, 475.0 * 16.0 / 2048.0))
                );
                set_word_layout_platform(WordLayoutPlatform::Mac);
                assert!(word_font_vertical_metrics_px(&descriptor).is_none());
            }
        }
        set_word_layout_platform(previous);
    }

    #[test]
    fn windows_latin_and_digit_gaps_follow_the_selected_face() {
        use super::*;
        for (face, avg, units) in [
            ("Cambria", 1260.0, 2048.0),
            ("Segoe UI", 1103.0, 2048.0),
            ("Tahoma", 910.0, 2048.0),
            ("Verdana", 1041.0, 2048.0),
            ("Garamond", 793.0, 2048.0),
            ("Courier New", 1229.0, 2048.0),
            ("Lato", 1108.0, 2000.0),
        ] {
            let descriptor = format!("12pt '{face}'");
            let latin = word_windows_latin_auto_space_metrics(&descriptor, false).unwrap();
            let numeric = word_windows_numeric_auto_space_metrics(&descriptor).unwrap();
            let balanced = word_windows_latin_auto_space_metrics(&descriptor, true).unwrap();
            for metrics in [latin, numeric] {
                assert_eq!(metrics.leading_gap_px(), 4.0);
                assert!((metrics.trailing_gap_px(false) - 8.0 * avg / units).abs() < 1e-10);
            }
            assert_eq!(balanced.trailing_gap_px(false), 4.0);
        }
        let styled =
            word_windows_latin_auto_space_metrics("bold italic 12pt 'Cambria'", false).unwrap();
        assert_eq!(styled.trailing_gap_px(false), 8.0 * 1198.0 / 2048.0);
        assert!(word_windows_numeric_auto_space_metrics("12pt 'Unknown Font'").is_none());
    }

    #[test]
    fn windows_century_bookman_gaps_use_original_font_averages() {
        use super::*;
        let previous = word_layout_platform();
        set_word_layout_platform(WordLayoutPlatform::Windows);
        for (family, averages) in [
            ("Century", [951.0; 4]),
            ("Bookman Old Style", [1008.0, 988.0, 1079.0, 1102.0]),
        ] {
            for (index, prefix) in ["", "italic ", "bold ", "bold italic "].iter().enumerate() {
                for spelling in [
                    family.to_owned(),
                    family.to_lowercase(),
                    family.to_uppercase(),
                ] {
                    let descriptor = format!("{prefix}12.00pt '{spelling}'");
                    for balance in [false, true] {
                        let metrics =
                            word_windows_latin_auto_space_metrics(&descriptor, balance).unwrap();
                        assert!(
                            (metrics.trailing_gap_px(false) - 8.0 * averages[index] / 2048.0).abs()
                                < 1e-10
                        );
                    }
                    assert_eq!(
                        word_windows_balanced_latin_space_advance_px(&descriptor),
                        Some(16.0 * averages[index] / 2048.0)
                    );
                    set_word_layout_platform(WordLayoutPlatform::Mac);
                    assert!(
                        word_windows_legacy_justification_average_width_px(&descriptor).is_none()
                    );
                    set_word_layout_platform(WordLayoutPlatform::Windows);
                }
            }
        }
        set_word_layout_platform(previous);
    }

    #[test]
    fn windows_styled_mincho_latin_boundaries_keep_the_authored_quarter_em() {
        use super::*;
        // Original Word 16.0.19127.20936 styled Mincho controls at 12pt
        // retain a 3pt alphabetic/CJK gap in non-justified paragraph endings.
        for face in ["MS Mincho", "ms mincho", "ＭＳ 明朝"] {
            for prefix in ["bold ", "italic ", "bold italic "] {
                let descriptor = format!("{prefix}12.00pt '{face}'");
                let metrics = word_windows_latin_auto_space_metrics(&descriptor, false).unwrap();
                assert_eq!(metrics.leading_gap_px(), 4.0);
                assert_eq!(metrics.trailing_gap_px(false), 4.0);
            }
        }
    }

    #[test]
    fn windows_styled_latin_gaps_use_original_font_program_averages() {
        use super::*;
        for (face, prefix, average) in [
            ("Arial", "bold ", 980.0),
            ("Arial", "italic ", 904.0),
            ("Arial", "bold italic ", 980.0),
            ("Calibri", "bold ", 1098.0),
            ("Calibri", "italic ", 1067.0),
            ("Calibri", "bold italic ", 1099.0),
        ] {
            for size in [12.0, 20.0, 24.0] {
                let descriptor = format!("{prefix}{size:.2}pt {face}");
                let metrics = word_windows_latin_auto_space_metrics(&descriptor, false).unwrap();
                assert!((metrics.leading_gap_px() - size / 3.0).abs() < 1e-9);
                assert!((metrics.trailing_gap_px(false) - size * average / 3072.0).abs() < 1e-9);
            }
        }
    }

    #[test]
    fn windows_calibri_auto_space_scales_with_the_face_and_balance() {
        use super::*;
        for size in [12.0, 20.0, 24.0] {
            let descriptor = format!("{size:.2}pt Calibri");
            let ordinary = word_windows_latin_auto_space_metrics(&descriptor, false).unwrap();
            let balanced = word_windows_latin_auto_space_metrics(&descriptor, true).unwrap();
            assert!((ordinary.leading_gap_px() - size / 3.0).abs() < 1e-9);
            assert!(
                (ordinary.trailing_gap_px(false) - ordinary.leading_gap_px() * 1067.0 / 1024.0)
                    .abs()
                    < 1e-9
            );
            assert!((balanced.trailing_gap_px(false) - balanced.leading_gap_px()).abs() < 1e-9);
        }
        assert!(word_windows_latin_auto_space_metrics("bold 12.00pt Unknown", false).is_none());
    }

    #[test]
    fn windows_fixed_pitch_japanese_latin_gaps_scale_with_the_authored_run() {
        use super::*;
        for face in ["MS Mincho", "ＭＳ 明朝", "MS Gothic", "ＭＳ ゴシック"] {
            for size in [10.5, 11.0, 20.0] {
                for balance in [false, true] {
                    let descriptor = format!("{size:.2}pt '{face}'");
                    let metrics =
                        word_windows_latin_auto_space_metrics(&descriptor, balance).unwrap();
                    assert!((metrics.leading_gap_px() - size / 3.0).abs() < 1e-9);
                    assert!((metrics.trailing_gap_px(false) - size / 3.0).abs() < 1e-9);
                }
            }
        }
        // Synthetic bold changes the glyph advance, not the quarter
        // cell used by automatic Japanese/Latin spacing.
        for family in ["MS Gothic", "MS Mincho"] {
            for balance in [false, true] {
                let descriptor = format!("bold 20pt '{family}'");
                let metrics = word_windows_latin_auto_space_metrics(&descriptor, balance).unwrap();
                assert!((metrics.leading_gap_px() - 20.0 / 3.0).abs() < 1e-9);
                assert!((metrics.trailing_gap_px(false) - 20.0 / 3.0).abs() < 1e-9);
            }
        }
        for descriptor in [
            "20pt 'MS PMincho'",
            "20pt 'MS PGothic'",
            "italic 20pt 'MS Gothic'",
        ] {
            assert!(word_windows_latin_auto_space_metrics(descriptor, false).is_none());
        }
    }

    #[test]
    fn windows_aptos_letter_boundaries_and_balanced_spaces_use_original_face_averages() {
        use super::*;
        let previous = word_layout_platform();
        for (family, averages) in [
            ("Aptos", [1148.0, 1150.0, 1202.0, 1204.0]),
            ("Aptos Display", [1105.0, 1105.0, 1161.0, 1161.0]),
        ] {
            for (prefix, average) in ["", "italic ", "bold ", "bold italic "]
                .into_iter()
                .zip(averages)
            {
                for size in [10.0, 12.0, 16.0] {
                    let descriptor = format!("{prefix}{size:.2}pt '{family}'");
                    let expected = size * 4.0 / 3.0 * average / 2048.0;
                    for balanced in [false, true] {
                        let metrics =
                            word_windows_latin_auto_space_metrics(&descriptor, balanced).unwrap();
                        assert!((metrics.leading_gap_px() - size / 3.0).abs() < 1e-9);
                        assert!((metrics.trailing_gap_px(false) - expected / 2.0).abs() < 1e-9);
                    }
                    let space = word_windows_balanced_latin_space_advance_px(&descriptor).unwrap();
                    assert!((space - expected).abs() < 1e-9);
                    set_word_layout_platform(WordLayoutPlatform::Windows);
                    let average =
                        word_windows_legacy_justification_average_width_px(&descriptor).unwrap();
                    assert!((average - expected).abs() < 1e-9);
                    set_word_layout_platform(WordLayoutPlatform::Mac);
                    assert!(
                        word_windows_legacy_justification_average_width_px(&descriptor).is_none()
                    );
                }
            }
        }
        set_word_layout_platform(previous);
    }

    #[test]
    fn windows_japanese_family_case_preserves_metrics_and_mac_cache_policy() {
        use super::*;
        let previous = word_layout_platform();
        // The 128 versioned Word 16.0.19127.20936 captures retain identical
        // PDF coordinates across the requested spellings of both Mincho faces.
        for (canonical, aliases) in [
            ("Yu Mincho", ["yu mincho", "YU MINCHO", "yU mInChO"]),
            ("MS Mincho", ["ms mincho", "MS MINCHO", "mS mInChO"]),
        ] {
            for prefix in ["", "bold ", "italic ", "bold italic "] {
                let control = format!("{prefix}12.00pt '{canonical}'");
                for alias in aliases {
                    let descriptor = format!("{prefix}12.00pt '{alias}'");
                    set_word_layout_platform(WordLayoutPlatform::Mac);
                    assert!(word_east_asian_font_vertical_metrics_px(&descriptor).is_none());
                    assert!(word_ascii_metrics(&descriptor).is_none());
                    assert!(word_monospace_em_px(&descriptor).is_none());
                    assert!(cached_word_fixed_east_asian_em_px(&descriptor).is_none());
                    set_word_layout_platform(WordLayoutPlatform::Windows);
                    let expected_box = word_east_asian_font_vertical_metrics_px(&control);
                    assert!(expected_box.is_some());
                    assert_eq!(
                        word_east_asian_font_vertical_metrics_px(&descriptor),
                        expected_box,
                        "{descriptor}: Word family case must retain its line box"
                    );
                    let expected_ascii = word_ascii_metrics(&control).unwrap();
                    let actual_ascii = word_ascii_metrics(&descriptor).unwrap();
                    for byte in b"AgABC@i.T1 " {
                        assert_eq!(
                            actual_ascii.advance_px(*byte),
                            expected_ascii.advance_px(*byte)
                        );
                    }
                    assert_eq!(
                        word_monospace_em_px(&descriptor),
                        word_monospace_em_px(&control)
                    );
                    assert_eq!(
                        word_fixed_east_asian_em_px(&descriptor),
                        word_fixed_east_asian_em_px(&control)
                    );
                    assert_eq!(
                        cached_word_fixed_east_asian_em_px(&descriptor),
                        cached_word_fixed_east_asian_em_px(&control)
                    );
                    assert_eq!(
                        word_windows_cjk_extra_advances_px(&descriptor),
                        word_windows_cjk_extra_advances_px(&control)
                    );
                    for balanced in [false, true] {
                        let gaps = |font: &str| {
                            word_windows_latin_auto_space_metrics(font, balanced).map(|metrics| {
                                (metrics.leading_gap_px(), metrics.trailing_gap_px(false))
                            })
                        };
                        assert_eq!(gaps(&descriptor), gaps(&control));
                    }
                    // Reuse the same descriptor immediately after Windows to
                    // detect a platform-specific value escaping a metrics cache.
                    set_word_layout_platform(WordLayoutPlatform::Mac);
                    assert!(word_east_asian_font_vertical_metrics_px(&descriptor).is_none());
                    assert!(word_ascii_metrics(&descriptor).is_none());
                    assert!(word_monospace_em_px(&descriptor).is_none());
                    assert!(cached_word_fixed_east_asian_em_px(&descriptor).is_none());
                }
            }
        }
        set_word_layout_platform(previous);
    }

    #[test]
    fn windows_yahei_keeps_full_punctuation_and_proportional_latin() {
        use super::*;
        let previous = word_layout_platform();
        // Word 16.0.19127.20936 at 600 dpi. At 12 pt, the punctuation in
        // 春：春 and 1、春 advances 100 dots. The gap in 1春 is 25 dots.
        for family in ["Microsoft YaHei", "微软雅黑", "Microsoft YaHei UI"] {
            let descriptor = format!("12pt '{family}'");
            set_word_layout_platform(WordLayoutPlatform::Windows);
            assert_eq!(cached_word_fixed_east_asian_em_px(&descriptor), Some(16.0));
            assert!(word_ascii_metrics(&descriptor).is_none());
            for balanced in [true, false] {
                let spacing = word_windows_latin_auto_space_metrics(&descriptor, balanced).unwrap();
                assert_eq!(spacing.leading_gap_px(), 4.0);
                assert_eq!(spacing.trailing_gap_px(false), 4.0);
            }
            set_word_layout_platform(WordLayoutPlatform::Mac);
            assert!(cached_word_fixed_east_asian_em_px(&descriptor).is_none());
        }
        set_word_layout_platform(previous);
    }

    #[test]
    fn windows_latin_case_preserves_ascii_mixed_script_spacing_and_mac_policy() {
        use super::*;
        let previous = word_layout_platform();
        // Word's original mixed Japanese/Latin controls retain identical origins
        // for these family-name spellings. Reuse the face's font-program metrics.
        for (canonical, aliases) in [
            ("Arial", ["arial", "ARIAL", "aRiAl"]),
            ("Calibri", ["calibri", "CALIBRI", "cAlIbRi"]),
            (
                "Times New Roman",
                ["times new roman", "TIMES NEW ROMAN", "tImEs nEw rOmAn"],
            ),
            ("Aptos", ["aptos", "APTOS", "aPtOs"]),
            (
                "Aptos Display",
                ["aptos display", "APTOS DISPLAY", "aPtOs DiSpLaY"],
            ),
        ] {
            for prefix in ["", "italic ", "bold ", "bold italic "] {
                let control = format!("{prefix}12.00pt '{canonical}'");
                for alias in aliases {
                    let descriptor = format!("{prefix}12.00pt '{alias}'");
                    set_word_layout_platform(WordLayoutPlatform::Mac);
                    assert!(word_auto_space_metrics(&descriptor).is_none());
                    assert!(word_ascii_metrics(&descriptor).is_none());
                    set_word_layout_platform(WordLayoutPlatform::Windows);
                    let actual_ascii = word_ascii_metrics(&descriptor);
                    let expected_ascii = word_ascii_metrics(&control);
                    for byte in b"AgABC@i.T1 " {
                        assert_eq!(
                            actual_ascii.and_then(|m| m.advance_px(*byte)),
                            expected_ascii.and_then(|m| m.advance_px(*byte))
                        );
                    }
                    for pair in b"Ag ABC".windows(2) {
                        assert_eq!(
                            actual_ascii.and_then(|m| m.pair_kerning_px(pair[0], pair[1])),
                            expected_ascii.and_then(|m| m.pair_kerning_px(pair[0], pair[1]))
                        );
                    }
                    for balanced in [false, true] {
                        let expected =
                            word_windows_latin_auto_space_metrics(&control, balanced).unwrap();
                        let actual =
                            word_windows_latin_auto_space_metrics(&descriptor, balanced).unwrap();
                        assert_eq!(actual.leading_gap_px(), expected.leading_gap_px());
                        assert_eq!(
                            actual.trailing_gap_px(false),
                            expected.trailing_gap_px(false)
                        );
                    }
                    assert_eq!(
                        word_windows_balanced_latin_space_advance_px(&descriptor),
                        word_windows_balanced_latin_space_advance_px(&control),
                    );
                    assert_eq!(
                        word_windows_legacy_justification_average_width_px(&descriptor),
                        word_windows_legacy_justification_average_width_px(&control),
                    );
                    set_word_layout_platform(WordLayoutPlatform::Mac);
                    assert!(word_auto_space_metrics(&descriptor).is_none());
                    assert!(word_ascii_metrics(&descriptor).is_none());
                    assert!(
                        word_windows_legacy_justification_average_width_px(&descriptor).is_none()
                    );
                }
            }
        }
        set_word_layout_platform(previous);
    }

    #[test]
    fn windows_legacy_justification_uses_original_font_averages_and_preserves_mac() {
        use super::*;
        let previous = word_layout_platform();
        set_word_layout_platform(WordLayoutPlatform::Windows);
        for (descriptor, units) in [
            ("12.00pt Arial", 904.0),
            ("bold 12.00pt Arial", 980.0),
            ("12.00pt Calibri", 1067.0),
            ("12.00pt 'Times New Roman'", 821.0),
            ("12.00pt 'Yu Mincho'", 1024.0),
            ("bold italic 12.00pt 'MS Mincho'", 1024.0),
            ("12.00pt 'ＭＳ 明朝'", 1024.0),
        ] {
            let actual = word_windows_legacy_justification_average_width_px(descriptor).unwrap();
            assert!((actual - 16.0 * units / 2048.0).abs() < 1e-10);
        }
        for descriptor in ["12.00pt Unknown Face", "invalid"] {
            assert_eq!(
                word_windows_legacy_justification_average_width_px(descriptor),
                None
            );
        }
        set_word_layout_platform(WordLayoutPlatform::Mac);
        assert_eq!(
            word_windows_legacy_justification_average_width_px("12.00pt Arial"),
            None
        );
        set_word_layout_platform(previous);
    }

    /// Word 16.0.19127.20936 for Windows, single-letter lines at 8pt to 20pt:
    /// the advances of a `w:w` run in 2048ths of the em.
    #[test]
    fn windows_scaled_advance_is_a_whole_unit_of_the_scaled_average_width() {
        use super::*;
        let units = |descriptor: &str, advance: f64, percent: f64| {
            let em = font_em_px(descriptor).unwrap();
            word_windows_scaled_advance_px(descriptor, advance * em / 2048.0, percent / 100.0)
                .map(|px| px / em * 2048.0)
        };
        let times = "12.00pt 'Times New Roman'";
        // n, i and m of Times New Roman (average 821).
        for (percent, expected) in [
            (33.0, [337.0, 187.0, 524.0]),
            (50.0, [511.0, 284.0, 796.0]),
            (80.0, [818.0, 455.0, 1273.0]),
            (150.0, [1535.0, 853.0, 2389.0]),
        ] {
            for (advance, expected) in [1024.0, 569.0, 1593.0].into_iter().zip(expected) {
                let actual = units(times, advance, percent).unwrap();
                assert!(
                    (actual - expected).abs() < 1e-6,
                    "{percent}% {advance}: {actual}"
                );
            }
        }
        // The same fraction of the em at every size.
        let actual = units("8.00pt 'Times New Roman'", 1024.0, 50.0).unwrap();
        assert!((actual - 511.0).abs() < 1e-6);
        // Arial (average 904): half units round up.
        for (advance, expected) in [(1139.0, 570.0), (455.0, 228.0), (1706.0, 853.0)] {
            let actual = units("12.00pt Arial", advance, 50.0).unwrap();
            assert!((actual - expected).abs() < 1e-6, "{advance}: {actual}");
        }
        assert!((units("12.00pt Arial", 1139.0, 33.0).unwrap() - 375.0).abs() < 1e-6);
        // Courier New: every advance is the average, 1229 units.
        for (percent, expected) in [(33.0, 405.0), (50.0, 614.0), (80.0, 983.0)] {
            let actual = units("12.00pt 'Courier New'", 1229.0, percent).unwrap();
            assert!((actual - expected).abs() < 1e-6, "{percent}%: {actual}");
        }
        // A fitted width is not a whole percentage; an unknown face keeps
        // the exact scale.
        for face in ["12.00pt 'MS Mincho'", "12.00pt 'ＭＳ ゴシック'"] {
            assert_eq!(units(face, 2048.0, 99.0), Some(2016.0));
            assert_eq!(units(face, 1024.0, 119.0), Some(1216.0));
            assert_eq!(units(face, 2048.0, 99.01), None);
        }
        assert_eq!(units(times, 1024.0, 49.995), None);
        assert_eq!(units("12.00pt Unknown Face", 1024.0, 50.0), None);
    }

    #[test]
    fn windows_latin_word_space_policy_preserves_mac_and_unknown_faces() {
        use super::*;
        let previous = word_layout_platform();
        set_word_layout_platform(WordLayoutPlatform::Windows);
        for descriptor in ["12.00pt Arial", "bold 12.00pt Arial", "12.00pt Calibri"] {
            assert!(word_windows_justification_space_is_latin(descriptor));
        }
        for descriptor in [
            "12.00pt 'Century'",
            "bold 12.00pt 'century'",
            "12.00pt 'Bookman Old Style'",
            "italic 12.00pt 'BOOKMAN OLD STYLE'",
            "12.00pt Yu Mincho",
            "12.00pt MS Mincho",
            "12.00pt Unregistered Font",
            "invalid descriptor",
        ] {
            assert!(!word_windows_justification_space_is_latin(descriptor));
        }
        set_word_layout_platform(WordLayoutPlatform::Mac);
        assert!(!word_windows_justification_space_is_latin("12.00pt Arial"));
        set_word_layout_platform(previous);
    }

    #[test]
    fn windows_scripts_match_original_word_sizes_moves_and_all_measured_styles() {
        use super::*;
        let reference: serde_json::Value = serde_json::from_str(include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../tests/word-oracle/windows/word-16.0.19127.20936/",
            "20261114T050826030Z-cc248634/script-metrics.json"
        )))
        .unwrap();
        assert_eq!(reference["word"]["product_version"], "16.0.19127.20936");
        let rows = reference["facts"].as_array().unwrap();
        assert_eq!(rows.len(), 1568);
        let previous = word_layout_platform();
        set_word_layout_platform(WordLayoutPlatform::Windows);
        for row in rows {
            let size = row["size_pt"].as_f64().unwrap() as f32;
            let family = row["family"].as_str().unwrap();
            assert_eq!(
                word_shifted_script_size_pt(size, family),
                row["script_size_pt"].as_f64().unwrap() as f32,
                "{row}"
            );
            assert_eq!(
                word_script_baseline_offset_for_style_pt(
                    size,
                    family,
                    row["kind"] == "superscript",
                    row["bold"].as_bool().unwrap(),
                    row["italic"].as_bool().unwrap(),
                ),
                row["move_pt"].as_f64().unwrap() as f32,
                "{row}"
            );
            assert!(word_ignores_script_shift_for_line_height(family));
        }
        // Unmeasured sizes/faces retain the established Windows fallback.
        for size in [5.5_f32, 30.5, 40.0] {
            assert_eq!(word_shifted_script_size_pt(size, "Century"), size * 0.66);
            assert_eq!(
                word_script_baseline_offset_pt(size, "Century", true),
                size * 0.35
            );
        }
        assert_eq!(
            word_shifted_script_size_pt(20.0, "Unknown Test Face"),
            20.0 * 0.66
        );
        set_word_layout_platform(previous);
    }

    #[test]
    fn windows_times_and_courier_scripts_follow_their_word_sweeps() {
        use super::*;
        let previous = word_layout_platform();
        set_word_layout_platform(WordLayoutPlatform::Windows);
        // (family, size, bold, italic, script size, raise, drop) in points.
        for (family, size, bold, italic, script, raise, drop) in [
            (
                "Times New Roman",
                12.0_f32,
                false,
                false,
                8.0_f32,
                4.5_f32,
                1.0_f32,
            ),
            (
                "'Times New Roman', serif",
                12.0,
                false,
                false,
                8.0,
                4.5,
                1.0,
            ),
            ("Times New Roman", 6.0, false, false, 4.0, 2.0, 0.5),
            ("Times New Roman", 10.0, false, false, 6.5, 3.5, 1.0),
            ("Times New Roman", 12.0, true, false, 8.0, 4.0, 0.5),
            ("Times New Roman", 11.0, false, true, 7.0, 4.5, 1.0),
            ("Times New Roman", 30.0, true, true, 19.5, 11.0, 2.5),
            ("Courier New", 12.0, false, false, 8.0, 3.0, 1.0),
            ("Courier New", 10.0, true, false, 6.5, 2.5, 1.0),
            ("Courier New", 30.0, false, true, 19.5, 8.0, 2.5),
        ] {
            assert_eq!(
                word_shifted_script_size_pt(size, family),
                script,
                "{family} {size}"
            );
            for (superscript, expected) in [(true, raise), (false, drop)] {
                assert_eq!(
                    word_script_baseline_offset_for_style_pt(
                        size,
                        family,
                        superscript,
                        bold,
                        italic
                    ),
                    expected,
                    "{family} {size} bold {bold} italic {italic} superscript {superscript}"
                );
            }
            assert!(word_ignores_script_shift_for_line_height(family));
        }
        // Outside the sweep the Windows fallback remains.
        assert_eq!(
            word_shifted_script_size_pt(40.0, "Times New Roman"),
            40.0 * 0.66
        );
        set_word_layout_platform(WordLayoutPlatform::Mac);
        assert_eq!(word_shifted_script_size_pt(12.0, "Times New Roman"), 8.0);
        assert_eq!(
            word_script_baseline_offset_pt(12.0, "Times New Roman", true),
            ((12.0_f64 * f64::from(WINDOWS_SUPERSCRIPT_RAISE_EM) * 2.0 + 1e-6).round() / 2.0)
                as f32
        );
        set_word_layout_platform(previous);
    }

    #[test]
    fn descriptor_cache_matches_parser_after_replacement_and_eviction() {
        let descriptors = [
            "italic 700 10.5pt 'ＭＳ 明朝', serif",
            "  12pt\tArial, sans-serif ",
            "9.25pt \"Yu Mincho\", serif",
            "not a descriptor",
            "10pt ",
        ];
        for _ in 0..2 {
            for descriptor in descriptors {
                let owned = descriptor.to_owned();
                assert_eq!(
                    split_font_descriptor(&owned),
                    split_font_descriptor_uncached(&owned)
                );
            }
        }
        for index in 0..256 {
            let descriptor = format!("{}pt 'Family {index}', serif", index + 1);
            assert_eq!(
                split_font_descriptor(&descriptor),
                split_font_descriptor_uncached(&descriptor)
            );
        }
        for descriptor in descriptors {
            assert_eq!(
                split_font_descriptor(descriptor),
                split_font_descriptor_uncached(descriptor)
            );
        }
    }

    #[test]
    fn word_sizes_the_line_with_nonbreaking_thin_and_hair_spaces() {
        for platform in [WordLayoutPlatform::Windows, WordLayoutPlatform::Mac] {
            for text in [
                " ", "\t", "\u{2002}", "\u{2003}", "\u{2005}", "\u{200b}", "\u{3000}",
            ] {
                assert!(blank_text_sizes_no_line(text, platform), "{text:?}");
                assert_eq!(text_font_slots(text), (false, false));
            }
            for text in [
                "\u{a0}", "\u{2007}", "\u{2009}", "\u{200a}", "\u{202f}", "\u{205f}",
            ] {
                assert!(!blank_text_sizes_no_line(text, platform), "{text:?}");
                assert_eq!(text_font_slots(text), (false, false));
                assert!(cached_font_slots(text).spacing);
            }
        }
    }

    #[test]
    fn cached_font_slots_match_edited_and_evicted_text() {
        let mut text = "Repeated Latin characters".to_owned();
        for suffix in ["", "漢字", "\t\n", "é", "あいう", ""] {
            text.push_str(suffix);
            for _ in 0..2 {
                assert_eq!(text_font_slots(&text), text_font_slots_uncached(&text));
            }
        }
        for index in 0..512 {
            let text = format!("テキストを分類する {index}");
            assert_eq!(text_font_slots(&text), text_font_slots_uncached(&text));
        }
        assert_eq!(text_font_slots(&text), text_font_slots_uncached(&text));
    }

    #[test]
    fn fast_font_slot_classification_matches_unicode_rules() {
        let mut buffer = [0; 4];
        for value in 0..=0x10ffff {
            let Some(ch) = char::from_u32(value) else {
                continue;
            };
            let text = ch.encode_utf8(&mut buffer);
            let expected = if ch == '\u{200b}' || ch.is_whitespace() || ch.is_control() {
                (false, false)
            } else if !ch.is_ascii()
                && (matches!(value, 0x3040..=0x30ff | 0x4e00..=0x9fff)
                    || crate::line_wrap::classify_script(text)
                        == crate::line_wrap::ScriptCategory::EastAsia)
            {
                (false, true)
            } else {
                (true, false)
            };
            assert_eq!(text_font_slots(text), expected, "U+{value:04X}");
        }
    }
    #[test]
    fn word_run_faces_latin_line_height_matches_the_face_line_height() {
        for descriptor in [
            "12.00pt 'Times New Roman', serif",
            "10.50pt 'ＭＳ 明朝', serif",
            "italic 700 9.00pt 'Century', serif",
            "11pt Arial, sans-serif",
            "serif",
        ] {
            for east_asian_faces_size_lines in [false, true] {
                let faces = WordRunFaces::new(descriptor, descriptor, east_asian_faces_size_lines);
                assert_eq!(
                    faces.latin_line_height_pt(),
                    word_face_line_height_pt(descriptor, east_asian_faces_size_lines),
                    "{descriptor} {east_asian_faces_size_lines}"
                );
            }
        }
    }

    #[test]
    fn legacy_windows_justification_origins_use_original_word_device_grid_only() {
        use super::*;
        // Original Word margin-phase controls, with fixed text/line width:
        // 1700..1703 twips map to EMF origins 708,709,709,710 device pixels.
        for (twips, device_x) in [(1700., 708.), (1701., 709.), (1702., 709.), (1703., 710.)] {
            let origin = twips / 15.0;
            for mode in [12, 14] {
                let actual = word_windows_legacy_justification_origin_px(
                    WordLayoutPlatform::Windows,
                    Some(mode),
                    origin,
                );
                assert!((actual * 600.0 / 96.0 - device_x).abs() < 1e-9);
            }
            for mode in [None, Some(12), Some(14), Some(15)] {
                assert_eq!(
                    word_windows_legacy_justification_origin_px(
                        WordLayoutPlatform::Mac,
                        mode,
                        origin,
                    ),
                    origin
                );
            }
            for mode in [None, Some(15)] {
                assert_eq!(
                    word_windows_legacy_justification_origin_px(
                        WordLayoutPlatform::Windows,
                        mode,
                        origin,
                    ),
                    origin
                );
            }
        }
    }

    #[test]
    fn windows_times_balanced_leading_spaces_use_original_kern_and_preserve_mac() {
        use super::*;
        let previous = word_layout_platform();
        set_word_layout_platform(WordLayoutPlatform::Windows);
        for (prefix, a, t) in [
            ("", -113.0, -37.0),
            ("bold ", -113.0, -37.0),
            ("italic ", -37.0, -37.0),
            ("bold italic ", -113.0, 0.0),
        ] {
            let descriptor = format!("{prefix}12.00pt 'Times New Roman'");
            for (left, units) in [(b'A', a), (b'T', t), (b'g', 0.0)] {
                assert_eq!(
                    word_windows_balanced_leading_space_kerning_px(&descriptor, left),
                    Some(units * 16.0 / 2048.0)
                );
            }
            set_word_layout_platform(WordLayoutPlatform::Mac);
            assert_eq!(
                word_windows_balanced_leading_space_kerning_px(&descriptor, b'A'),
                None
            );
            set_word_layout_platform(WordLayoutPlatform::Windows);
        }
        assert_eq!(
            word_windows_balanced_leading_space_kerning_px("12.00pt Arial", b'A'),
            None
        );
        assert_eq!(
            word_windows_balanced_leading_space_kerning_px("12.00pt Calibri", b'A'),
            None
        );
        set_word_layout_platform(previous);
    }

    #[test]
    fn mac_legacy_space_pairs_kern_from_the_kern_table() {
        let previous = word_layout_platform();
        set_word_layout_platform(WordLayoutPlatform::Mac);
        let px = |descriptor: &str, left: u8, right: u8| {
            word_mac_legacy_space_kerning_px(descriptor, left, right)
        };
        let em_px = 10.0 * 96.0 / 72.0;
        // Arial ` A` closes 0.55pt at 10pt (word-mac-probe-line-pitch).
        assert_eq!(
            px("10.00pt 'Arial'", b' ', b'A'),
            Some(-113.0 * em_px / 2048.0)
        );
        assert_eq!(
            px("bold 10.00pt 'Arial'", b'A', b' '),
            Some(-76.0 * em_px / 2048.0)
        );
        assert_eq!(
            px("10.00pt 'Times New Roman'", b' ', b'T'),
            Some(-37.0 * em_px / 2048.0)
        );
        assert_eq!(
            px("10.00pt 'Century'", b'L', b' '),
            Some(-37.0 * em_px / 2048.0)
        );
        assert_eq!(px("10.00pt 'Arial'", b' ', b'x'), Some(0.0));
        assert_eq!(
            px("10.00pt 'Arial'", b'A', b'V'),
            None,
            "host kerns letter pairs"
        );
        assert_eq!(px("10.00pt 'Calibri'", b' ', b'A'), None);
        set_word_layout_platform(WordLayoutPlatform::Windows);
        assert_eq!(px("10.00pt 'Arial'", b' ', b'A'), None);
        set_word_layout_platform(previous);
    }

    #[test]
    fn mac_shifted_script_sizes_follow_the_face_to_the_half_point() {
        let latin = [5.0, 6.0, 7.0, 8.0, 9.0, 10.5, 13.0];
        let japanese = [5.0, 5.5, 6.5, 7.0, 8.5, 9.5, 12.0];
        for (index, size) in [8.0, 9.0, 10.5, 12.0, 14.0, 16.0, 20.0]
            .into_iter()
            .enumerate()
        {
            for stack in ["\"Century\", serif", "Calibri, sans-serif"] {
                assert_eq!(
                    word_mac_shifted_script_size_pt(size, stack),
                    latin[index],
                    "{stack} {size}"
                );
            }
            for stack in [
                "\"Yu Mincho\", \"YuMincho\"",
                "\"MS Mincho\", serif",
                "游明朝",
            ] {
                assert_eq!(
                    word_mac_shifted_script_size_pt(size, stack),
                    japanese[index],
                    "{stack} {size}"
                );
            }
        }
    }

    /// Word for Mac 16.114.2's raises and drops in `word-mac-probe-vert-align`
    /// at 20pt, the half points its PDF's 0.24pt grid rounds to Century 5.04
    /// and 1.44pt, Calibri 6.96 and 1.92pt, Yu Mincho 6.96 and 1.44pt, MS
    /// Mincho 7.92 and 2.40pt. Outside the swept sizes the clamped faces
    /// fall back to their shares, to the nearest half point.
    #[test]
    fn mac_script_offsets_follow_the_face() {
        let previous = word_layout_platform();
        set_word_layout_platform(WordLayoutPlatform::Mac);
        for (stack, raise, lower) in [
            ("\"Century\", serif", 5.0, 1.5),
            ("Cambria, serif", 5.0, 1.5),
            ("Calibri, sans-serif", 7.0, 2.0),
            ("\"Yu Mincho\", \"YuMincho\"", 7.0, 1.5),
            ("游明朝", 7.0, 1.5),
            ("\"MS Mincho\", serif", 8.0, 2.5),
            ("'ＭＳ 明朝', \"MS Mincho\"", 8.0, 2.5),
        ] {
            assert_eq!(
                word_script_baseline_offset_pt(20.0, stack, true),
                raise,
                "{stack}"
            );
            assert_eq!(
                word_script_baseline_offset_pt(20.0, stack, false),
                lower,
                "{stack}"
            );
        }
        assert_eq!(word_script_baseline_offset_pt(36.0, "Calibri", true), 12.0);
        assert_eq!(word_script_baseline_offset_pt(36.0, "Calibri", false), 3.5);
        assert_eq!(word_script_baseline_offset_pt(5.0, "MS Mincho", false), 0.5);
        let near = |value: f32, expected: f32| (value - expected).abs() < 1e-4;
        assert!(near(
            word_script_baseline_offset_pt(20.0, "Arial", true),
            6.5
        ));
        assert!(near(
            word_script_baseline_offset_for_style_pt(20.0, "Arial", true, true, false),
            7.0
        ));
        assert!(near(
            word_ruby_script_baseline_offset_pt(20.0, "Arial", true, false, true),
            7.0
        ));
        set_word_layout_platform(WordLayoutPlatform::Windows);
        // The independent Windows 16.0.19127.20936 sweep confirms these.
        assert!(near(
            word_script_baseline_offset_pt(20.0, "Century", true),
            5.0
        ));
        assert!(near(
            word_script_baseline_offset_pt(20.0, "Century", false),
            1.5
        ));
        set_word_layout_platform(previous);
    }

    #[test]
    fn mac_arial_script_baselines_match_word() {
        use jade_docx_reader::document::RunProperties;

        let previous = word_layout_platform();
        set_word_layout_platform(WordLayoutPlatform::Mac);
        let reference = include_str!(
            "../../../tests/word-oracle/mac-probes-20261108/arial-script-sweep/word-baselines.csv"
        );
        let mut mismatches = Vec::new();
        for row in reference.lines().skip(1) {
            let fields: Vec<_> = row.split(',').collect();
            let [context, script, size, expected] = fields.as_slice() else {
                panic!("invalid sweep row: {row}");
            };
            let size = size.parse::<f32>().unwrap() / 2.0;
            let expected = expected.parse::<f64>().unwrap();
            let superscript = *script == "superscript";
            let actual = if *context == "ruby" {
                let properties = RunProperties {
                    font_family: Some("Arial".into()),
                    font_size: Some(size),
                    baseline: Some((*script).into()),
                    ..RunProperties::default()
                };
                15.0 - crate::ruby::ruby_guide_baseline_shift_px(&properties) * 72.0 / 96.0
            } else {
                let offset = word_script_baseline_offset_pt(size, "Arial", superscript);
                f64::from(if superscript { offset } else { -offset })
            };
            if (actual - expected).abs() > 0.375 {
                mismatches.push(format!("{row}: {actual:.4} pt"));
            }
        }
        set_word_layout_platform(previous);
        assert_eq!(reference.lines().count() - 1, 196);
        assert!(
            mismatches.is_empty(),
            "{} Word baseline differences, first six: {:?}",
            mismatches.len(),
            &mismatches[..mismatches.len().min(6)],
        );
    }

    /// Word for Mac 16.114.3's `word-mac-probe-vert-align-sweep`: four faces,
    /// 6–30pt by half points, read from the PDF's run matrices: every script
    /// size and every move, the clamped ones included, and the same again in
    /// `-sweep-2` with Calibri's East Asian font and the script text changed.
    #[test]
    fn mac_script_sizes_and_moves_follow_the_word_sweep() {
        let sweeps = [
            include_str!(
                "../../../tests/word-oracle/mac-probes-20261031/word-mac-probe-vert-align-sweep.json"
            ),
            include_str!(
                "../../../tests/word-oracle/mac-probes-20261031/word-mac-probe-vert-align-sweep-2.json"
            ),
        ];
        let previous = word_layout_platform();
        set_word_layout_platform(WordLayoutPlatform::Mac);
        for sweep in sweeps {
            let oracle: serde_json::Value = serde_json::from_str(sweep).unwrap();
            for row in oracle["rows"].as_array().unwrap() {
                let face = row["face"].as_str().unwrap();
                let stack = match face {
                    "游明朝" => "游明朝",
                    "Century" => "\"Century\", serif",
                    "ＭＳ 明朝" => "'ＭＳ 明朝', \"MS Mincho\"",
                    "Calibri" => "Calibri, sans-serif",
                    other => panic!("unexpected face {other}"),
                };
                let superscript = row["vertAlign"] == "superscript";
                let size = row["sizeHalfPoints"].as_f64().unwrap() as f32 / 2.0;
                let script = row["scriptHalfPoints"].as_f64().unwrap() as f32 / 2.0;
                let shift = row["shiftHalfPoints"].as_f64().unwrap() as f32 / 2.0;
                assert_eq!(
                    word_shifted_script_size_pt(size, stack),
                    script,
                    "{face} {size}"
                );
                assert_eq!(
                    word_script_baseline_offset_pt(size, stack, superscript),
                    shift,
                    "{face} {size} superscript {superscript}"
                );
            }
        }
        set_word_layout_platform(previous);
    }

    #[test]
    fn windows_proportional_ideographic_space_uses_the_requested_face() {
        let previous = word_layout_platform();
        let width = |font, text| word_substitute_advance_px(font, text, "10.5pt Arial", false);
        let ui = "10.5pt 'Meiryo UI', sans-serif";
        set_word_layout_platform(WordLayoutPlatform::Windows);
        assert_eq!(width(ui, "　"), Some(9.296875));
        assert_eq!(width("bold italic 12pt meiryo ui", "　"), Some(10.625));
        assert_eq!(width("12pt 'ＭＳ Ｐゴシック'", "　"), Some(10.625));
        assert_eq!(width("12pt Meiryo, 'Meiryo UI'", "　"), None);
        assert_eq!(width(ui, " "), None);
        assert_eq!(width(ui, "。"), None);
        set_word_layout_platform(WordLayoutPlatform::Mac);
        assert_eq!(width(ui, "　"), None);
        assert_eq!(width("12pt 'MS PGothic'", "　"), Some(10.625));
        set_word_layout_platform(previous);
    }

    #[test]
    fn mac_numbering_suffix_space_is_measured_in_arial_at_the_label_size() {
        set_word_layout_platform(WordLayoutPlatform::Mac);
        assert_eq!(
            word_numbering_suffix_space_descriptor("bold 14.00pt 'ＭＳ 明朝', 'MS Mincho', serif")
                .as_deref(),
            Some("bold 14.00pt Arial, 'Liberation Sans', sans-serif")
        );
        assert_eq!(
            word_numbering_suffix_space_descriptor("10.50pt 'Courier New', monospace").as_deref(),
            Some("10.50pt Arial, 'Liberation Sans', sans-serif")
        );
        assert_eq!(word_numbering_suffix_space_descriptor("Courier"), None);
        set_word_layout_platform(WordLayoutPlatform::Windows);
        assert_eq!(
            word_numbering_suffix_space_descriptor("10.50pt 'Courier New', monospace").as_deref(),
            Some("10.50pt Arial, 'Liberation Sans', sans-serif")
        );
    }

    #[test]
    fn windows_arial_script_moves_match_all_four_word_drawing_sweeps() {
        let previous = word_layout_platform();
        set_word_layout_platform(WordLayoutPlatform::Windows);
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../tests/word-oracle/windows/word-16.0.19127.20860");
        let mut faces = 0;
        for capture in [
            "20261107T031037551Z-1b5b89e9",
            "20261107T031715590Z-f11f92de",
        ] {
            let reference: serde_json::Value = serde_json::from_slice(
                &std::fs::read(root.join(capture).join("word-emf-reference.json")).unwrap(),
            )
            .unwrap();
            assert_eq!(reference["word_product_version"], "16.0.19127.20860");
            for fixture in reference["fixtures"].as_array().unwrap() {
                let name = fixture["name"].as_str().unwrap();
                let glyphs = fixture["glyphs"].as_array().unwrap();
                assert_eq!(glyphs.len(), 49 * 3 * 13);
                let bold = name.contains("-bold");
                let italic = name.contains("-italic");
                for (index, row) in glyphs.chunks_exact(13).enumerate() {
                    assert_eq!(
                        row.iter()
                            .map(|g| g[1].as_str().unwrap())
                            .collect::<String>(),
                        "BaseShiftTail"
                    );
                    let script = index % 3;
                    if script == 0 {
                        continue;
                    }
                    let size = 6.0 + (index / 3) as f32 / 2.0;
                    let expected =
                        (row[0][3].as_f64().unwrap() - row[4][3].as_f64().unwrap()).abs();
                    let actual = word_script_baseline_offset_for_style_pt(
                        size,
                        "Arial, sans-serif",
                        script == 1,
                        bold,
                        italic,
                    );
                    assert!(
                        (f64::from(actual) - expected).abs() <= 0.12,
                        "{name} {size} script={script}: {actual} vs {expected}"
                    );
                }
                faces += 1;
            }
        }
        assert_eq!(faces, 4);
        // Regular Arial has its own Mac reference. The other faces and styled
        // Arial still use the prior Mac policy.
        set_word_layout_platform(WordLayoutPlatform::Mac);
        for stack in ["Arial", "Calibri", "Century", "MS Mincho", "Yu Mincho"] {
            for half_points in 12..=60 {
                for superscript in [false, true] {
                    let size = half_points as f32 / 2.0;
                    let expected = word_script_baseline_offset_for_style_pt(
                        size,
                        stack,
                        superscript,
                        true,
                        false,
                    );
                    for (bold, italic) in
                        [(false, false), (true, false), (false, true), (true, true)]
                    {
                        if stack == "Arial" && !bold && !italic {
                            continue;
                        }
                        assert_eq!(
                            word_script_baseline_offset_for_style_pt(
                                size,
                                stack,
                                superscript,
                                bold,
                                italic
                            ),
                            expected
                        );
                    }
                }
            }
        }
        set_word_layout_platform(previous);
    }

    use super::*;

    #[test]
    fn unsnapped_at_least_respects_word_font_line_box() {
        set_word_layout_platform(WordLayoutPlatform::Mac);
        let spacing = Spacing {
            line: Some(12.0),
            line_rule: Some("atLeast".into()),
            ..Spacing::default()
        };
        // Word's Yu Mincho 12pt body advances 17.2pt with a 12pt minimum.
        let single = word_east_asian_font_line_height_pt("12.00pt 'Yu Mincho'");
        let actual = apply_word_font_proportional_line_height(12.0, Some(&spacing), false, single);
        assert!((actual - 17.197266).abs() < 0.001, "{actual}");
        assert!(word_font_lines_affect_line_height(
            false,
            Some(&spacing),
            false
        ));
        assert!(word_east_asian_font_metrics_apply(Some(&spacing), false));
        let sizing = WordProportionalLineSizing::new(Some(&spacing), false, true)
            .expect("minimum spacing must size each physical line from its fonts");
        let px = |pt: f64| pt * 96.0 / 72.0;
        assert!(
            (sizing.line_height_px(Some(px(17.197266)), px(24.0)) - px(17.197266)).abs() < 1e-5
        );
        assert_eq!(sizing.line_height_px(Some(px(10.0)), px(24.0)), px(12.0));
        assert_eq!(sizing.line_height_px(Some(px(30.0)), px(24.0)), px(30.0));
        assert_eq!(sizing.line_height_px(None, px(24.0)), px(24.0));
        let larger_minimum = Spacing {
            line: Some(24.0),
            ..spacing.clone()
        };
        assert_eq!(
            apply_word_font_proportional_line_height(24.0, Some(&larger_minimum), false, single),
            24.0
        );
        let exact = Spacing {
            line_rule: Some("exact".into()),
            ..spacing.clone()
        };
        assert_eq!(
            apply_word_font_proportional_line_height(12.0, Some(&exact), false, single),
            12.0
        );
        assert!(WordProportionalLineSizing::new(Some(&exact), false, true).is_none());
        assert!(WordProportionalLineSizing::new(Some(&spacing), true, true).is_none());
        assert!(WordProportionalLineSizing::new(Some(&spacing), false, false).is_none());
        set_word_layout_platform(WordLayoutPlatform::Windows);
        let windows = WordProportionalLineSizing::new(Some(&larger_minimum), false, true)
            .expect("Windows minimum lines use their own known font boxes");
        assert_eq!(windows.line_height_px(Some(px(14.0)), px(30.0)), px(24.0));
        assert!((windows.minimum_extra_above_px(px(14.0)) - px(10.0)).abs() < 1e-12);
        assert_eq!(windows.line_height_px(Some(px(28.0)), px(30.0)), px(28.0));
        assert_eq!(windows.minimum_extra_above_px(px(28.0)), 0.0);
        assert!(WordProportionalLineSizing::new(Some(&exact), false, true).is_none());
        assert!(WordProportionalLineSizing::new(Some(&spacing), true, true).is_none());
        assert!(WordProportionalLineSizing::new(Some(&spacing), false, false).is_none());
        assert!(WordProportionalLineSizing::new(None, false, true).is_none());
    }

    #[test]
    fn table_cell_doc_grid_drops_only_the_line_pitch_without_adjust_line_height() {
        let lines_and_chars = DocGrid {
            grid_type: Some("linesAndChars".into()),
            line_pitch: Some(18.0),
            char_space: Some(1.5),
        };
        assert_eq!(
            doc_grid_for_table_cells(None, false).map(|g| g.line_pitch),
            None
        );

        let kept = doc_grid_for_table_cells(Some(&lines_and_chars), true).unwrap();
        assert_eq!(kept.line_pitch, Some(18.0));
        assert!(doc_grid_has_active_line_grid(Some(&kept)));

        let cell = doc_grid_for_table_cells(Some(&lines_and_chars), false).unwrap();
        assert_eq!(cell.line_pitch, None);
        assert_eq!(cell.char_space, Some(1.5));
        assert!(!doc_grid_has_active_line_grid(Some(&cell)));
        assert!(doc_grid_has_active_char_grid(Some(&cell)));
        assert_eq!(
            resolve_line_height_points(10.5, None, Some(&cell), true, Some(600.0), None),
            resolve_line_height_points(10.5, None, None, true, Some(600.0), None),
        );
    }

    /// Word for Mac 16.118, 10pt: 9.84pt at 99%, 8.4375pt at 85%, 10.078pt at
    /// 101%. Yu Mincho and Meiryo UI take the scale as it is.
    #[test]
    fn mac_cuts_the_character_scale_of_a_fixed_face_to_a_128th() {
        for (scale, expected) in [(0.99, 9.84375), (0.85, 8.4375), (1.01, 10.078125)] {
            for family in ["ＭＳ 明朝", "MS Gothic"] {
                let advance = word_mac_scaled_advance_px(&format!("10pt '{family}'"), 10.0, scale);
                assert!(
                    (advance.unwrap() - expected).abs() < 1e-9,
                    "{family} {scale}"
                );
            }
            for family in ["游明朝", "Meiryo UI"] {
                assert_eq!(
                    word_mac_scaled_advance_px(&format!("10pt '{family}'"), 10.0, scale),
                    None
                );
            }
        }
    }

    #[test]
    fn word_fixed_pitch_faces_and_cells() {
        for family in [
            "ＭＳ 明朝",
            "MS 明朝",
            "MS Mincho",
            "'MS Mincho'",
            "ＭＳ明朝",
            "Mincho",
            "MS-Mincho",
            "ＭＳ ゴシック",
            "MS ゴシック",
            "MS Gothic",
            "ＭＳゴシック",
            "MS-Gothic",
        ] {
            assert!(is_word_monospace_family(family), "{family}");
        }
        for family in [
            "ＭＳ Ｐ明朝",
            "MS PMincho",
            "ＭＳ Ｐゴシック",
            "MS PGothic",
            "MS UI Gothic",
            "Yu Mincho",
        ] {
            assert!(!is_word_monospace_family(family), "{family}");
        }

        for (grapheme, cell) in [
            ("a", Some(0.5)),
            (" ", Some(0.5)),
            ("~", Some(0.5)),
            ("ｱ", Some(0.5)),
            ("ﾟ", Some(0.5)),
            ("あ", Some(1.0)),
            ("ー", Some(1.0)),
            ("・", Some(1.0)),
            ("漢", Some(1.0)),
            ("　", Some(1.0)),
            ("Ａ", Some(1.0)),
            ("㈱", Some(1.0)),
            ("￥", Some(1.0)),
            ("…", Some(1.0)),
            ("‐", Some(1.0)),
            ("“", Some(1.0)),
            ("’", Some(1.0)),
            ("×", Some(1.0)),
            ("°", Some(1.0)),
            ("§", Some(1.0)),
            ("π", Some(1.0)),
            ("Ω", Some(1.0)),
            ("Б", Some(1.0)),
            ("①", Some(1.0)),
            ("⑳", Some(1.0)),
            ("→", Some(1.0)),
            ("∈", Some(1.0)),
            ("─", Some(1.0)),
            ("●", Some(1.0)),
            ("♪", Some(1.0)),
            // Not in CP932, or only as an encode-only best fit.
            ("é", None),
            ("¢", None),
            ("−", None),
            ("‖", None),
            ("ς", None),
            ("\t", None),
            ("か\u{3099}", None),
            ("\u{30ff}", Some(1.0)),
            ("\u{3100}", None),
            ("\u{4dff}", None),
            ("\u{4e00}", Some(1.0)),
            ("\u{9fff}", Some(1.0)),
            ("\u{a000}", None),
            ("中\u{e0100}", None),
            ("AB", None),
        ] {
            assert_eq!(word_monospace_cell_em(grapheme), cell, "{grapheme:?}");
        }

        assert_eq!(
            word_monospace_em_px("10.50pt 'ＭＳ 明朝', 'MS Mincho', serif"),
            Some(14.0)
        );
        assert_eq!(
            word_monospace_em_px("bold 12.00pt 'MS Gothic', serif"),
            Some(16.0)
        );
        assert_eq!(
            word_monospace_em_px("10.50pt 'MS PMincho', 'MS Mincho'"),
            None
        );
        assert_eq!(
            word_monospace_advance_px("10.50pt 'MS Mincho'", "A"),
            Some(7.0)
        );
        assert_eq!(
            word_monospace_advance_px("10.50pt 'MS Mincho'", "字"),
            Some(14.0)
        );
        assert_eq!(word_monospace_advance_px("10.50pt 'MS Mincho'", "é"), None);
        assert_eq!(word_monospace_advance_px("10.50pt 'Century'", "A"), None);
    }

    /// [`CP932_DOUBLE_BYTE_SYMBOLS`] is exactly what decoding every
    /// double-byte Shift_JIS sequence yields outside the CJK ranges
    /// `word_monospace_cell_em` already matches, less the user-defined area.
    #[test]
    fn cp932_double_byte_symbols_match_the_decode_table() {
        let mut ranges = CP932_DOUBLE_BYTE_SYMBOLS.windows(2);
        assert!(
            ranges.all(|pair| pair[0].0 <= pair[0].1 && pair[0].1 + 1 < pair[1].0),
            "ranges must be sorted, disjoint and merged"
        );

        let in_cjk_ranges = |scalar: u32| {
            matches!(
                scalar,
                0x3000..=0x30FF
                    | 0x31F0..=0x31FF
                    | 0x3200..=0x33FF
                    | 0x3400..=0x4DBF
                    | 0x4E00..=0x9FFF
                    | 0xF900..=0xFAFF
                    | 0xFF01..=0xFF60
                    | 0xFFE0..=0xFFE6
                    | 0x20000..=0x2FFFD
            )
        };
        let decoded: std::collections::BTreeSet<u32> =
            super::monospace_tests::decoded_cp932_double_byte_scalars()
                .into_iter()
                .filter(|&scalar| !in_cjk_ranges(scalar))
                .collect();
        let table: std::collections::BTreeSet<u32> = CP932_DOUBLE_BYTE_SYMBOLS
            .iter()
            .flat_map(|&(start, end)| start..=end)
            .collect();
        assert_eq!(table, decoded);
        for scalar in decoded {
            let grapheme = char::from_u32(scalar).unwrap().to_string();
            assert_eq!(
                word_monospace_cell_em(&grapheme),
                Some(1.0),
                "U+{scalar:04X}"
            );
        }
    }

    #[test]
    fn preceding_after_crosses_only_section_starts_and_defers_context_checks() {
        let previous = word_layout_platform();
        for platform in [WordLayoutPlatform::Mac, WordLayoutPlatform::Windows] {
            set_word_layout_platform(platform);
            let calls = std::cell::Cell::new(0);
            let context = |section_start| {
                let calls = &calls;
                move || {
                    calls.set(calls.get() + 1);
                    section_start
                }
            };
            let trailing = Some((0, 0, 100.0, 13.333333));
            assert_eq!(
                resolve_preceding_body_spacing_after(trailing, 0, 0, 100.0, context(false)),
                13.333333
            );
            assert_eq!(
                resolve_preceding_body_spacing_after(None, 1, 0, 0.0, context(true)),
                0.0
            );
            assert_eq!(
                calls.get(),
                0,
                "continuity and missing snapshots need no query"
            );
            assert_eq!(
                resolve_preceding_body_spacing_after(trailing, 1, 0, 0.0, context(false)),
                0.0
            );
            assert_eq!(
                resolve_preceding_body_spacing_after(trailing, 1, 0, 0.0, context(true)),
                13.333333
            );
            assert_eq!(calls.get(), 2);
        }
        set_word_layout_platform(previous);
    }

    #[test]
    fn noto_sans_circle_keeps_original_word_pdf_advance() {
        let evidence: serde_json::Value = serde_json::from_str(include_str!(
            "../../../tests/word-oracle/mac-noto-circle-advance.json"
        ))
        .unwrap();
        assert_eq!(evidence["units_per_em"], 2048);
        assert_eq!(evidence["advance_units"], 1237);
        for size in [6.0, 10.5, 12.0, 24.0, 72.0] {
            let descriptor = format!("{size}pt 'Noto Sans', sans-serif");
            let expected = size * 96.0 / 72.0 * 1237.0 / 2048.0;
            assert_eq!(
                word_observed_unicode_advance_px(&descriptor, "○"),
                Some(expected)
            );
        }
        for descriptor in [
            "bold 10.5pt 'Noto Sans'",
            "italic 10.5pt 'Noto Sans'",
            "10.5pt 'Noto Sans JP'",
            "10.5pt 'MS Mincho'",
            "10.5pt 'Unknown Sans'",
        ] {
            assert_eq!(word_observed_unicode_advance_px(descriptor, "○"), None);
        }
        for glyph in ["●", "◯", "〇", "○○"] {
            assert_eq!(
                word_observed_unicode_advance_px("10.5pt 'Noto Sans'", glyph),
                None
            );
        }
    }

    #[test]
    fn windows_geometric_substitution_is_limited_to_missing_high_ansi_glyphs() {
        let advance = word_windows_courier_symbol_advance_px;
        for font in ["10.5pt Calibri", "10.5pt 'Aptos', 'MS Gothic'"] {
            for symbol in ["■", "▲", "▼", "◘", "◙"] {
                assert_eq!(advance(symbol, font), Some(14.0 * 1229.0 / 2048.0));
            }
            for symbol in ["●", "○", "□", "◆", "■■", "A"] {
                assert_eq!(advance(symbol, font), None);
            }
        }
        for font in ["10.5pt Arial", "10.5pt 'Times New Roman'", "10.5pt Cambria"] {
            assert_eq!(advance("■", font), None);
        }
    }

    #[test]
    fn calibri_bold_em_dash_uses_original_pdf_hmtx_without_extending_other_faces() {
        let expected = 15.0 * 96.0 / 72.0 * 1854.0 / 2048.0;
        assert_eq!(
            word_observed_unicode_advance_px("bold 15.00pt Calibri", "—"),
            Some(expected)
        );
        for descriptor in [
            "15.00pt Calibri",
            "italic bold 15.00pt Calibri",
            "bold 15.00pt Arial",
        ] {
            assert_eq!(word_observed_unicode_advance_px(descriptor, "—"), None);
        }
        assert_eq!(
            word_observed_unicode_advance_px("bold 15.00pt Calibri", "–"),
            None
        );
    }

    #[test]
    fn mac_litigation_faces_use_observed_font_advances() {
        set_word_layout_platform(WordLayoutPlatform::Mac);
        let font = "12.00pt 'Yu Mincho'";
        assert_eq!(
            word_observed_unicode_advance_px("12.00pt 'Cambria Math'", "△"),
            Some(1482.0 / 128.0)
        );
        assert_eq!(
            word_ascii_metrics("italic 12.00pt Aptos")
                .unwrap()
                .advance_px(b'1'),
            Some(1094.0 / 128.0)
        );
        assert_eq!(
            word_observed_unicode_advance_px(font, "\u{a0}"),
            Some(532.0 / 128.0)
        );
        assert_eq!(
            word_observed_unicode_advance_px("12.00pt 'Yu Gothic Light'", "\u{a0}"),
            Some(584.0 / 128.0)
        );
    }

    #[test]
    fn windows_body_before_spacing_is_omitted_at_a_flow_start_unless_retained() {
        // Word 16.0.19127.20936: a 24pt-before paragraph that a full page
        // moves to page 2 sits at the top margin; the first paragraph of a
        // section and the text after a paragraph's own leading page break
        // sit 24pt below it.
        assert_eq!(
            resolve_windows_body_paragraph_spacing_before(32.0, 0.0, true, false),
            0.0
        );
        assert_eq!(
            resolve_windows_body_paragraph_spacing_before(32.0, 0.0, true, true),
            32.0
        );
        // Below other content the gap collapses against the preceding after.
        assert_eq!(
            resolve_windows_body_paragraph_spacing_before(32.0, 8.0, false, false),
            24.0
        );
    }

    #[test]
    fn mac_body_before_spacing_preserves_section_and_inline_break_contracts() {
        set_word_layout_platform(WordLayoutPlatform::Mac);
        assert_eq!(
            resolve_body_paragraph_spacing_before(32.0, 0.0, true, false, false),
            0.0
        );
        assert_eq!(
            resolve_body_paragraph_spacing_before(32.0, 0.0, true, true, false),
            32.0
        );
        assert_eq!(
            resolve_body_paragraph_spacing_before(32.0, 0.0, true, false, true),
            32.0
        );
        assert_eq!(
            resolve_body_paragraph_spacing_before(32.0, 8.0, false, false, false),
            24.0
        );
        set_word_layout_platform(WordLayoutPlatform::Windows);
        assert_eq!(
            resolve_body_paragraph_spacing_before(32.0, 8.0, true, false, false),
            24.0
        );
    }

    #[test]
    fn grid_multiplies_the_pitch_instead_of_the_font_box() {
        let previous = word_layout_platform();
        let grid = doc_grid("lines", Some(15.6), None);
        let px = |pt: f64| pt * 96.0 / 72.0;
        let sizing = |line: f32| {
            let spacing = Spacing {
                line: Some(line),
                line_rule: Some("auto".into()),
                ..Spacing::default()
            };
            WordGridLineSizing::new(Some(&spacing), true, Some(&grid), Some(648.0)).unwrap()
        };
        set_word_layout_platform(WordLayoutPlatform::Windows);
        // 12pt Times New Roman is 13.8pt and 24pt is 27.6pt.
        // A 312-twip grid pitch is truncated to 63,897 Word units
        // before either the line multiple or the line count is applied.
        let pitch = 63_897.0 / 4096.0;
        for (line, single_pt, pitches) in [
            (1.0, 13.8, 1.0),
            (1.15, 13.8, 1.15),
            (1.5, 13.8, 1.5),
            (2.0, 13.8, 2.0),
            (0.8, 13.8, 1.0),
            (1.5, 27.6, 2.0),
            (1.15, 27.6, 2.0),
        ] {
            let actual = sizing(line).line_height_px(Some(px(single_pt)), 40.0);
            assert!(
                (actual - px(pitches * pitch)).abs() < 1e-4,
                "{line} x {single_pt}: {actual}"
            );
        }
        set_word_layout_platform(WordLayoutPlatform::Mac);
        for (line, single_pt, expected_pt) in [(1.15, 14.27, 17.94), (1.5, 13.8, 23.4)] {
            let mac = sizing(line).line_height_px(Some(px(single_pt)), 40.0);
            assert!((mac - px(expected_pt)).abs() < 1e-4, "{line}: {mac}");
        }
        set_word_layout_platform(previous);
    }

    #[test]
    fn zero_auto_line_spacing_collapses_on_both_platforms() {
        use super::*;
        let previous = word_layout_platform();
        let spacing = |line: f32, rule: &str| Spacing {
            line: Some(line),
            line_rule: Some(rule.into()),
            ..Spacing::default()
        };
        let (auto, exact) = (spacing(0.0, "auto"), spacing(0.0, "exact"));
        set_word_layout_platform(WordLayoutPlatform::Windows);
        assert!(word_lines_have_no_height(Some(&auto)));
        assert!(word_lines_have_no_height(Some(&Spacing {
            line: Some(0.0),
            ..Spacing::default()
        })));
        assert!(!word_lines_have_no_height(Some(&exact)));
        assert!(!word_lines_have_no_height(Some(&spacing(0.0, "atLeast"))));
        assert!(!word_lines_have_no_height(Some(&spacing(
            1.0 / 240.0,
            "auto"
        ))));
        assert!(!word_line_spacing_is_exact(Some(&exact)));
        set_word_layout_platform(WordLayoutPlatform::Mac);
        assert!(word_lines_have_no_height(Some(&auto)));
        assert!(!word_lines_have_no_height(Some(&spacing(0.05, "auto"))));
        assert!(!word_line_spacing_is_exact(Some(&exact)));
        assert!(word_line_spacing_is_exact(Some(&spacing(5.0, "exact"))));
        set_word_layout_platform(previous);
    }

    #[test]
    fn mac_grid_sizes_each_lines_face_instead_of_the_paragraph_maximum() {
        set_word_layout_platform(WordLayoutPlatform::Mac);
        let grid = doc_grid("linesAndChars", Some(14.95), Some(3.0));
        let sizing = WordGridLineSizing::new(None, true, Some(&grid), Some(650.0)).unwrap();
        // numbering-restart's MS Mincho first line uses one grid step;
        // the following Yu Gothic line needs two, in the same paragraph.
        for (face, steps) in [("11.00pt MS Mincho", 1.0), ("11.00pt Yu Gothic", 2.0)] {
            let single =
                word_east_asian_font_line_height_pt(face).map(|pt| f64::from(pt) * 96.0 / 72.0);
            let actual = sizing.line_height_px(single, 29.9 * 96.0 / 72.0);
            assert!(
                (actual - 14.95 * steps * 96.0 / 72.0).abs() < 1e-5,
                "{face}: {actual}"
            );
        }
        assert_eq!(sizing.line_height_px(None, 40.0), 40.0);
        assert_eq!(sizing.line_height_px(Some(f64::NAN), 40.0), 40.0);
        let tiny = doc_grid("lines", Some(5.0), None);
        let effective = WordGridLineSizing::new(None, true, Some(&tiny), Some(610.0)).unwrap();
        assert!((effective.line_height_px(Some(18.0), 40.0) - 20.0 * 96.0 / 72.0).abs() < 1e-5);
        let exact = Spacing {
            line: Some(12.0),
            line_rule: Some("exact".into()),
            ..Spacing::default()
        };
        assert!(WordGridLineSizing::new(Some(&exact), true, Some(&grid), Some(650.0)).is_none());
        assert!(WordGridLineSizing::new(None, false, Some(&grid), Some(650.0)).is_none());
        set_word_layout_platform(WordLayoutPlatform::Windows);
        assert!(WordGridLineSizing::new(None, true, Some(&grid), Some(650.0)).is_some());
    }

    /// Word for Mac 16.114 atLeast probe (18pt `lines` grid, 10.5pt MS
    /// Mincho): an atLeast line is as tall as its value or the auto grid line,
    /// whichever is taller, without rounding up to whole grid steps, and the
    /// extra sits above an auto line's text.
    #[test]
    fn mac_grid_at_least_line_takes_its_value_above_the_auto_grid_line() {
        set_word_layout_platform(WordLayoutPlatform::Mac);
        let grid = doc_grid("lines", Some(18.0), None);
        let px = |pt: f64| pt * 96.0 / 72.0;
        let single =
            word_east_asian_font_line_height_pt("10.50pt MS Mincho").map(|pt| px(f64::from(pt)));
        for (value, expected) in [(12.0_f32, 18.0), (20.0, 20.0), (30.0, 30.0)] {
            let spacing = Spacing {
                line: Some(value),
                line_rule: Some("atLeast".into()),
                ..Spacing::default()
            };
            let resolved = resolve_line_height_points(
                10.5,
                Some(&spacing),
                Some(&grid),
                true,
                Some(700.0),
                None,
            );
            assert!(
                (f64::from(resolved) - expected).abs() < 1e-4,
                "{value}: {resolved}"
            );
            let sizing = WordGridLineSizing::new(Some(&spacing), true, Some(&grid), Some(700.0))
                .expect("atLeast lines are sized on the grid");
            assert!(
                (sizing.line_height_px(single, 0.0) - px(expected)).abs() < 1e-4,
                "{value}"
            );
            assert!(
                (sizing.extra_above_px(single) - px(expected - 18.0)).abs() < 1e-4,
                "{value}"
            );
        }
        set_word_layout_platform(WordLayoutPlatform::Windows);
    }

    #[test]
    fn missing_faces_take_the_line_of_the_face_that_replaces_them() {
        let previous = word_layout_platform();
        for platform in [WordLayoutPlatform::Windows, WordLayoutPlatform::Mac] {
            set_word_layout_platform(platform);
            for (missing, replacement) in [
                ("Liberation Serif", "Times New Roman"),
                ("Noto Sans CJK JP", "MS Mincho"),
            ] {
                let metrics = |family| word_font_vertical_metrics_px(&format!("12pt '{family}'"));
                assert!(metrics(missing).is_some(), "{missing}");
                assert_eq!(
                    metrics(missing),
                    metrics(replacement),
                    "{platform:?} {missing}"
                );
            }
        }
        set_word_layout_platform(previous);
    }

    #[test]
    fn zero_at_least_line_leaves_the_line_grid_on_both_platforms() {
        let grid = doc_grid("lines", Some(18.0), None);
        let char_grid = doc_grid("linesAndChars", Some(18.0), Some(0.0));
        let properties = |line| ParagraphProperties {
            spacing: Some(Spacing {
                line: Some(line),
                line_rule: Some("atLeast".into()),
                ..Spacing::default()
            }),
            ..ParagraphProperties::default()
        };
        let previous = word_layout_platform();
        for (platform, line, grid, expected) in [
            (WordLayoutPlatform::Mac, 0.0, &grid, false),
            (WordLayoutPlatform::Mac, 12.0, &grid, true),
            (WordLayoutPlatform::Mac, 0.0, &char_grid, true),
            (WordLayoutPlatform::Windows, 0.0, &grid, false),
            (WordLayoutPlatform::Windows, 0.05, &grid, true),
            (WordLayoutPlatform::Windows, 0.0, &char_grid, true),
        ] {
            set_word_layout_platform(platform);
            let snaps = resolve_paragraph_snap_to_grid(Some(&properties(line)), true, Some(grid));
            assert_eq!(snaps, expected, "{platform:?} {line}");
            let minimum = word_minimum_line_height_pt(properties(line).spacing.as_ref());
            assert_eq!(minimum, Some(line), "{platform:?} {line}");
        }
        set_word_layout_platform(previous);
    }

    #[test]
    fn grid_centred_at_least_line_takes_the_word_font_box() {
        // The atLeast probe sets a 12pt atLeast line on the same baseline as an
        // auto one on an 18pt grid: both are centred with Word's font box.
        // Unsnapped minimum lines also use that box on both Word platforms;
        // the independent Windows minimum-line originals retain those origins.
        let at_least = Spacing {
            line: Some(12.0),
            line_rule: Some("atLeast".into()),
            ..Spacing::default()
        };
        let exact = Spacing {
            line_rule: Some("exact".into()),
            ..at_least.clone()
        };
        let previous = word_layout_platform();
        for platform in [WordLayoutPlatform::Mac, WordLayoutPlatform::Windows] {
            set_word_layout_platform(platform);
            assert!(word_east_asian_font_metrics_apply_on_grid(
                Some(&at_least),
                true,
                true
            ));
            assert!(word_east_asian_font_metrics_apply_on_grid(
                Some(&at_least),
                true,
                false
            ));
            assert!(!word_east_asian_font_metrics_apply_on_grid(
                Some(&exact),
                true,
                true
            ));
            assert_eq!(
                word_east_asian_font_metrics_apply_on_grid(None, true, false),
                word_east_asian_font_metrics_apply(None, true)
            );
        }
        set_word_layout_platform(previous);
    }

    fn bordered(space: u32, indent_left: Option<f32>) -> ParagraphProperties {
        let edge = BorderEdge {
            val: Some("single".to_string()),
            size_eighths: Some(8),
            space: Some(space),
            color: None,
            theme_color: None,
        };
        ParagraphProperties {
            borders: Some(jade_docx_reader::document::ParagraphBorders {
                top: Some(edge.clone()),
                bottom: Some(edge),
                ..Default::default()
            }),
            indent: indent_left.map(|left| jade_docx_reader::document::Indent {
                left: Some(left),
                ..Default::default()
            }),
            ..Default::default()
        }
    }

    #[test]
    fn postscript_requests_use_the_resolved_face_line_box() {
        let previous = word_layout_platform();
        for platform in [WordLayoutPlatform::Windows, WordLayoutPlatform::Mac] {
            set_word_layout_platform(platform);
            for alias in ["MS-Mincho", "MS-Gothic"] {
                // Select the effective CJK face before its metrics lookup.
                // Generic requested-family line metrics retain their path.
                assert_eq!(word_east_asian_font_vertical_units(alias), None);
            }
        }
        set_word_layout_platform(previous);
    }

    #[test]
    fn mincho_takes_ms_mincho_line_box() {
        assert_eq!(
            word_east_asian_font_vertical_units("Mincho"),
            word_east_asian_font_vertical_units("ＭＳ 明朝")
        );
        assert!(word_east_asian_font_vertical_units("Mincho").is_some());
    }

    #[test]
    fn paragraph_border_extent_is_space_plus_width() {
        let properties = bordered(4, None);
        let borders = properties.borders.as_ref().unwrap();
        assert_eq!(word_paragraph_border_extent_pt(borders.top.as_ref()), 5.0);
        assert_eq!(word_paragraph_border_extent_pt(None), 0.0);
        let between = BorderEdge {
            val: Some("single".to_string()),
            size_eighths: Some(8),
            space: Some(2),
            color: None,
            theme_color: None,
        };
        assert_eq!(word_paragraph_between_border_extent_pt(Some(&between)), 5.0);
        let nil = BorderEdge {
            val: Some("nil".to_string()),
            ..between
        };
        assert_eq!(word_paragraph_border_extent_pt(Some(&nil)), 0.0);
    }

    #[test]
    fn paragraphs_share_border_box_only_with_same_borders_and_indents() {
        let boxed = bordered(4, None);
        assert!(word_paragraphs_share_border_box(Some(&boxed), Some(&boxed)));
        assert!(!word_paragraphs_share_border_box(
            Some(&boxed),
            Some(&bordered(4, Some(36.0)))
        ));
        assert!(!word_paragraphs_share_border_box(
            Some(&boxed),
            Some(&bordered(6, None))
        ));
        let plain = ParagraphProperties::default();
        assert!(!word_paragraphs_share_border_box(
            Some(&plain),
            Some(&plain)
        ));
        assert!(!word_paragraphs_share_border_box(Some(&boxed), None));
    }

    #[test]
    fn borders_that_leave_no_mark_make_no_box() {
        use jade_docx_reader::document::ParagraphBorders;
        let with_top = |val: &str, space| ParagraphProperties {
            borders: Some(ParagraphBorders {
                top: Some(BorderEdge {
                    val: Some(val.to_string()),
                    space,
                    ..BorderEdge::default()
                }),
                ..ParagraphBorders::default()
            }),
            ..ParagraphProperties::default()
        };
        let share = |properties: &ParagraphProperties| {
            word_paragraphs_share_border_box(Some(properties), Some(properties))
        };
        assert!(!share(&with_top("nil", None)));
        assert!(!share(&with_top("none", Some(0))));
        assert!(share(&with_top("none", Some(4))));
        assert!(share(&with_top("single", None)));
    }

    fn doc_grid(grid_type: &str, line_pitch: Option<f32>, char_space: Option<f32>) -> DocGrid {
        DocGrid {
            grid_type: Some(grid_type.to_string()),
            line_pitch,
            char_space,
        }
    }

    #[test]
    fn default_and_legacy_none_doc_grid_types_are_inactive() {
        for grid_type in ["default", "none"] {
            let grid = doc_grid(grid_type, Some(24.0), Some(1.0));
            assert!(!doc_grid_has_active_line_grid(Some(&grid)));
            assert!(!doc_grid_has_active_char_grid(Some(&grid)));
        }
    }

    #[test]
    fn windows_explicit_snap_needs_a_section_grid() {
        let previous = word_layout_platform();
        set_word_layout_platform(WordLayoutPlatform::Windows);
        for default in [false, true] {
            assert!(!resolve_effective_snap_to_grid(Some(true), default, None));
            let active = DocGrid {
                grid_type: Some("lines".into()),
                line_pitch: Some(18.0),
                char_space: None,
            };
            assert!(resolve_effective_snap_to_grid(
                Some(true),
                default,
                Some(&active)
            ));
            assert!(!resolve_effective_snap_to_grid(
                Some(false),
                default,
                Some(&active)
            ));
        }
        set_word_layout_platform(previous);
    }

    #[test]
    fn missing_doc_grid_type_with_line_pitch_only_is_inactive() {
        let grid = DocGrid {
            grid_type: None,
            line_pitch: Some(5.0),
            char_space: None,
        };
        assert!(!doc_grid_has_active_line_grid(Some(&grid)));
        assert!(!resolve_effective_snap_to_grid(None, false, Some(&grid)));
        assert!(!resolve_effective_snap_to_grid(None, true, Some(&grid)));
    }

    #[test]
    fn missing_doc_grid_type_does_not_activate_saved_grid_settings() {
        let previous = word_layout_platform();
        for platform in [WordLayoutPlatform::Mac, WordLayoutPlatform::Windows] {
            set_word_layout_platform(platform);
            for pitch in [5.0, 18.0, 24.0] {
                let grid = DocGrid {
                    grid_type: None,
                    line_pitch: Some(pitch),
                    char_space: Some(1.5),
                };
                assert!(!doc_grid_has_active_line_grid(Some(&grid)));
                assert!(!resolve_effective_snap_to_grid(None, false, Some(&grid)));
                assert!(!resolve_effective_snap_to_grid(None, true, Some(&grid)));
            }
            assert!(doc_grid_has_active_line_grid(Some(&doc_grid(
                "lines",
                Some(24.0),
                None
            ))));
        }
        set_word_layout_platform(previous);
    }

    #[test]
    fn effective_snap_to_grid_defaults_on_when_grid_exists() {
        let grid = doc_grid("lines", Some(24.0), None);
        assert!(resolve_effective_snap_to_grid(None, false, Some(&grid)));
        assert!(resolve_effective_snap_to_grid(None, true, Some(&grid)));
        assert!(!resolve_effective_snap_to_grid(
            Some(false),
            false,
            Some(&grid)
        ));
    }

    #[test]
    fn default_doc_grid_does_not_enable_snap_by_itself() {
        let grid = doc_grid("default", Some(5.0), Some(1.5));
        assert!(!resolve_effective_snap_to_grid(None, false, Some(&grid)));
        assert!(!resolve_effective_snap_to_grid(
            Some(true),
            true,
            Some(&grid)
        ));
    }

    #[test]
    fn mac_tall_font_line_uses_whole_document_grid_steps() {
        set_word_layout_platform(WordLayoutPlatform::Mac);
        let grid = doc_grid("lines", Some(18.0), None);
        // Word's 18pt grid puts 14pt MS Mincho in two grid steps: its
        // single line is 18.15625pt. The scroll-offset heading baseline is
        // 122.205pt, about nine points lower than a one-step line.
        for (size, expected) in [(10.5, 18.0), (14.0, 36.0), (16.0, 36.0)] {
            let descriptor = format!("{size:.2}pt 'MS Mincho'");
            let single = word_east_asian_font_line_height_pt(&descriptor);
            let height =
                resolve_line_height_points(size, None, Some(&grid), true, Some(650.0), single);
            assert!(
                (height - expected).abs() < 1e-5,
                "{size}: {height} vs {expected}"
            );
        }
        let exact = Spacing {
            line: Some(12.0),
            line_rule: Some("exact".into()),
            ..Spacing::default()
        };
        assert_eq!(
            resolve_line_height_points(
                16.0,
                Some(&exact),
                Some(&grid),
                true,
                Some(650.0),
                Some(20.75)
            ),
            12.0
        );
        set_word_layout_platform(WordLayoutPlatform::Windows);
        let height =
            resolve_line_height_points(16.0, None, Some(&grid), true, Some(650.0), Some(20.75));
        assert!((height - 20.75).abs() < 1e-5);
    }

    #[test]
    fn line_pitch_applies_to_auto_spacing_with_active_grid() {
        let grid = doc_grid("lines", Some(24.0), None);
        let line_height = resolve_line_height_points(10.0, None, Some(&grid), true, None, None);
        assert!((line_height - 24.0).abs() < 1e-6);
    }

    #[test]
    fn exact_spacing_overrides_doc_grid_pitch() {
        let grid = doc_grid("lines", Some(24.0), None);
        let spacing = Spacing {
            line: Some(12.0),
            line_rule: Some("exact".to_string()),
            ..Spacing::default()
        };
        let line_height =
            resolve_line_height_points(10.0, Some(&spacing), Some(&grid), true, None, None);
        assert!((line_height - 12.0).abs() < 1e-6);
    }

    #[test]
    fn short_grid_pitches_use_the_platform_line_rule() {
        let grid = doc_grid("lines", Some(5.0), Some(1.5));
        assert!(resolve_effective_snap_to_grid(None, false, Some(&grid)));
        set_word_layout_platform(WordLayoutPlatform::Mac);
        let line_height =
            resolve_line_height_points(10.5, None, Some(&grid), true, Some(607.7), None);
        assert!((line_height - (607.7 / 30.5)).abs() < 0.05);
        set_word_layout_platform(WordLayoutPlatform::Windows);
        // MS Mincho 10.5pt needs three 5pt pitches in Windows Word.
        let sizing = WordGridLineSizing::new(None, true, Some(&grid), Some(607.7)).unwrap();
        assert_eq!(sizing.line_height_px(Some(14.0 * 332.0 / 256.0), 0.0), 20.0);
        let mut missing = grid;
        missing.line_pitch = None;
        let section = section_doc_grid(&missing);
        let implicit = WordGridLineSizing::new(None, true, Some(&section), Some(607.7)).unwrap();
        let single = 14.0 * 332.0 / 256.0;
        assert!((implicit.line_height_px(Some(single), 0.0) * 0.75 - 13.646484375).abs() < 1e-8);
        let cell = doc_grid_for_table_cells(Some(&section), false);
        assert!(WordGridLineSizing::new(None, true, cell.as_ref(), Some(607.7)).is_none());
    }

    #[test]
    fn implicit_line_box_is_ignored_without_grid_snap() {
        let line_height = resolve_line_height_points(10.5, None, None, false, None, Some(15.0));
        assert_eq!(line_height, 10.5 * WORD_DEFAULT_LINE_SPACING_MULTIPLIER);
    }

    #[test]
    fn synthetic_bold_size_prefix_skips_only_the_original_empty_style_scan() {
        set_word_layout_platform(WordLayoutPlatform::Mac);
        for descriptor in [
            "10.50pt '游明朝'",
            "10.50pt\t'游明朝'",
            "0pt bold '游明朝'",
            "700pt '游明朝'",
            "10.50pt",
        ] {
            assert!(!synthetic_bold_descriptor_needs_style_scan(descriptor));
            assert_eq!(word_synthetic_bold_extra_advance_px(descriptor), 0.0);
        }
        for (descriptor, expected) in [
            ("bold 10.50pt '游明朝'", 0.28),
            ("700 10.50pt '游明朝'", 0.28),
            ("bold\u{2003}10.50pt '游明朝'", 0.28),
            ("10.50pt\u{2003}bold '游明朝'", 0.0),
            ("\t10.50pt '游明朝'", 0.0),
            ("italic 10.50pt '游明朝'", 0.0),
            ("800 10.50pt '游明朝'", 0.0),
            ("not a font", 0.0),
        ] {
            assert!(synthetic_bold_descriptor_needs_style_scan(descriptor));
            assert!((word_synthetic_bold_extra_advance_px(descriptor) - expected).abs() < 1e-9);
        }
        set_word_layout_platform(WordLayoutPlatform::Windows);
        assert_eq!(
            word_synthetic_bold_extra_advance_px("bold 10.50pt '游明朝'"),
            0.0
        );
    }

    #[test]
    fn word_for_mac_widens_synthetic_bold_only() {
        let bold_yu = "bold 10.50pt '游明朝', 'Yu Mincho', serif";
        assert_eq!(word_synthetic_bold_extra_advance_px(bold_yu), 0.0);
        set_word_layout_platform(WordLayoutPlatform::Mac);
        assert!((word_synthetic_bold_extra_advance_px(bold_yu) - 0.28).abs() < 1e-9);
        assert!(
            (word_synthetic_bold_extra_advance_px("bold 16.00pt 'ＭＳ 明朝'")
                - 16.0 * 4.0 / 3.0 * 0.02)
                .abs()
                < 1e-9
        );
        assert_eq!(
            word_synthetic_bold_extra_advance_px("10.50pt '游明朝'"),
            0.0
        );
        // Word for Mac ships Century without a bold face: scroll-offset-repro's
        // bold 14pt `第12章` digits are 8.07pt apart, 7.79pt + 1/50 em.
        assert!(
            (word_synthetic_bold_extra_advance_px("bold 14.00pt 'Century'")
                - 14.0 * 4.0 / 3.0 * 0.02)
                .abs()
                < 1e-9
        );
        // Times New Roman and Yu Gothic have real bold faces.
        assert_eq!(
            word_synthetic_bold_extra_advance_px("bold 10.50pt 'Times New Roman'"),
            0.0
        );
        assert_eq!(
            word_synthetic_bold_extra_advance_px("bold 10.50pt '游ゴシック'"),
            0.0
        );
        set_word_layout_platform(WordLayoutPlatform::Windows);
    }

    #[test]
    fn note_rules_use_the_document_font_slot_without_inventing_text() {
        use jade_docx_reader::document::NoteSeparatorKind;
        let mut run: Run = serde_json::from_value(serde_json::json!({
            "text": "", "properties": null, "image": null,
            "text_box": null, "field": null
        }))
        .unwrap();
        assert_eq!(run.note_separator, None, "old run JSON remains valid");
        assert_eq!(run_font_slots(&run, true), (false, false));
        for kind in [
            NoteSeparatorKind::Separator,
            NoteSeparatorKind::ContinuationSeparator,
        ] {
            run.note_separator = Some(kind);
            assert_eq!(run_font_slots(&run, false), (true, false));
            assert_eq!(run_font_slots(&run, true), (false, true));
            run.text = "A".into();
            assert_eq!(run_font_slots(&run, true), (true, true));
            run.text.clear();
        }
        assert!(run.text.is_empty());
    }

    #[test]
    fn doc_grid_line_unit_pitch_needs_an_active_line_grid() {
        set_word_layout_platform(WordLayoutPlatform::Mac);
        for (grid_type, expected) in [
            ("lines", Some(18.0)),
            ("linesAndChars", Some(18.0)),
            ("snapToChars", Some(18.0)),
            ("default", None),
        ] {
            let grid = doc_grid(grid_type, Some(18.0), None);
            assert_eq!(
                doc_grid_line_unit_pitch_pt(Some(&grid), Some(650.0)),
                expected,
                "{grid_type}"
            );
        }
        let untyped = DocGrid {
            line_pitch: Some(18.0),
            ..DocGrid::default()
        };
        assert_eq!(
            doc_grid_line_unit_pitch_pt(Some(&untyped), Some(650.0)),
            None
        );
        assert_eq!(doc_grid_line_unit_pitch_pt(None, Some(650.0)), None);
        set_word_layout_platform(WordLayoutPlatform::Windows);
    }

    #[test]
    fn arial_unicode_bold_gets_synthetic_advance_on_mac() {
        set_word_layout_platform(WordLayoutPlatform::Mac);
        let bold = "bold 12.00pt 'Arial Unicode MS', 'Arial', sans-serif";
        for bold in [bold, "bold 12.00pt 'SimSun'", "bold 12.00pt 'Nova Mono'"] {
            assert!((word_synthetic_bold_extra_advance_px(bold) - 0.32).abs() < 1e-9);
        }
        assert_eq!(
            word_synthetic_bold_extra_advance_px("12.00pt 'Arial Unicode MS'"),
            0.0
        );
        set_word_layout_platform(WordLayoutPlatform::Windows);
        assert_eq!(word_synthetic_bold_extra_advance_px(bold), 0.0);
    }

    #[test]
    fn arial_unicode_east_asian_line_uses_the_requested_mac_font_box() {
        set_word_layout_platform(WordLayoutPlatform::Mac);
        let descriptor = "12.00pt 'Arial Unicode MS', 'Arial', sans-serif";
        // rich-paste-cr's source selects this East Asian face at 12pt. The
        // unchanged Word PDF subset and macOS font both have hhea 2189/-555
        // and 2048 units/em. The existing rounded half-leading is 412 units.
        assert_eq!(
            word_east_asian_font_vertical_units("Arial Unicode MS"),
            Some((2189.0, 555.0, 2048.0))
        );
        assert_eq!(
            word_east_asian_font_line_height_pt(descriptor),
            Some(20.90625)
        );
        let (ascent, descent) = word_east_asian_font_vertical_metrics_px(descriptor).unwrap();
        assert!((ascent * 0.75 - 15.240234375).abs() < 1e-9);
        assert!((descent * 0.75 - 5.666015625).abs() < 1e-9);
        assert_eq!(
            word_empty_paragraph_line_height_pt("12.00pt 'Times New Roman'"),
            Some(13.798828)
        );
        set_word_layout_platform(WordLayoutPlatform::Windows);
        assert_eq!(
            word_east_asian_font_vertical_units("Arial Unicode MS"),
            None
        );
        assert_eq!(
            word_east_asian_font_vertical_units("Unregistered CJK face"),
            None
        );
    }

    #[test]
    fn scaled_yu_text_takes_its_win_box_on_mac() {
        let height = |descriptor: &str, scale| {
            let (ascent, descent) =
                word_scaled_font_vertical_metrics_px(descriptor, scale).unwrap();
            (ascent + descent) * 0.75
        };
        let close = |actual: f64, expected: f64| {
            assert!((actual - expected).abs() < 0.005, "{actual} {expected}");
        };
        set_word_layout_platform(WordLayoutPlatform::Mac);
        for face in ["10pt '游明朝'", "10pt 'Yu Gothic'"] {
            close(height(face, None), 14.331);
            close(height(face, Some(100.0)), 14.331);
            close(height(face, Some(85.0)), 16.729);
            close(height(face, Some(150.0)), 16.729);
        }
        close(height("10pt 'ＭＳ 明朝'", Some(85.0)), 12.969);
        set_word_layout_platform(WordLayoutPlatform::Windows);
        close(height("10pt '游明朝'", None), 16.729);
        close(height("10pt '游明朝'", Some(85.0)), 16.729);
    }

    #[test]
    fn empty_paragraph_takes_its_mark_latin_font_line() {
        let tnr = word_empty_paragraph_line_height_pt("10.50pt 'Times New Roman', serif")
            .expect("Times New Roman metrics");
        assert!((tnr - 12.07).abs() < 0.01, "{tnr}");
        assert_eq!(
            word_empty_paragraph_line_height_pt("10.50pt 'Noto Serif'"),
            None
        );
    }

    #[test]
    fn word_latin_font_line_follows_the_requested_face() {
        // Word for Mac 16.113 single-spaced pitches, quantized to 0.24pt.
        for (descriptor, word_pt) in [
            ("11.00pt Calibri, sans-serif", 13.44),
            ("11.00pt Cambria, serif", 12.88),
            ("11.00pt Arial, sans-serif", 12.64),
            ("11.00pt 'Times New Roman', serif", 12.64),
            ("12.00pt Century, serif", 14.40),
        ] {
            let height = word_latin_font_line_height_pt(descriptor).expect(descriptor);
            assert!((height - word_pt).abs() < 0.13, "{descriptor}: {height}");
        }
        let windows_aptos =
            word_latin_font_line_height_pt("11.00pt Aptos").expect("Aptos on Windows");
        set_word_layout_platform(WordLayoutPlatform::Mac);
        let aptos = word_latin_font_line_height_pt("11.00pt Aptos").expect("Aptos on Mac");
        set_word_layout_platform(WordLayoutPlatform::Windows);
        assert!((aptos - 13.44).abs() < 0.13, "{aptos}");
        assert_eq!(windows_aptos, aptos);
    }

    #[test]
    fn aptos_display_preserves_mac_metrics_and_matches_windows_word_metrics() {
        set_word_layout_platform(WordLayoutPlatform::Mac);
        let height = word_latin_font_line_height_pt("20.00pt 'Aptos Display'");
        let metrics = word_font_vertical_metrics_px("20.00pt 'Aptos Display'");
        set_word_layout_platform(WordLayoutPlatform::Windows);
        let expected_height = 20.0 * (1923.0 + 577.0) / 2048.0;
        assert!(
            height.is_some(),
            "original Word font hhea is1923/-577,2048upem"
        );
        assert!((height.unwrap() - expected_height).abs() < 1e-5);
        let (ascent, descent) = metrics.expect("original Aptos Display metrics");
        assert!((ascent - 20.0 * 96.0 / 72.0 * 1923.0 / 2048.0).abs() < 1e-8);
        assert!((descent - 20.0 * 96.0 / 72.0 * 577.0 / 2048.0).abs() < 1e-8);
        assert_eq!(
            word_latin_font_line_height_pt("20.00pt 'Aptos Display'"),
            height
        );
        assert_eq!(
            word_font_vertical_metrics_px("20.00pt 'Aptos Display'"),
            metrics
        );
    }

    #[test]
    fn word_auto_space_follows_the_latin_face_average_width() {
        assert_eq!(word_auto_space_metrics("10.50pt Century"), None);
        set_word_layout_platform(WordLayoutPlatform::Mac);
        // Word for Mac 16.113, 10.5pt, MS Mincho East Asian text: the gap
        // after a letter or digit, before East Asian text.
        for (descriptor, word_pt) in [
            ("10.50pt 'Times New Roman'", 2.07),
            ("10.50pt Arial", 2.29),
            ("10.50pt Century", 2.41),
            ("10.50pt Calibri", 2.70),
            ("10.50pt Cambria", 3.19),
            ("10.50pt 'ＭＳ 明朝'", 2.60),
            ("10.50pt '游明朝'", 2.59),
            ("12.00pt 'Times New Roman'", 2.41),
        ] {
            let metrics = word_auto_space_metrics(descriptor).expect(descriptor);
            let trailing = metrics.trailing_gap_px(false) * 0.75;
            let balanced = metrics.trailing_gap_px(true) * 0.75;
            assert!((balanced - metrics.leading_gap_px() * 0.75).abs() < 1e-9);
            assert!(
                (trailing - word_pt).abs() < 0.05,
                "{descriptor}: {trailing}"
            );
        }
        let tnr = word_auto_space_metrics("12.00pt 'Times New Roman'").unwrap();
        assert!((tnr.leading_gap_px() * 0.75 - 3.0).abs() < 1e-9);
        assert_eq!(word_auto_space_metrics("10.50pt 'Noto Serif'"), None);
        let bold = word_auto_space_metrics("bold 10.50pt 'Times New Roman'").unwrap();
        set_word_layout_platform(WordLayoutPlatform::Windows);
        assert!((bold.trailing_share - 874.0 / 1024.0).abs() < 1e-9);
    }

    #[test]
    fn aptos_regular_auto_space_uses_the_official_average_width() {
        set_word_layout_platform(WordLayoutPlatform::Mac);
        let metrics = word_auto_space_metrics("12.00pt Aptos");
        let original_origin_delta = 78.229 - 72.0;
        let natural_i_advance_pt = 12.0 * 489.0 / 2048.0;
        let original_gap_pt = original_origin_delta - natural_i_advance_pt;
        let actual = metrics.map(|value| value.trailing_gap_px(false) * 0.75);
        let balanced = metrics.map(|value| value.trailing_gap_px(true) * 0.75);
        let bold = word_auto_space_metrics("bold 12.00pt Aptos");
        let italic = word_auto_space_metrics("italic 12.00pt Aptos");
        set_word_layout_platform(WordLayoutPlatform::Windows);
        assert!(
            (actual.expect("corroborated Aptos average width") - original_gap_pt).abs() < 0.001
        );
        assert_eq!(balanced, Some(3.0));
        assert_eq!(bold, None);
        assert_eq!(italic, None);
        assert_eq!(word_auto_space_metrics("12.00pt Aptos"), None);
    }

    #[test]
    fn word_latin_line_sets_the_line_gap_above_the_glyphs() {
        // Word for Mac 16.113 puts the first 12pt Times New Roman baseline
        // 10.96–11.20pt below the top margin (0.24pt quantization): 1912/2048 em.
        let (ascent, descent) =
            word_font_vertical_metrics_px("12.00pt 'Times New Roman'").expect("TNR metrics");
        assert!((ascent * 0.75 - 11.203).abs() < 0.01, "{ascent}");
        assert!(
            ((ascent + descent) * 0.75 - 13.799).abs() < 0.01,
            "{descent}"
        );
        let (ascent, _) = word_font_vertical_metrics_px("10.50pt 'ＭＳ 明朝'").expect("MS Mincho");
        assert!((ascent * 0.75 - 10.582).abs() < 0.01, "{ascent}");
        assert_eq!(word_font_vertical_metrics_px("12.00pt 'Noto Serif'"), None);
    }

    #[test]
    fn word_run_line_takes_the_faces_its_characters_use() {
        set_word_layout_platform(WordLayoutPlatform::Mac);
        let latin = "11.00pt Calibri";
        let east_asia = "11.00pt '游明朝'";
        let height =
            |run: Result<Option<(f32, f32)>, ()>| word_tallest_single_line_height_pt([run]);
        let run = |text: &str, latin: &str, faces: bool| {
            word_run_vertical_extent_pt(text_font_slots(text), latin, east_asia, faces, 0.0)
        };
        let calibri = height(run("Abc", latin, true)).unwrap();
        assert!((calibri - 13.43).abs() < 0.01, "{calibri}");
        // Word for Mac: あいう in 11pt Yu Mincho advances 15.7655pt.
        let yu = height(run("あいう", latin, true)).unwrap();
        assert!((yu - 15.7655).abs() < 0.01, "{yu}");
        assert_eq!(run("あいう", latin, false), Err(()));
        assert_eq!(height(run("あいAbc", latin, true)), Some(yu));
        assert_eq!(run("Abc", "11.00pt 'Unknown Font'", true), Err(()));
        // Latin text set in an East Asian face takes that face's box.
        assert_eq!(height(run("Abc", east_asia, true)), Some(yu));
        assert_eq!(run("Abc", east_asia, false), Err(()));
        // Whitespace, ideographic spaces included, sizes nothing.
        assert_eq!(run("  　", latin, true), Ok(None));
        assert_eq!(
            word_tallest_single_line_height_pt([run("Abc", latin, true), Err(())]),
            None
        );
    }

    #[test]
    fn word_line_takes_the_largest_ascent_and_descent() {
        // Word for Mac 16.113, trust-beneficiary styles: 10.5pt MS Mincho
        // `ああ` beside 7pt Century digits with a 1.5pt border 2pt out sets a
        // 15.6pt line; the bordered digits alone 15.42pt, without the border
        // 8.42pt.
        let border = |size_eighths, space| RunProperties {
            border: Some(jade_docx_reader::document::BorderEdge {
                val: Some("single".to_string()),
                size_eighths: Some(size_eighths),
                space: Some(space),
                color: None,
                theme_color: None,
            }),
            ..RunProperties::default()
        };
        let digits = |extent| {
            word_run_vertical_extent_pt(
                text_font_slots("2024"),
                "7.00pt Century",
                "7.00pt 'ＭＳ 明朝'",
                true,
                extent,
            )
        };
        let plain = word_tallest_single_line_height_pt([digits(0.0)]).unwrap();
        assert!((plain - 8.42).abs() < 0.01, "{plain}");
        let extent = word_run_border_extent_pt(Some(&border(12, 2)));
        assert_eq!(extent, 3.5);
        let bordered = word_tallest_single_line_height_pt([digits(extent)]).unwrap();
        assert!((bordered - 15.42).abs() < 0.01, "{bordered}");
        let kana = word_run_vertical_extent_pt(
            text_font_slots("ああ"),
            "10.50pt Century",
            "10.50pt 'ＭＳ 明朝'",
            true,
            0.0,
        );
        let mixed = word_tallest_single_line_height_pt([kana, digits(extent)]).unwrap();
        assert!((mixed - 15.6).abs() < 0.05, "{mixed}");
        assert_eq!(word_run_border_extent_pt(Some(&border(4, 0))), 0.5);
        assert_eq!(word_run_border_extent_pt(None), 0.0);
    }

    #[test]
    fn observed_yu_mincho_pairs_keep_source_resolved_word_origins() {
        let regular = word_ascii_metrics("10.50pt 'Yu Mincho'").expect("Yu Mincho metrics");
        for (pair, units) in [
            (b"Ro", 0.0),
            (b"ow", 0.0),
            (b"No", 0.0),
            (b"te", 0.0),
            (b"Fo", -61.0),
            (b"y,", -113.0),
        ] {
            assert_eq!(
                regular.pair_kerning_px(pair[0], pair[1]),
                Some(14.0 * units / 2048.0)
            );
        }
        assert_eq!(regular.pair_kerning_px(b'~', b'~'), None);
        let bold = word_ascii_metrics("bold 10.50pt 'Yu Mincho'").expect("bold metrics");
        assert_eq!(
            bold.pair_kerning_px(b'R', b'o'),
            None,
            "the new audit contains only regular faces"
        );
        assert_eq!(
            bold.pair_kerning_px(b'W', b'o'),
            Some(-14.0 * 123.0 / 2048.0)
        );
    }

    #[test]
    fn word_auto_multiple_scales_the_face_line() {
        let multiple = |line: f32| Spacing {
            line: Some(line),
            line_rule: Some("auto".to_string()),
            ..Spacing::default()
        };
        // Word for Mac 16.113: Calibri 11pt at 1.15 → 15.44pt, at 1.5 → 20.08pt.
        let single = word_latin_font_line_height_pt("11.00pt Calibri");
        let at_115 = apply_word_font_proportional_line_height(
            11.0 * 1.15,
            Some(&multiple(1.15)),
            false,
            single,
        );
        assert!((at_115 - 15.44).abs() < 0.03, "{at_115}");
        let at_150 =
            apply_word_font_proportional_line_height(16.5, Some(&multiple(1.5)), false, single);
        assert!((at_150 - 20.08).abs() < 0.13, "{at_150}");
        let unset = apply_word_font_proportional_line_height(12.65, None, false, single);
        assert!((unset - 13.43).abs() < 0.01, "{unset}");
        // The face's line replaces the FE floor (12pt × 1.1375 = 13.65pt):
        // Word for Mac advances 10.5pt MS Mincho lines 13.6138pt.
        let ms = word_east_asian_font_line_height_pt("10.50pt 'ＭＳ 明朝'");
        let fe = apply_word_font_proportional_line_height(13.65, None, false, ms);
        assert!((fe - 13.6138).abs() < 0.01, "{fe}");
        // Exact, at-least, grid-snapped lines and unknown faces keep their height.
        let exact = Spacing {
            line: Some(12.0),
            line_rule: Some("exact".to_string()),
            ..Spacing::default()
        };
        assert_eq!(
            apply_word_font_proportional_line_height(12.0, Some(&exact), false, single),
            12.0
        );
        assert_eq!(
            apply_word_font_proportional_line_height(18.0, Some(&multiple(1.5)), true, single),
            18.0
        );
        assert_eq!(
            apply_word_font_proportional_line_height(16.5, Some(&multiple(1.5)), false, None),
            16.5
        );
    }

    #[test]
    fn word_for_mac_sizes_east_asian_lines_without_fe_layout() {
        assert!(word_sizes_east_asian_lines_from_faces(false));
        assert!(word_sizes_east_asian_lines_from_faces(true));
        set_word_layout_platform(WordLayoutPlatform::Mac);
        let mac = word_sizes_east_asian_lines_from_faces(false);
        set_word_layout_platform(WordLayoutPlatform::Windows);
        assert!(mac);
    }

    #[test]
    fn adjacent_paragraph_spacing_takes_the_larger_value() {
        assert_eq!(collapsed_spacing_before(12.0, 6.0), 6.0);
        assert_eq!(collapsed_spacing_before(12.0, 0.0), 12.0);
        assert_eq!(collapsed_spacing_before(12.0, 20.0), 0.0);
        assert_eq!(collapsed_spacing_before(30.0, 20.0), 10.0);
    }

    #[test]
    fn noto_sans_auto_space_matches_repeated_word_pdf_numeric_boundaries() {
        set_word_layout_platform(WordLayoutPlatform::Mac);
        let gap = word_auto_space_metrics("10.50pt 'Noto Sans'").expect("Noto Sans gaps");
        assert!((gap.leading_gap_px() * 0.75 - 2.625).abs() < 0.0001);
        // The Word PDF's 25年, 8月, 11日 and 34号 boundaries all leave 2.994pt.
        assert!((gap.trailing_gap_px(false) * 0.75 - 2.994140625).abs() < 0.0001);
        set_word_layout_platform(WordLayoutPlatform::Windows);
        assert_eq!(word_auto_space_metrics("10.50pt 'Noto Sans'"), None);
    }

    #[test]
    fn yu_gothic_light_ascii_keeps_its_observed_face_advances() {
        for face in ["游ゴシック Light", "Yu Gothic Light", "YuGothic-Light"] {
            for size_pt in [10.5, 11.0, 20.0] {
                let descriptor = format!("{size_pt:.2}pt '{face}'");
                let metrics = word_ascii_metrics(&descriptor).expect("observed light face");
                for (character, units) in [
                    (b' ', 584.0),
                    (b's', 969.0),
                    (b'o', 1061.0),
                    (b'm', 1686.0),
                    (b'e', 1055.0),
                    (b't', 608.0),
                    (b'h', 1106.0),
                    (b'i', 457.0),
                    (b'n', 1106.0),
                    (b'g', 1047.0),
                ] {
                    let expected = size_pt * 96.0 / 72.0 * units / 2048.0;
                    assert!((metrics.advance_px(character).unwrap() - expected).abs() < 1e-9);
                }
                assert_eq!(metrics.advance_px(b'0'), None);
                assert_eq!(metrics.pair_kerning_px(b's', b'o'), None);
            }
        }
        assert!(word_ascii_metrics("bold 11.00pt 'Yu Gothic Light'").is_none());
        assert!(word_ascii_metrics("italic 11.00pt 'Yu Gothic Light'").is_none());
        // Word for Mac emboldens the light face: bold 14pt "H" is 10.32pt wide.
        set_word_layout_platform(WordLayoutPlatform::Mac);
        let bold = word_ascii_metrics("bold 14.00pt 'Yu Gothic Light'").expect("bold light face");
        assert!((bold.advance_px(b'H').unwrap() * 0.75 - 10.315).abs() < 0.001);
        assert!((bold.advance_px(b'l').unwrap() * 0.75 - 3.404).abs() < 0.001);
        set_word_layout_platform(WordLayoutPlatform::Windows);
        assert!(word_ascii_metrics("11.00pt 'Yu Gothic Medium'").is_none());
        assert!(word_ascii_metrics("11.00pt 'Yu Gothic'").is_none());
    }

    #[test]
    fn calibri_regular_pair_adjustments_match_source_matched_word_titles() {
        let metrics = word_ascii_metrics("22.00pt 'Calibri'").unwrap();
        let unit_px = 22.0 * 96.0 / 72.0 / 2048.0;
        for (left, right, units) in [
            (b'R', b'e', -36.0),
            (b'T', b'a', -160.0),
            (b'T', b'e', -182.0),
            (b'H', b'e', 0.0),
            (b'e', b'a', 0.0),
        ] {
            let adjustment = metrics.pair_kerning_px(left, right).expect("observed pair");
            assert!((adjustment - units * unit_px).abs() < 1e-9);
        }
        assert_eq!(metrics.pair_kerning_px(b'~', b'~'), None);
        let bold = word_ascii_metrics("bold 22.00pt 'Calibri'").unwrap();
        assert_eq!(bold.pair_kerning_px(b'R', b'e'), None);
    }

    #[test]
    fn yu_mincho_bold_header_origins_match_original_word_including_spaces() {
        set_word_layout_platform(WordLayoutPlatform::Mac);
        let evidence: serde_json::Value = serde_json::from_str(include_str!(
            "../../../tests/word-oracle/mac-bold-header-footer-origins.json"
        ))
        .unwrap();
        let metrics = word_ascii_metrics("bold 16.00pt 'Yu Mincho'").unwrap();
        let mut checked = 0;
        for row in evidence["rows"].as_array().unwrap() {
            let chars = row["characters"].as_array().unwrap();
            let origin = chars[0]["x_pt"].as_f64().unwrap();
            let mut x = 0.0;
            let mut previous = None;
            for (index, character) in chars.iter().enumerate() {
                let text = character["text"].as_str().unwrap();
                assert_eq!(text.len(), 1);
                let ascii = text.as_bytes()[0];
                if let Some(left) = previous {
                    x += metrics.pair_kerning_px(left, ascii).unwrap_or_else(|| {
                        panic!(
                            "source-observed bold pair {:?} must not depend on a host font",
                            (left as char, ascii as char)
                        )
                    }) * 0.75;
                }
                let word_x = character["x_pt"].as_f64().unwrap() - origin;
                // The source origins differ from requested-size advances by
                // less than 1/32pt over each line. Also bound each individual
                // advance below so accumulated errors cannot cancel out.
                assert!(
                    (x - word_x).abs() < 1.0 / 32.0,
                    "{text:?}: {x} -> Word {word_x}"
                );
                let advance = metrics.advance_px(ascii).unwrap() * 0.75;
                if let Some(next) = chars.get(index + 1) {
                    let word_advance =
                        next["x_pt"].as_f64().unwrap() - character["x_pt"].as_f64().unwrap();
                    assert!((advance - word_advance).abs() < 0.01);
                }
                x += advance;
                previous = Some(ascii);
                checked += 1;
            }
        }
        assert_eq!(checked, 48);
        assert_eq!(metrics.pair_kerning_px(b'~', b'~'), None);
        assert_eq!(metrics.pair_kerning_px(b'P', b'a'), None);
        // The separately observed mixed-case Word pair must keep its kerning.
        let expected = -123.0 * (16.0 / 0.75 / 2048.0);
        assert!((metrics.pair_kerning_px(b'W', b'o').unwrap() - expected).abs() < 1e-12);
        set_word_layout_platform(WordLayoutPlatform::Windows);
    }

    #[test]
    fn yu_mincho_bold_header_facts_preserve_other_platforms_and_italic() {
        for platform in [WordLayoutPlatform::Mac, WordLayoutPlatform::Windows] {
            set_word_layout_platform(platform);
            for italic in [false, true] {
                let descriptor = if italic {
                    "bold italic 16.00pt 'Yu Mincho'"
                } else {
                    "bold 16.00pt 'Yu Mincho'"
                };
                let metrics = word_ascii_metrics(descriptor).unwrap();
                let observed = platform == WordLayoutPlatform::Mac && !italic;
                let synthetic_units = if observed {
                    0.0
                } else if platform == WordLayoutPlatform::Windows {
                    1.0
                } else {
                    2048.0 * 0.02
                };
                let expected = (16.0 / 0.75 / 2048.0) * (532.0 + synthetic_units);
                assert!((metrics.advance_px(b' ').unwrap() - expected).abs() < 1e-12);
                assert_eq!(metrics.pair_kerning_px(b'P', b'A'), observed.then_some(0.0));
                // The Mac synthetic width is unchanged. Windows Word keeps
                // the nominal Yu Mincho advances when emboldening this face.
                let extra_units = if platform == WordLayoutPlatform::Mac {
                    2048.0 * 0.02
                } else {
                    1.0
                };
                let expected_letter = (16.0 / 0.75 / 2048.0)
                    * (f64::from(YU_MINCHO_ASCII_UNITS[usize::from(b'A' - b' ')]) + extra_units);
                assert!((metrics.advance_px(b'A').unwrap() - expected_letter).abs() < 1e-12);
            }
        }
        set_word_layout_platform(WordLayoutPlatform::Windows);
    }

    #[test]
    fn windows_bold_mincho_advances_follow_captured_size_sweeps() {
        for half_points in 12..=60 {
            let pt = f64::from(half_points) / 2.0;
            let em = pt / 0.75;
            for family in ["MS Mincho", "MS Gothic"] {
                let ms = word_ascii_metrics_for_platform(
                    &format!("bold {pt}pt '{family}'"),
                    WordLayoutPlatform::Windows,
                )
                .unwrap();
                assert!((ms.advance_px(b'H').unwrap() - em * 129.0 / 256.0).abs() < 1e-9);
            }
            let regular = word_ascii_metrics_for_platform(
                &format!("{pt}pt 'Yu Mincho'"),
                WordLayoutPlatform::Windows,
            )
            .unwrap();
            let bold = word_ascii_metrics_for_platform(
                &format!("bold {pt}pt 'Yu Mincho'"),
                WordLayoutPlatform::Windows,
            )
            .unwrap();
            for character in b"Hello World 0123456789" {
                assert!(
                    (bold.advance_px(*character).unwrap()
                        - regular.advance_px(*character).unwrap()
                        - em / 2048.0)
                        .abs()
                        < 1e-9
                );
            }
            let mac = word_ascii_metrics_for_platform(
                &format!("bold {pt}pt 'MS Mincho'"),
                WordLayoutPlatform::Mac,
            )
            .unwrap();
            assert!((mac.advance_px(b'H').unwrap() - em * 0.52).abs() < 1e-9);
        }
    }

    #[test]
    fn yu_mincho_pa_uses_original_word_requested_pair_adjustment() {
        set_word_layout_platform(WordLayoutPlatform::Mac);
        let metrics = word_ascii_metrics("10.50pt 'Yu Mincho'").unwrap();
        let pair = metrics.pair_kerning_px(b'P', b'a');
        set_word_layout_platform(WordLayoutPlatform::Windows);
        assert_eq!(pair, Some(-92.0 * 10.5 * 96.0 / 72.0 / 2048.0));
    }

    #[test]
    fn aptos_advances_and_pairs_use_original_word_numeric_metrics() {
        set_word_layout_platform(WordLayoutPlatform::Mac);
        for (descriptor, character, advance, [left, right], kern) in [
            ("12.00pt Aptos", b'T', 980.0, *b"Te", -164.0),
            ("italic 12.00pt Aptos", b'r', 682.0, *b"To", -164.0),
            ("bold 12.00pt Aptos", b'A', 1270.0, *b"AV", -86.0),
            ("bold italic 12.00pt Aptos", b'W', 1927.0, *b"WA", -36.0),
            ("12.00pt 'Aptos Display'", b'b', 1062.0, *b"Te", -164.0),
            (
                "italic 12.00pt 'Aptos Display'",
                b'p',
                1064.0,
                *b"To",
                -164.0,
            ),
            ("bold 12.00pt 'Aptos Display'", b'V', 1230.0, *b"AV", -86.0),
            (
                "bold italic 12.00pt 'Aptos Display'",
                b'a',
                1048.0,
                *b"WA",
                -36.0,
            ),
        ] {
            let metrics = word_ascii_metrics(descriptor).expect("original Word Aptos face");
            assert_eq!(metrics.advance_px(character), Some(advance / 128.0));
            assert_eq!(metrics.pair_kerning_px(left, right), Some(kern / 128.0));
            assert_eq!(metrics.pair_kerning_px(b'1', b'1'), Some(0.0));
            assert_eq!(metrics.pair_kerning_px(b'1', b'2'), Some(0.0));
            assert_eq!(metrics.advance_px(0), None);
            assert_eq!(metrics.pair_kerning_px(b'~', b'~'), None);
        }
        set_word_layout_platform(WordLayoutPlatform::Windows);
        assert!(word_ascii_metrics("12.00pt Aptos").is_none());
        assert!(word_ascii_metrics("20.00pt 'Aptos Display'").is_none());
    }

    #[test]
    fn calibri_ascii_retains_observed_regular_and_bold_word_advances() {
        for (descriptor, character, units) in [
            ("22.00pt 'Calibri'", b'R', 1112.0),
            ("22.00pt 'Calibri'", b'e', 1019.0),
            ("22.00pt 'Calibri'", b'H', 1276.0),
            ("22.00pt 'Calibri'", b' ', 463.0),
            ("22.00pt 'Calibri'", b'd', 1076.0),
            ("bold 22.00pt 'Calibri'", b'R', 1153.0),
            ("bold 22.00pt 'Calibri'", b'd', 1099.0),
            ("bold 22.00pt 'Calibri'", b'1', 1038.0),
        ] {
            let metrics = word_ascii_metrics(descriptor).expect("observed Calibri face");
            assert!(
                (metrics.advance_px(character).unwrap() - 22.0 * 96.0 / 72.0 * units / 2048.0)
                    .abs()
                    < 1e-9
            );
        }
        let regular = word_ascii_metrics("22.00pt 'Calibri'").unwrap();
        assert_eq!(
            regular.advance_px(b'0'),
            None,
            "unobserved regular glyph keeps fallback"
        );
        assert!(word_ascii_metrics("italic 22.00pt 'Calibri'").is_none());
        assert!(word_ascii_metrics("22.00pt 'Calibri Light'").is_none());
    }

    #[test]
    fn noto_sans_ascii_keeps_observed_word_mac_advances() {
        set_word_layout_platform(WordLayoutPlatform::Mac);
        let metrics =
            word_ascii_metrics("10.50pt 'Noto Sans', sans-serif").expect("Noto Sans ASCII");
        for (ascii, units) in [
            (b'0', 1128.0),
            (b'9', 1128.0),
            (b'(', 724.0),
            (b')', 724.0),
            (b',', 512.0),
            (b'.', 549.0),
            (b' ', 532.0),
        ] {
            assert!((metrics.advance_px(ascii).unwrap() - 14.0 * units / 2048.0).abs() < 0.0001);
        }
        assert_eq!(metrics.advance_px(b'A'), None);
        assert!(word_ascii_metrics("bold 10.50pt 'Noto Sans'").is_none());
        assert!(word_ascii_metrics("italic 10.50pt 'Noto Sans'").is_none());
        set_word_layout_platform(WordLayoutPlatform::Windows);
    }

    #[test]
    fn noto_sans_latin_box_matches_the_mac_and_windows_word_pdf_subsets() {
        let previous = word_layout_platform();
        set_word_layout_platform(WordLayoutPlatform::Mac);
        let descriptor = "10.50pt 'Noto Sans', sans-serif";
        let (ascent, descent) = word_font_vertical_metrics_px(descriptor).expect("Noto Sans box");
        assert!((ascent * 0.75 - 10.5 * 2189.0 / 2048.0).abs() < 0.0001);
        assert!((descent * 0.75 - 10.5 * 600.0 / 2048.0).abs() < 0.0001);
        assert!((word_latin_font_line_height_pt(descriptor).unwrap() - 14.299072).abs() < 0.0001);
        assert_eq!(word_east_asian_font_line_height_pt(descriptor), None);
        set_word_layout_platform(WordLayoutPlatform::Windows);
        assert_eq!(
            word_font_vertical_metrics_px(descriptor),
            Some((ascent, descent))
        );
        assert_eq!(word_east_asian_font_line_height_pt(descriptor), None);
        set_word_layout_platform(previous);
    }

    #[test]
    fn biz_ud_fonts_use_the_windows_japanese_line_box() {
        let previous = word_layout_platform();
        for family in [
            "BIZ UDPゴシック",
            "BIZ UDGothic",
            "BIZ UD明朝 Medium",
            "BIZ UDPMincho",
        ] {
            set_word_layout_platform(WordLayoutPlatform::Mac);
            assert_eq!(word_east_asian_font_vertical_units(family), None);
            set_word_layout_platform(WordLayoutPlatform::Windows);
            let font = format!("10.5pt '{family}'");
            assert_eq!(
                word_east_asian_font_vertical_units(family),
                Some((1802., 246., 2048.))
            );
            let em = 14.0 / 2048.0;
            assert_eq!(
                word_font_vertical_metrics_px(&font),
                Some((2109. * em, 553. * em))
            );
        }
        set_word_layout_platform(previous);
    }

    #[test]
    fn noto_sans_jp_line_box_matches_the_word_pdf_subset_metrics() {
        // The unchanged Noto JP Word PDF embeds hhea 1160/-288 at 1000
        // units/em. Its 10.5pt lines advance 19.68/19.92pt in the print grid.
        set_word_layout_platform(WordLayoutPlatform::Mac);
        for family in ["Noto Sans JP", "NotoSansJP"] {
            let descriptor = format!("10.50pt '{family}', sans-serif");
            assert_eq!(
                word_east_asian_font_vertical_units(family),
                Some((1160.0, 288.0, 1000.0))
            );
            let height = word_east_asian_font_line_height_pt(&descriptor).expect("Noto JP metrics");
            assert!((height - 19.761).abs() < 0.001, "{height}");
            let (ascent, descent) =
                word_font_vertical_metrics_px(&descriptor).expect("Noto JP baseline");
            assert!((ascent * 0.75 - 14.4585).abs() < 0.001);
            assert!((descent * 0.75 - 5.3025).abs() < 0.001);
        }
        set_word_layout_platform(WordLayoutPlatform::Windows);
        assert_eq!(
            word_east_asian_font_vertical_units("Noto Sans JP"),
            Some((1160.0, 288.0, 1000.0))
        );
        let height = word_east_asian_font_line_height_pt("10.50pt 'Noto Sans JP'").unwrap();
        assert!((height - 19.761).abs() < 0.001);
    }

    #[test]
    fn auto_space_metrics_parse_repeated_descriptors_once_and_keep_inputs_independent() {
        set_word_layout_platform(WordLayoutPlatform::Mac);
        let mut descriptor = String::new();
        for (font, balance, expected) in [
            ("10.50pt 'Bookman Old Style', serif", false, None),
            (
                "10.50pt 'Bookman Old Style', serif",
                true,
                Some((14.0, 1.0)),
            ),
            (
                "10.50pt 'Times New Roman', serif",
                false,
                Some((14.0, 821.0 / 1024.0)),
            ),
            (
                "bold 10.50pt 'Times New Roman', serif",
                false,
                Some((14.0, 874.0 / 1024.0)),
            ),
            ("12.00pt 'Times New Roman', serif", true, Some((16.0, 1.0))),
            ("not a font", true, None),
            ("0.00pt 'Bookman Old Style', serif", true, None),
            ("10.50pt 'Bookman Old Style', serif", false, None),
        ] {
            // Callers can reuse the same String allocation for another face.
            descriptor.clear();
            descriptor.push_str(font);
            WORD_AUTO_SPACE_DESCRIPTOR_PARSES.with(|count| count.set(0));
            for _ in 0..1_000 {
                assert_eq!(
                    word_auto_space_metrics_with_balance(&descriptor, balance)
                        .map(|metrics| (metrics.em_px, metrics.trailing_share)),
                    expected
                );
            }
            assert_eq!(
                WORD_AUTO_SPACE_DESCRIPTOR_PARSES.with(std::cell::Cell::get),
                1
            );
        }
        // Leave a known Mac result in the cache so Windows isolation cannot
        // pass merely because both platforms return None for an unknown face.
        descriptor.clear();
        descriptor.push_str("10.50pt 'Times New Roman', serif");
        let mac_metrics = word_auto_space_metrics_with_balance(&descriptor, false);
        assert_eq!(
            mac_metrics.map(|metrics| (metrics.em_px, metrics.trailing_share)),
            Some((14.0, 821.0 / 1024.0))
        );
        set_word_layout_platform(WordLayoutPlatform::Windows);
        WORD_AUTO_SPACE_DESCRIPTOR_PARSES.with(|count| count.set(0));
        assert_eq!(
            word_auto_space_metrics_with_balance(&descriptor, false),
            None
        );
        assert_eq!(
            WORD_AUTO_SPACE_DESCRIPTOR_PARSES.with(std::cell::Cell::get),
            0
        );
        set_word_layout_platform(WordLayoutPlatform::Mac);
        assert_eq!(
            word_auto_space_metrics_with_balance(&descriptor, false),
            mac_metrics
        );
        assert_eq!(
            WORD_AUTO_SPACE_DESCRIPTOR_PARSES.with(std::cell::Cell::get),
            0
        );
        set_word_layout_platform(WordLayoutPlatform::Windows);
    }

    #[test]
    fn bookman_regular_ascii_widths_match_the_source_matched_word_subset() {
        set_word_layout_platform(WordLayoutPlatform::Mac);
        let descriptor = "10.50pt 'Bookman Old Style', serif";
        assert!(
            word_auto_space_metrics(descriptor).is_none(),
            "unbalanced unknown average width retains fallback"
        );
        let metrics = word_ascii_metrics(descriptor).expect("Bookman metrics");
        for (character, units) in [
            (b' ', 655.0),
            (b'.', 655.0),
            (b'0', 1270.0),
            (b'1', 1270.0),
            (b'2', 1270.0),
            (b'3', 1270.0),
            (b'M', 1884.0),
            (b'c', 1065.0),
            (b'f', 655.0),
            (b'i', 614.0),
            (b'o', 1147.0),
            (b'r', 901.0),
            (b's', 1065.0),
            (b't', 778.0),
        ] {
            assert!(
                (metrics.advance_px(character).expect("observed glyph") - 14.0 * units / 2048.0)
                    .abs()
                    < 1e-9
            );
        }
        assert_eq!(metrics.advance_px(b'9'), None);
        assert_eq!(
            word_ascii_metrics("bold 10.50pt 'Bookman Old Style', serif")
                .map(|m| m.advance_px(b'M')),
            None
        );
        assert_eq!(
            word_ascii_metrics("italic 10.50pt 'Bookman Old Style', serif")
                .map(|m| m.advance_px(b'M')),
            None
        );
        set_word_layout_platform(WordLayoutPlatform::Windows);
    }

    #[test]
    fn hg_maru_gothic_uses_the_requested_word_face_vertical_metrics() {
        for platform in [WordLayoutPlatform::Mac, WordLayoutPlatform::Windows] {
            set_word_layout_platform(platform);
            for family in ["HG丸ｺﾞｼｯｸM-PRO", "HGMaruGothicMPRO"] {
                assert_eq!(
                    word_east_asian_font_vertical_units(family),
                    Some((220.0, 36.0, 256.0))
                );
                let descriptor = format!("12.00pt '{family}', sans-serif");
                let (ascent, descent) =
                    word_font_vertical_metrics_px(&descriptor).expect("HG Maru font metrics");
                // The existing Word rule adds round(256 * 0.15) = 38 font
                // units on each side of the glyph box.
                assert!((ascent * 0.75 - 12.09375).abs() < 0.0001);
                assert!((descent * 0.75 - 3.46875).abs() < 0.0001);
            }
        }
    }

    #[test]
    fn mac_emoji_clusters_take_the_apple_color_emoji_box() {
        set_word_layout_platform(WordLayoutPlatform::Mac);
        let (ascent, descent) =
            word_mac_emoji_vertical_metrics_px("🧭", "10.50pt 'Arial', sans-serif")
                .expect("emoji box");
        assert!((ascent * 0.75 - 10.5).abs() < 1e-9);
        assert!((descent * 0.75 - 3.28125).abs() < 1e-9);
        assert_eq!(
            word_mac_emoji_vertical_metrics_px("A", "10.50pt 'Arial', sans-serif"),
            None
        );
        set_word_layout_platform(WordLayoutPlatform::Windows);
        assert_eq!(
            word_mac_emoji_vertical_metrics_px("🧭", "10.50pt 'Arial', sans-serif"),
            None
        );
    }

    #[test]
    fn mac_line_boxes_follow_the_faces_hhea_boxes() {
        set_word_layout_platform(WordLayoutPlatform::Mac);
        // Word for Mac 16.118's single-line pitches: 1.3 times the face's box.
        for (family, size, pitch) in [
            ("Meiryo UI", 10.0, 16.51),
            ("メイリオ", 10.0, 19.5),
            ("Microsoft YaHei", 10.0, 17.16),
            ("SimSun", 12.0, 15.6),
            ("Arial Black", 16.0, 22.56),
            ("Segoe UI Symbol", 8.0, 10.64),
        ] {
            let descriptor = format!("{size:.2}pt '{family}', serif");
            let (ascent, descent) = word_font_vertical_metrics_px(&descriptor).expect(family);
            let line = (ascent + descent) * 0.75;
            assert!((line - pitch).abs() < 0.05, "{family}: {line}");
        }
        set_word_layout_platform(WordLayoutPlatform::Windows);
    }

    #[test]
    fn hiragino_kaku_pro_n_baseline_matches_word_mac_hello_reference() {
        // hello's Word PDF puts both 11pt baselines at 68.16pt below a 56.7pt margin.
        set_word_layout_platform(WordLayoutPlatform::Mac);
        for family in [
            "ヒラギノ角ゴ ProN W3",
            "Hiragino Kaku Gothic ProN W3",
            "Hiragino Kaku Gothic ProN",
        ] {
            let descriptor = format!("11.00pt '{family}', serif");
            let (ascent, _) = word_font_vertical_metrics_px(&descriptor).expect("Hiragino metrics");
            assert!((ascent * 0.75 - (68.16 - 56.7)).abs() <= 0.375);
        }
        // table2x2 sets its 10pt header in W6 and its body in W3; Word puts
        // both baselines 10.4pt below the top of the cell's text.
        for family in ["ヒラギノ角ゴ ProN W6", "ヒラギノ角ゴ ProN W3"] {
            let descriptor = format!("10.00pt '{family}', serif");
            let (ascent, _) = word_font_vertical_metrics_px(&descriptor).expect("Hiragino metrics");
            assert!(
                (ascent * 0.75 - 10.4).abs() <= 0.375,
                "{family}: {}",
                ascent * 0.75
            );
        }
        set_word_layout_platform(WordLayoutPlatform::Windows);
    }

    #[test]
    fn hiragino_mincho_pro_n_matches_word_mac_minimum_cell_baselines() {
        set_word_layout_platform(WordLayoutPlatform::Mac);
        let (ascent, descent) = word_font_vertical_metrics_px("11pt 'Hiragino Mincho ProN', serif")
            .expect("Hiragino Mincho metrics");
        // Word prints 11.28pt below the first cell top at a 14pt minimum,
        // and 22.97pt below the second cell top at a 26pt minimum.
        assert!((ascent * 0.75 - 11.28).abs() <= 0.1);
        assert!((26.0 - descent * 0.75 - 22.97).abs() <= 0.1);
        set_word_layout_platform(WordLayoutPlatform::Windows);
    }

    #[test]
    fn windows_arial_font_kerning_preserves_nominal_advances_and_mac_fallback() {
        set_word_layout_platform(WordLayoutPlatform::Windows);
        let metrics = word_ascii_metrics("10.5pt 'Arial', sans-serif").expect("Windows Arial");
        let WordAsciiMetrics::ArialWindows(unit) = metrics else {
            panic!("kerning-only metrics")
        };
        assert_eq!(metrics.advance_px(b'A'), None);
        // A Mac paragraph can be measured on a Windows-default thread. Its
        // generic kerning path must still fall back to the original font.
        assert_eq!(metrics.pair_kerning_px(b'P', b'A'), None);
        assert_eq!(word_fixed_ascii_advance_px("10.5pt 'Arial'"), None);
        for (left, right, units) in [
            (b'P', b'A', -152),
            (b'A', b'T', -152),
            (b'T', b'O', -37),
            (b'S', b'E', 0),
        ] {
            assert_eq!(
                word_windows_arial_pair_kerning_px(unit, left, right),
                Some(unit * f64::from(units))
            );
        }
        assert_eq!(word_windows_arial_pair_kerning_px(unit, 0, b'A'), None);
        for (prefix, expected_style) in [("bold ", 1), ("italic ", 2), ("bold italic ", 3)] {
            let metrics = word_ascii_metrics(&format!("{prefix}10.5pt 'Arial'")).unwrap();
            let WordAsciiMetrics::ArialWindowsStyled(styled_unit, style) = metrics else {
                panic!("styled kerning-only metrics")
            };
            assert_eq!(style, expected_style);
            assert_eq!(styled_unit, unit);
            assert_eq!(metrics.advance_px(b'A'), None);
            assert_eq!(metrics.pair_kerning_px(b'P', b'A'), None);
            // All three original styled font programs use -76/2048 here,
            // while the unchanged regular program uses -113/2048.
            assert_eq!(
                word_windows_styled_arial_pair_kerning_px(unit, style, b' ', b'A'),
                Some(-76.0 * unit)
            );
            assert_eq!(
                word_windows_styled_arial_pair_kerning_px(unit, style, b'B', b'C'),
                Some(0.0)
            );
            assert_eq!(
                word_windows_styled_arial_pair_kerning_px(unit, style, 0, b'A'),
                None
            );
        }
        set_word_layout_platform(WordLayoutPlatform::Mac);
        for prefix in ["", "bold ", "italic ", "bold italic "] {
            assert!(word_ascii_metrics(&format!("{prefix}10.5pt 'Arial'")).is_none());
        }
    }

    #[test]
    fn long_windows_mincho_bold_cells_preserve_mac_emboldening() {
        let previous = word_layout_platform();
        for size in [9.0, 10.5, 12.0, 20.0, 40.0] {
            let descriptor = format!("bold {size}pt 'MS Mincho'");
            let em_px = size * 96.0 / 72.0;
            set_word_layout_platform(WordLayoutPlatform::Windows);
            assert_eq!(
                word_windows_cjk_synthetic_bold_extra_advance_px(&descriptor),
                em_px / 256.0
            );
            assert_eq!(word_synthetic_bold_extra_advance_px(&descriptor), 0.0);
            assert_eq!(
                word_windows_cjk_synthetic_bold_extra_advance_px(&format!("{size}pt 'MS Mincho'")),
                0.0
            );
            set_word_layout_platform(WordLayoutPlatform::Mac);
            assert!(
                (word_synthetic_bold_extra_advance_px(&descriptor) - em_px / 50.0).abs() < 1e-9
            );
        }
        set_word_layout_platform(previous);
    }

    #[test]
    fn windows_note_rule_metrics_match_original_word_font_sweep() {
        // Word 16.0.19127.20936, capture 20261114T091931923Z-52cf7efc:
        // rule tops relative to the unchanged 117.25pt separator story top.
        let cases = [
            ("Arial", [7.09, 8.17, 13.69]),
            ("Century", [7.57, 8.77, 14.53]),
            ("Yu Mincho", [8.05, 9.25, 15.37]),
            ("ＭＳ 明朝", [7.81, 9.01, 15.01]),
        ];
        set_word_layout_platform(WordLayoutPlatform::Windows);
        for (family, tops) in cases {
            for ((size, top), thickness) in [10.5, 12.0, 20.0]
                .into_iter()
                .zip(tops)
                .zip([0.48, 0.60, 0.96])
            {
                let descriptor = format!("{size}pt '{family}', serif");
                let (actual_top, actual_thickness) =
                    word_windows_note_rule_metrics_px(&descriptor).expect("measured face");
                assert!((actual_top * 0.75 - top).abs() < 0.11, "{descriptor}");
                assert!((actual_thickness * 0.75 - thickness).abs() < 0.11);
            }
        }
        assert!(word_windows_note_rule_metrics_px("12pt 'Unmeasured Face'").is_none());
        set_word_layout_platform(WordLayoutPlatform::Mac);
        for (family, _) in cases {
            assert!(word_windows_note_rule_metrics_px(&format!("12pt '{family}'")).is_none());
        }
    }

    #[test]
    fn fixed_ascii_metrics_parse_each_repeated_font_once_including_proportional_faces() {
        set_word_layout_platform(WordLayoutPlatform::Windows);
        word_fixed_ascii_advance_px("0.00pt 'reset before metric work budget'");
        for (descriptor, expected) in [
            ("10.50pt 'MS Mincho', serif", Some(7.0)),
            ("11.00pt 'Times New Roman', serif", None),
            ("12.00pt 'MS Mincho', serif", Some(8.0)),
            (
                "bold italic 10.50pt 'ＭＳ 明朝', serif",
                Some(14.0 * 129.0 / 256.0),
            ),
            ("10.50pt 'MS PMincho', serif", None),
            ("10.50pt 'MS Gothic', serif", Some(7.0)),
            (
                "bold 12.00pt 'ＭＳ ゴシック', serif",
                Some(16.0 * 129.0 / 256.0),
            ),
            ("10.50pt 'MS PGothic', serif", None),
            ("10.50pt 'MS Mincho', serif", Some(7.0)),
        ] {
            WORD_FIXED_ASCII_DESCRIPTOR_PARSES.with(|count| count.set(0));
            for _ in 0..1_000 {
                assert_eq!(word_fixed_ascii_advance_px(descriptor), expected);
            }
            assert_eq!(
                WORD_FIXED_ASCII_DESCRIPTOR_PARSES.with(std::cell::Cell::get),
                1
            );
        }
    }

    #[test]
    fn word_east_asian_font_line_height_follows_the_requested_face() {
        set_word_layout_platform(WordLayoutPlatform::Mac);
        // Word for Mac 16.113, 30 single-spaced lines: Yu Mincho 10.5pt
        // advances 15.0455pt a line, MS Mincho 12pt 15.5669pt and 10.5pt
        // 13.6138pt (each ±0.01pt after 0.24pt quantization).
        let yu = word_east_asian_font_line_height_pt("10.50pt '游明朝', 'Yu Mincho', serif")
            .expect("Yu Mincho metrics");
        assert!((yu - 15.0455).abs() < 0.01, "{yu}");
        let ms = word_east_asian_font_line_height_pt("bold 12.00pt 'ＭＳ 明朝', serif")
            .expect("MS Mincho metrics");
        assert!((ms - 15.5669).abs() < 0.01, "{ms}");
        let ms = word_east_asian_font_line_height_pt("10.50pt 'ＭＳ 明朝'").expect("MS Mincho");
        assert!((ms - 13.6138).abs() < 0.01, "{ms}");
        assert_eq!(
            word_east_asian_font_line_height_pt("10.50pt 'Times New Roman', serif"),
            None
        );
    }

    #[test]
    fn east_asian_font_line_height_yields_to_explicit_spacing_and_grids() {
        let exact = Spacing {
            line: Some(12.0),
            line_rule: Some("exact".to_string()),
            ..Spacing::default()
        };
        let single = Spacing {
            line: Some(1.0),
            line_rule: Some("auto".to_string()),
            ..Spacing::default()
        };
        assert!(word_east_asian_font_line_box_applies(None, false, true));
        assert!(word_east_asian_font_line_box_applies(
            Some(&single),
            false,
            true
        ));
        assert!(!word_east_asian_font_line_box_applies(
            Some(&exact),
            false,
            true
        ));
        assert!(!word_east_asian_font_line_box_applies(None, true, true));
        assert!(word_east_asian_font_line_box_applies(None, false, false));
        assert_eq!(
            apply_word_east_asian_font_line_height(13.65, true, Some(15.04)),
            15.04
        );
        assert_eq!(
            apply_word_east_asian_font_line_height(13.65, false, Some(15.04)),
            13.65
        );
        assert_eq!(
            apply_word_east_asian_font_line_height(15.6, true, Some(15.04)),
            15.6
        );
    }

    #[test]
    fn east_asian_fe_default_line_spacing_can_use_narrower_pitch() {
        let line_height = resolve_line_height_points_with_default_multiplier(
            12.0,
            None,
            None,
            false,
            None,
            None,
            WORD_EAST_ASIAN_FE_LINE_SPACING_MULTIPLIER,
        );
        assert!((line_height - 13.65).abs() < 0.001);
    }

    #[test]
    fn explicit_paragraph_mark_font_face_uses_visible_fe_line_box_floor() {
        let mark = RunProperties {
            font_family: Some("ＭＳ 明朝".into()),
            ..RunProperties::default()
        };

        assert_eq!(word_east_asian_fe_font_size_floor(false, Some(&mark)), 12.0);
        assert_eq!(word_east_asian_fe_font_size_floor(false, None), 11.0);
    }

    #[test]
    fn single_auto_spacing_uses_implicit_word_single_height() {
        let spacing = Spacing {
            line: Some(1.0),
            line_rule: Some("auto".to_string()),
            ..Spacing::default()
        };
        let line_height = resolve_line_height_points(10.5, Some(&spacing), None, false, None, None);
        assert_eq!(line_height, 10.5 * WORD_DEFAULT_LINE_SPACING_MULTIPLIER);
    }

    #[test]
    fn implicit_line_box_sets_floor_for_grid_snapped_single_spacing() {
        let grid = doc_grid("lines", Some(12.0), None);
        let line_height =
            resolve_line_height_points(10.5, None, Some(&grid), true, None, Some(15.0));
        assert_eq!(line_height, 15.0);
    }

    #[test]
    fn widow_control_moves_paragraph_when_only_its_first_line_box_fits() {
        assert_eq!(
            resolve_widow_orphan_decision(4, 1),
            WidowOrphanDecision::MoveWholeParagraph
        );
    }

    #[test]
    fn widow_control_keeps_two_lines_on_each_page() {
        assert_eq!(
            resolve_widow_orphan_decision(4, 2),
            WidowOrphanDecision::FlowNormally
        );
        assert_eq!(
            resolve_widow_orphan_decision(4, 3),
            WidowOrphanDecision::BreakBeforeLine(2)
        );
    }
    #[test]
    fn windows_font_family_case_uses_the_word_line_box_without_changing_mac() {
        let previous = word_layout_platform();
        let variants = ["aptos display", "APTOS DISPLAY", "aPtOs dIsPlAy"];
        set_word_layout_platform(WordLayoutPlatform::Mac);
        for family in variants {
            assert!(word_font_vertical_metrics_px(&format!("13pt '{family}'")).is_none());
        }
        set_word_layout_platform(WordLayoutPlatform::Windows);
        let canonical = word_font_vertical_metrics_px("13pt 'Aptos Display'").unwrap();
        for family in variants {
            assert_eq!(
                word_font_vertical_metrics_px(&format!("13pt '{family}'")),
                Some(canonical)
            );
            assert_eq!(
                word_latin_font_line_height_em(family),
                Some(2500.0 / 2048.0)
            );
        }
        // Reuse the same parsed descriptors after the Windows lookups.
        set_word_layout_platform(WordLayoutPlatform::Mac);
        for family in variants {
            assert!(word_font_vertical_metrics_px(&format!("13pt '{family}'")).is_none());
        }
        assert_eq!(
            word_font_vertical_metrics_px("13pt 'Aptos Display'"),
            Some(canonical)
        );
        set_word_layout_platform(previous);
    }

    #[test]
    fn windows_paragraph_borders_are_as_thick_as_their_compound_rules() {
        use super::*;
        let previous = word_layout_platform();
        let width = |style: &str, size| {
            word_paragraph_border_width_pt(&BorderEdge {
                val: Some(style.into()),
                size_eighths: Some(size),
                ..Default::default()
            })
        };
        // Thickness (pt) at w:sz 8 and 24 in Word 16.0.19127.
        let styles = [
            ("single", 1.0, 3.0),
            ("dashed", 1.0, 3.0),
            ("double", 3.0, 9.0),
            ("triple", 5.0, 15.0),
            ("thinThickSmallGap", 2.5, 4.5),
            ("thickThinMediumGap", 2.0, 6.0),
            ("thinThickLargeGap", 3.25, 5.25),
            ("thinThickThinSmallGap", 4.0, 6.0),
            ("thinThickThinLargeGap", 5.0, 9.0),
            ("threeDEmboss", 2.5, 6.0),
            ("wave", 3.0, 3.0),
            ("doubleWave", 5.25, 5.25),
            ("dashDotStroked", 3.0, 3.0),
            ("inset", 1.0, 3.0),
        ];
        for (style, thin, wide) in styles {
            set_word_layout_platform(WordLayoutPlatform::Windows);
            assert_eq!((width(style, 8), width(style, 24)), (thin, wide), "{style}");
            set_word_layout_platform(WordLayoutPlatform::Mac);
            assert_eq!((width(style, 8), width(style, 24)), (1.0, 3.0), "{style}");
        }
        set_word_layout_platform(WordLayoutPlatform::Windows);
        assert_eq!(width("wave", 12), 3.75);
        assert_eq!(width("single", 1), 0.25);
        set_word_layout_platform(previous);
    }
}
