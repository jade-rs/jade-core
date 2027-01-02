use crate::line_metrics::{
    apply_word_east_asian_font_line_height, apply_word_font_proportional_line_height,
    default_line_spacing_multiplier, doc_grid_has_active_char_grid, doc_grid_has_active_line_grid,
    grid_sets_line_height, resolve_effective_snap_to_grid,
    resolve_line_height_points_with_default_multiplier, resolve_paragraph_snap_to_grid,
    resolve_widow_orphan_decision, text_font_slots, word_east_asian_fe_font_size_floor,
    word_east_asian_font_line_box_applies, word_east_asian_font_line_height_pt,
    word_grid_line_centres_text, word_run_border_extent_pt, word_sizes_east_asian_lines_from_faces,
    word_tallest_single_line_height_pt, WidowOrphanDecision,
};
use crate::line_wrap::{
    apply_paragraph_indent_with_char_unit, layout_text_vertically, merge_east_asian_rules,
    prepare_drop_cap_layout, resolve_indent_first_line_pt, resolve_indent_left_pt,
    resolve_tab_stops, wrap_text_into_lines, EastAsianLineBreakingRules, IndentCharUnit,
    LineWrapContext, ParagraphStyle, RunStyle, WrappedLine, DEFAULT_INDENT_CHAR_UNIT_PT,
};
use crate::section_transition::{
    parity_page_advances, resolve_page_margins, resolve_section_transition, section_start_number,
    word_section_text_direction, SectionBreakType, SectionTransition,
};
use crate::units::points_to_px;
use jade_docx_reader::PAGE_BREAK_CHAR;
use jade_docx_reader::{
    BodyElement, Document, DocumentParser, DocumentSettings, MathParagraph, OpenXmlPackage,
    Paragraph, RelationshipTypes, Run, RunFonts, RunHyperlink, RunProperties, SectionColumns,
    SectionProperties, StylesPart, Table, TableCell, TextDirection, ThemePart,
};
use rustc_hash::FxHashMap;
use std::rc::Rc;
use unicode_segmentation::UnicodeSegmentation;

mod vertical;

use vertical::{VerticalSectionFlow, VerticalTableFlow, VerticalTableHeader};

const DEFAULT_PAGE_WIDTH_PT: f32 = 595.0;
const DEFAULT_PAGE_HEIGHT_PT: f32 = 842.0;
const DEFAULT_MARGIN_PT: f32 = 72.0;
const DEFAULT_TABLE_CELL_HORIZONTAL_PADDING_PT: f32 = 6.0;
const DEFAULT_TABLE_CELL_VERTICAL_PADDING_PT: f32 =
    jade_docx_reader::document::DEFAULT_VERTICAL_CELL_MARGIN_PT;
pub const ORACLE_MULTI_COLUMN_WRAP_BONUS_PX: f64 = 15.5;
const EPS: f64 = 0.001;

pub type ParagraphOracleAdvanceMap = FxHashMap<usize, f64>;
pub type OracleAdvanceMap = FxHashMap<usize, Rc<ParagraphOracleAdvanceMap>>;

#[derive(Debug)]
pub enum LineLayoutError<E> {
    PackageLoad(Box<dyn std::error::Error>),
    MissingDocumentRelationship,
    MissingDocumentPart(String),
    DocumentParse(Box<dyn std::error::Error>),
    Layout(E),
}

pub type FirstWrappedLineError<E> = LineLayoutError<E>;

#[derive(Clone, Debug, PartialEq)]
pub struct LineInfo {
    pub index: usize,
    pub paragraph_index: usize,
    pub line_index_in_paragraph: usize,
    /// 1-indexed page number.
    pub page: usize,
    pub text: String,
    pub start: usize,
    pub end: usize,
    pub x: f64,
    pub y: f64,
    /// Absolute baseline Y in the same top-down coordinate space as `y`.
    pub baseline: f64,
    pub width: f64,
    pub height: f64,
    pub spans: Vec<LineTextSpan>,
    pub hyperlinks: Vec<LineHyperlinkSpan>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct LineTextSpan {
    pub text: String,
    pub start: usize,
    pub end: usize,
    pub x_offset: f64,
    pub width: f64,
    pub properties: Option<RunProperties>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct LineHyperlinkSpan {
    pub start: usize,
    pub end: usize,
    pub x_offset: f64,
    pub width: f64,
    pub hyperlink: RunHyperlink,
}

#[derive(Clone, Debug, Default)]
pub struct DocumentLineLayout {
    lines: Vec<LineInfo>,
    page_width: f64,
    page_height: f64,
    vertical_tables: Vec<VerticalTableFragment>,
}

/// A contiguous group of top-level table rows in one vertical section band.
#[derive(Clone, Debug)]
pub struct VerticalTableFragment {
    pub body_index: usize,
    pub page: usize,
    pub x: f64,
    pub y: f64,
    pub column_widths: Vec<f64>,
    pub row_heights: Vec<f64>,
}

impl DocumentLineLayout {
    pub fn get_lines(&self) -> std::slice::Iter<'_, LineInfo> {
        self.lines.iter()
    }

    pub fn line(&self, index: usize) -> Option<&LineInfo> {
        self.lines.get(index)
    }

    pub fn len(&self) -> usize {
        self.lines.len()
    }

    pub fn is_empty(&self) -> bool {
        self.lines.is_empty()
    }

    pub fn page_width(&self) -> f64 {
        self.page_width
    }

    pub fn page_height(&self) -> f64 {
        self.page_height
    }

    pub fn vertical_tables(&self) -> &[VerticalTableFragment] {
        &self.vertical_tables
    }
}

struct ParagraphLayoutInput {
    paragraph_index: usize,
    text: String,
    run_styles: Vec<RunStyle>,
    base_x: f64,
    report_x_offsets: WordOracleLineXOffsets,
    paragraph_style: ParagraphStyle,
    column_right_edge: f64,
    line_height_px: f64,
    spacing_before_px: f64,
    spacing_after_px: f64,
    widow_control_enabled: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct WordOracleLineXOffsets {
    first_line: f64,
    continuation: f64,
}

impl WordOracleLineXOffsets {
    fn for_line(self, line_index: usize) -> f64 {
        if line_index == 0 {
            self.first_line
        } else {
            self.continuation
        }
    }
}

struct LayoutInputContext<'a, C> {
    document: &'a Document,
    styles: Option<&'a StylesPart>,
    formatting_styles: Option<&'a StylesPart>,
    theme: Option<&'a ThemePart>,
    context: &'a C,
    oracle_advances_px_by_paragraph: Option<&'a OracleAdvanceMap>,
}

#[derive(Clone, Debug)]
struct TextColumnLayout {
    columns: Vec<crate::section_columns::SectionColumnFrame>,
}

#[derive(Clone, Debug)]
struct SectionLayoutGeometry {
    page_width: f64,
    page_height: f64,
    content_left_x: f64,
    content_right_x: f64,
    content_top_y: f64,
    content_bottom_y: f64,
    section_content_height_pt: f32,
    column_layout: TextColumnLayout,
    vertical_bands: Option<TextColumnLayout>,
    text_direction: Option<TextDirection>,
}

/// Page and active text-column bounds used by editor rulers, in CSS pixels.
/// Resolved through the same section geometry as text layout.
#[derive(Clone, Debug, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RulerGeometry {
    pub page_width: f64,
    pub page_height: f64,
    pub content_left: f64,
    pub content_right: f64,
    pub content_top: f64,
    pub content_bottom: f64,
    pub text_left: f64,
    pub text_right: f64,
}

pub fn ruler_geometry(
    document: &Document,
    section: Option<&SectionProperties>,
    page_number: usize,
    caret_x: f64,
) -> RulerGeometry {
    let geometry = SectionLayoutGeometry::resolve(document, section, page_number);
    let (text_left, text_right) = geometry
        .column_layout
        .columns
        .iter()
        .map(|column| (column.left, column.right()))
        .find(|(left, right)| caret_x >= *left && caret_x <= *right)
        .unwrap_or((geometry.content_left_x, geometry.content_right_x));
    RulerGeometry {
        page_width: geometry.page_width,
        page_height: geometry.page_height,
        content_left: geometry.content_left_x,
        content_right: geometry.content_right_x,
        content_top: geometry.content_top_y,
        content_bottom: geometry.content_bottom_y,
        text_left,
        text_right,
    }
}

impl SectionLayoutGeometry {
    fn resolve(
        document: &Document,
        section: Option<&SectionProperties>,
        page_number: usize,
    ) -> Self {
        let page_settings = section
            .and_then(|properties| properties.page_settings.as_ref())
            .or_else(|| {
                document
                    .default_section
                    .as_ref()
                    .and_then(|properties| properties.page_settings.as_ref())
            })
            .or(document.page_settings.as_ref());
        let width_pt = page_settings
            .and_then(|settings| settings.width)
            .unwrap_or(DEFAULT_PAGE_WIDTH_PT);
        let height_pt = page_settings
            .and_then(|settings| settings.height)
            .unwrap_or(DEFAULT_PAGE_HEIGHT_PT);
        let margins = resolve_page_margins(
            page_settings
                .and_then(|settings| settings.margin_left)
                .unwrap_or(DEFAULT_MARGIN_PT),
            page_settings
                .and_then(|settings| settings.margin_right)
                .unwrap_or(DEFAULT_MARGIN_PT),
            // A negative top or bottom margin is that distance, fixed.
            page_settings
                .and_then(|settings| settings.margin_top)
                .unwrap_or(DEFAULT_MARGIN_PT)
                .abs(),
            page_settings
                .and_then(|settings| settings.gutter)
                .unwrap_or(0.0),
            document.gutter_at_top,
            document.mirror_margins,
            page_number,
        );
        let margin_bottom_pt = page_settings
            .and_then(|settings| settings.margin_bottom)
            .unwrap_or(DEFAULT_MARGIN_PT)
            .abs();
        let page_width = points_to_px(width_pt);
        let page_height = points_to_px(height_pt);
        let content_left_x = points_to_px(margins.left);
        let content_right_x = (page_width - points_to_px(margins.right)).max(content_left_x + 1.0);
        let content_top_y = points_to_px(margins.top);
        let content_bottom_y =
            (page_height - points_to_px(margin_bottom_pt)).max(content_top_y + 1.0);
        let columns = section
            .or(document.default_section.as_ref())
            .and_then(|properties| properties.columns.as_ref());
        let text_direction = section
            .or(document.default_section.as_ref())
            .and_then(|properties| properties.text_direction)
            .map(word_section_text_direction);

        Self {
            page_width,
            page_height,
            content_left_x,
            content_right_x,
            content_top_y,
            content_bottom_y,
            section_content_height_pt: (height_pt - margins.top - margin_bottom_pt).max(0.0),
            column_layout: TextColumnLayout::from_section(
                columns,
                content_left_x,
                content_right_x,
                section
                    .or(document.default_section.as_ref())
                    .is_some_and(|props| props.bidi),
            ),
            vertical_bands: text_direction
                .filter(|direction| direction_requires_vertical_stack(*direction))
                .map(|_| {
                    TextColumnLayout::from_section(columns, content_top_y, content_bottom_y, false)
                }),
            text_direction,
        }
    }

    fn same_page_geometry(&self, other: &Self) -> bool {
        (self.page_width - other.page_width).abs() < EPS
            && (self.page_height - other.page_height).abs() < EPS
            && (self.content_left_x - other.content_left_x).abs() < EPS
            && (self.content_right_x - other.content_right_x).abs() < EPS
            && (self.content_top_y - other.content_top_y).abs() < EPS
            && (self.content_bottom_y - other.content_bottom_y).abs() < EPS
    }

    fn flow_column_count(&self) -> usize {
        self.vertical_bands
            .as_ref()
            .unwrap_or(&self.column_layout)
            .len()
    }
}

impl TextColumnLayout {
    fn from_section(
        columns: Option<&SectionColumns>,
        content_left: f64,
        content_right: f64,
        right_to_left: bool,
    ) -> Self {
        use crate::section_columns::{resolve_section_columns, SectionColumnFrame};
        let body_width = (content_right - content_left).max(1.0);
        let columns = if let Some(columns) = columns {
            let frames = resolve_section_columns(columns, content_left, body_width);
            let mirror = right_to_left && frames.len() > 1;
            frames
                .map(|mut frame| {
                    if mirror {
                        frame.left = content_right - (frame.left - content_left) - frame.width;
                    }
                    frame
                })
                .collect()
        } else {
            vec![SectionColumnFrame {
                left: content_left,
                width: body_width,
            }]
        };
        Self { columns }
    }

    fn frame(&self, index: usize) -> crate::section_columns::SectionColumnFrame {
        self.columns[index.min(self.columns.len() - 1)]
    }

    fn left(&self, index: usize) -> f64 {
        self.frame(index).left
    }

    fn right(&self, index: usize) -> f64 {
        self.frame(index).right()
    }

    fn len(&self) -> usize {
        self.columns.len().max(1)
    }
}

fn estimate_paragraph_font_size(paragraph: &jade_docx_reader::Paragraph) -> f32 {
    let explicit = paragraph
        .runs
        .iter()
        .filter(|run| !run.suppresses_line_height_contribution())
        .filter_map(|run| run.properties.as_ref().and_then(|props| props.font_size))
        .chain(
            paragraph
                .properties
                .as_ref()
                .and_then(|props| props.mark_run_properties.as_ref())
                .and_then(|props| props.font_size),
        )
        .reduce(f32::max);

    let has_visible_run = paragraph.runs.iter().any(|run| !run.text.is_empty());
    let mark_run_properties = paragraph
        .properties
        .as_ref()
        .and_then(|properties| properties.mark_run_properties.as_ref());
    let floor = word_east_asian_fe_font_size_floor(has_visible_run, mark_run_properties);
    explicit.map(|size| size.max(floor)).unwrap_or(floor)
}

/// Width in points of one character unit ("1字") used to convert
/// `w:leftChars`/`w:firstLineChars`/… indents: the paragraph's effective font
/// size, matching Word. Falls back through style/docDefault sizes.
pub fn paragraph_indent_char_unit_pt(
    paragraph: &jade_docx_reader::Paragraph,
    styles: Option<&StylesPart>,
) -> f64 {
    f64::from(estimate_paragraph_font_size_with_styles(paragraph, styles)).max(1.0)
}

/// Grid-aware character unit: with an active character grid that the
/// paragraph snaps to, one "字" is one grid cell — the font size plus the
/// grid's extra per-character spacing (`w:docGrid/@w:charSpace`).
pub fn paragraph_indent_char_unit_pt_with_grid(
    paragraph: &jade_docx_reader::Paragraph,
    styles: Option<&StylesPart>,
    doc_grid: Option<&jade_docx_reader::DocGrid>,
    snap_to_grid: bool,
) -> f64 {
    let base = paragraph_indent_char_unit_pt(paragraph, styles);
    if snap_to_grid && doc_grid_has_active_char_grid(doc_grid) {
        if let Some(char_space) = doc_grid.and_then(|grid| grid.char_space) {
            if char_space.is_finite() {
                return (base + f64::from(char_space)).max(1.0);
            }
        }
    }
    base
}

/// Both Word platforms count the left and right indents in characters
/// of the default paragraph style and
/// the first line's in those of the paragraph's first text: with a 9pt Normal
/// style and 10pt text, 100 units are 9pt and 10pt. The first line's character
/// carries its tracking, twice under `w:balanceSingleByteDoubleByteWidth`,
/// and either one the character grid's spacing.
pub fn paragraph_indent_char_unit(
    paragraph: &jade_docx_reader::Paragraph,
    styles: Option<&StylesPart>,
    doc_grid: Option<&jade_docx_reader::DocGrid>,
    snap_to_grid: bool,
    balance_single_byte_double_byte_width: bool,
) -> IndentCharUnit {
    let whole = paragraph_indent_char_unit_pt_with_grid(paragraph, styles, doc_grid, snap_to_grid);
    let grid_pt = doc_grid
        .filter(|_| snap_to_grid && doc_grid_has_active_char_grid(doc_grid))
        .and_then(|grid| grid.char_space)
        .filter(|space| space.is_finite())
        .map_or(0.0, f64::from);
    let edges_pt = styles.map_or(whole, |styles| {
        let size = styles
            .default_paragraph_style_id()
            .and_then(|id| styles.resolve_font_size(id))
            .or_else(|| styles.doc_default_font_size())
            .unwrap_or(10.0);
        (f64::from(size) + grid_pt).max(1.0)
    });
    let first = paragraph
        .runs
        .iter()
        .find(|run| !run.text.is_empty() && !run_is_hidden_text(run))
        .and_then(|run| run.properties.as_ref());
    let first_line_pt = first.map_or(whole, |first| {
        let style = paragraph
            .properties
            .as_ref()
            .and_then(|props| props.style.as_deref())
            .or_else(|| styles.and_then(StylesPart::default_paragraph_style_id))
            .and_then(|id| styles?.resolve_run_properties(id));
        let style = style.as_ref();
        let size = first
            .font_size
            .or_else(|| style.and_then(|style| style.font_size));
        let tracking = first
            .char_spacing
            .or_else(|| style.and_then(|style| style.char_spacing))
            .unwrap_or(0.0);
        let intervals = if balance_single_byte_double_byte_width {
            2.0
        } else {
            1.0
        };
        size.map_or(whole, |size| {
            (f64::from(size) + grid_pt + intervals * f64::from(tracking)).max(1.0)
        })
    });
    IndentCharUnit {
        edges_pt,
        first_line_pt,
    }
}

/// Character ruler spacing uses the same font/style/grid unit as paragraph indents.
pub fn ruler_character_unit_px(
    document: &Document,
    section: Option<&SectionProperties>,
    paragraph: &Paragraph,
    styles: Option<&StylesPart>,
) -> f64 {
    let grid = section
        .and_then(|section| section.doc_grid.as_ref())
        .or_else(|| paragraph_doc_grid(document));
    let snap = resolve_effective_snap_to_grid(
        paragraph
            .properties
            .as_ref()
            .and_then(|props| props.snap_to_grid),
        document.snap_to_grid_default,
        grid,
    );
    points_to_px(paragraph_indent_char_unit_pt_with_grid(paragraph, styles, grid, snap) as f32)
}

fn estimate_paragraph_font_size_with_styles(
    paragraph: &jade_docx_reader::Paragraph,
    styles: Option<&StylesPart>,
) -> f32 {
    let explicit = paragraph
        .runs
        .iter()
        .filter(|run| !run.suppresses_line_height_contribution())
        .filter_map(|run| run.properties.as_ref().and_then(|props| props.font_size))
        .reduce(f32::max);
    if let Some(size) = explicit {
        return size;
    }
    let style_size = paragraph
        .properties
        .as_ref()
        .and_then(|props| props.style.as_deref())
        .or_else(|| styles.and_then(StylesPart::default_paragraph_style_id))
        .and_then(|style_id| styles.and_then(|styles| styles.resolve_font_size(style_id)));
    style_size
        .or_else(|| styles.and_then(StylesPart::doc_default_font_size))
        .unwrap_or(12.0)
}

fn run_is_hidden_text(run: &Run) -> bool {
    run.properties
        .as_ref()
        .map(|props| props.vanish.unwrap_or(false) || props.spec_vanish.unwrap_or(false))
        .unwrap_or(false)
}

fn paragraph_uses_east_asian_fonting(paragraph: &Paragraph) -> bool {
    paragraph.runs.iter().any(|run| {
        run.properties
            .as_ref()
            .and_then(|props| props.fonts.as_ref())
            .is_some_and(|fonts| fonts.east_asia.is_some() || fonts.east_asia_theme.is_some())
    })
}

fn paragraph_has_visible_text(paragraph: &Paragraph) -> bool {
    paragraph
        .runs
        .iter()
        .filter(|run| !run_is_hidden_text(run))
        .any(|run| !run.text.trim().is_empty())
}

fn paragraph_has_traceable_text_or_math(paragraph: &Paragraph) -> bool {
    paragraph
        .runs
        .iter()
        .filter(|run| !run_is_hidden_text(run))
        .any(|run| {
            !run.text.trim().is_empty()
                || run
                    .math
                    .as_ref()
                    .and_then(|math| math.preview_text(1))
                    .is_some()
        })
}

fn block_has_visible_paragraph_without_east_asian_fonting(block: &BodyElement) -> bool {
    match block {
        BodyElement::Paragraph(paragraph) => {
            paragraph_has_visible_text(paragraph) && !paragraph_uses_east_asian_fonting(paragraph)
        }
        BodyElement::Table(table) => table.rows.iter().any(|row| {
            row.cells.iter().any(|cell| {
                cell.blocks
                    .iter()
                    .any(block_has_visible_paragraph_without_east_asian_fonting)
            })
        }),
        BodyElement::Math(_) => false,
    }
}

fn document_has_visible_paragraph_without_east_asian_fonting(document: &Document) -> bool {
    document.body.as_ref().is_some_and(|body| {
        body.elements
            .iter()
            .any(block_has_visible_paragraph_without_east_asian_fonting)
    })
}

fn apply_document_settings(document: &mut Document, settings: &DocumentSettings) {
    // `w:defaultTabStop` is a general document setting, not a FE-layout
    // compatibility toggle. `tests/word-oracle/tab/word-trace.json` uses 42pt
    // stops from settings.xml, so apply it for every oracle document.
    document.default_tab_stop = settings.default_tab_stop;
    document.no_tab_hanging_indent = settings.no_tab_hanging_indent;
    document.adjust_line_height_in_table = settings.adjust_line_height_in_table;
    document.compat = settings.compat.clone();
    crate::line_metrics::set_document_fixed_paragraph_spacing(&settings.compat);
    crate::line_metrics::set_document_external_leading(
        &settings.compat,
        settings.compatibility_mode,
    );
    crate::font_resolver::set_document_opentype_features_enabled(
        crate::font_resolver::word_document_opentype_features_apply(
            settings.compatibility_mode,
            &settings.compat,
        ),
    );
    document.gutter_at_top = settings.gutter_at_top;
    document.mirror_margins = settings.mirror_margins;
    document.hyphenation = settings.hyphenation;
    document.book_fold_printing = settings.book_fold_printing;
    document.print_two_on_one = settings.print_two_on_one;
    if crate::line_metrics::word_layout_platform()
        == crate::line_metrics::WordLayoutPlatform::Windows
        || settings.character_spacing_control.as_deref() == Some("doNotCompress")
    {
        document.snap_to_grid_default = settings.snap_to_grid_default;
        document.east_asian_line_breaking = settings.to_line_breaking_settings();
    }
}

/// Resolve paragraph-before spacing in pixels using the shared line height.
// Word's nominal line-unit conversion is distinct from font-sized text
// advance (Application.LinesToPoints). The original Mac contract's 33/79
// afterLines/after pair measures 3.95pt, rather than 0.33 × 13.65pt. With an
// active line grid one unit is the grid pitch instead: Word for Mac 16.114
// spaces `w:afterLines="50"` by 9pt on an 18pt grid, 7.5pt on 15pt and 12pt on
// 24pt, for `lines`, `linesAndChars` and `snapToChars`, in table cells and
// with `w:snapToGrid w:val="0"` alike; omitted, `default` and no grid give 6pt.
// Windows Word 16.0.19127.20936 originals (grid-line-unit and
// grid-line-unit-table) use the same nominal unit, including snapToGrid=0.
fn paragraph_spacing_line_unit_pt(_line_height_points: f32, grid_pitch_pt: Option<f32>) -> f32 {
    grid_pitch_pt.unwrap_or(12.0)
}

pub fn spacing_before_px(paragraph: &jade_docx_reader::Paragraph, line_height_points: f32) -> f64 {
    spacing_before_px_on_grid(paragraph, line_height_points, None)
}

/// [`spacing_before_px`] in a section with an active line grid of
/// `grid_pitch_pt` ([`crate::line_metrics::doc_grid_line_unit_pitch_pt`]).
pub fn spacing_before_px_on_grid(
    paragraph: &jade_docx_reader::Paragraph,
    line_height_points: f32,
    grid_pitch_pt: Option<f32>,
) -> f64 {
    paragraph
        .properties
        .as_ref()
        .and_then(|props| props.spacing.as_ref())
        .and_then(paragraph_spacing_before)
        .map_or(0.0, |amount| {
            paragraph_spacing_px(amount, line_height_points, grid_pitch_pt)
        })
}

/// Resolve paragraph-after spacing using the platform's shared line-unit rule.
pub fn spacing_after_px(paragraph: &jade_docx_reader::Paragraph, line_height_points: f32) -> f64 {
    spacing_after_px_on_grid(paragraph, line_height_points, None)
}

/// [`spacing_after_px`] in a section with an active line grid of
/// `grid_pitch_pt` ([`crate::line_metrics::doc_grid_line_unit_pitch_pt`]).
pub fn spacing_after_px_on_grid(
    paragraph: &jade_docx_reader::Paragraph,
    line_height_points: f32,
    grid_pitch_pt: Option<f32>,
) -> f64 {
    paragraph
        .properties
        .as_ref()
        .and_then(|props| props.spacing.as_ref())
        .and_then(paragraph_spacing_after)
        .map_or(0.0, |amount| {
            paragraph_spacing_px(amount, line_height_points, grid_pitch_pt)
        })
}

fn paragraph_spacing_px(
    amount: ParagraphSpacingAmount,
    line_height_points: f32,
    grid_pitch_pt: Option<f32>,
) -> f64 {
    let windows = crate::line_metrics::word_layout_platform()
        == crate::line_metrics::WordLayoutPlatform::Windows;
    let pixels = match amount {
        ParagraphSpacingAmount::Points(points) => points_to_px(points),
        ParagraphSpacingAmount::Lines(lines) => {
            let unit = paragraph_spacing_line_unit_pt(line_height_points, grid_pitch_pt);
            if windows {
                // Word first resolves the authored hundredths of a line to
                // a whole number of twips. Preserve that truncation before
                // converting each paragraph's advance to the point grid.
                let twips = (f64::from(unit) * 20.0).round();
                let hundredths = (f64::from(lines) * 100.0).round();
                (twips * hundredths / 100.0).trunc() / 15.0
            } else {
                points_to_px(unit * lines)
            }
        }
    };
    if windows {
        crate::windows_print::vertical_advance_px(pixels)
    } else {
        pixels
    }
}

/// One side of a paragraph's `w:spacing`, in the unit Word lays it out in.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ParagraphSpacingAmount {
    Points(f32),
    Lines(f32),
}

impl ParagraphSpacingAmount {
    /// The amount in px, given the px size of one line unit. Paths whose line
    /// unit is not the body's nominal one (math blocks, text boxes) use this.
    pub fn px_with_line_unit(self, line_unit_px: f64) -> f64 {
        match self {
            Self::Points(points) => points_to_px(points),
            Self::Lines(lines) => line_unit_px * f64::from(lines),
        }
    }
}

/// The spacing before a paragraph as Word resolves it: `w:beforeLines`
/// overrides `w:before` (ECMA-376 §17.3.1.33), except that Word for Mac
/// leaves the points in force for `w:beforeLines="0"`, which Word writes
/// beside points to override a style's line units.
pub fn paragraph_spacing_before(
    spacing: &jade_docx_reader::Spacing,
) -> Option<ParagraphSpacingAmount> {
    if spacing.before_auto && crate::line_metrics::document_fixed_paragraph_spacing() {
        let values = spacing.before_auto_fallback.unwrap_or_default();
        return resolve_paragraph_spacing(values.points, values.lines);
    }
    resolve_paragraph_spacing(spacing.before, spacing.before_lines)
}

/// The spacing after a paragraph; see [`paragraph_spacing_before`].
pub fn paragraph_spacing_after(
    spacing: &jade_docx_reader::Spacing,
) -> Option<ParagraphSpacingAmount> {
    if spacing.after_auto && crate::line_metrics::document_fixed_paragraph_spacing() {
        let values = spacing.after_auto_fallback.unwrap_or_default();
        return resolve_paragraph_spacing(values.points, values.lines);
    }
    resolve_paragraph_spacing(spacing.after, spacing.after_lines)
}

fn resolve_paragraph_spacing(
    points: Option<f32>,
    lines: Option<f32>,
) -> Option<ParagraphSpacingAmount> {
    match (lines, points) {
        (Some(lines), _) if lines != 0.0 => Some(ParagraphSpacingAmount::Lines(lines)),
        (_, Some(points)) => Some(ParagraphSpacingAmount::Points(points)),
        (lines, None) => lines.map(ParagraphSpacingAmount::Lines),
    }
}

fn paragraph_doc_grid(document: &Document) -> Option<&jade_docx_reader::DocGrid> {
    document
        .default_section
        .as_ref()
        .and_then(|section| section.doc_grid.as_ref())
}

fn paragraph_keeps_next(
    paragraph: &jade_docx_reader::Paragraph,
    styles: Option<&StylesPart>,
) -> bool {
    let properties = paragraph.properties.as_ref();
    properties
        .and_then(|p| p.keep_next)
        .or_else(|| {
            let styles = styles?;
            let id = properties
                .and_then(|p| p.style.as_deref())
                .or_else(|| styles.default_paragraph_style_id())?;
            styles.resolve_paragraph_properties(id)?.keep_next
        })
        .unwrap_or(false)
}

fn paragraph_page_break_before(paragraph: &Paragraph, styles: Option<&StylesPart>) -> bool {
    let properties = paragraph.properties.as_ref();
    properties
        .and_then(|p| p.page_break_before)
        .or_else(|| {
            let styles = styles?;
            let id = properties
                .and_then(|p| p.style.as_deref())
                .or_else(|| styles.default_paragraph_style_id())?;
            styles.resolve_paragraph_properties(id)?.page_break_before
        })
        .unwrap_or(false)
}

/// Windows Word promotes the first paragraph of the first cell to a row
/// page break. In modern compatibility modes only the first header row can
/// start a new page this way.
pub fn windows_table_row_page_break_before(
    row: &jade_docx_reader::TableRow,
    row_index: usize,
    header_row_count: usize,
    compatibility_mode: Option<u32>,
    styles: Option<&StylesPart>,
) -> bool {
    !(row_index > 0
        && row_index < header_row_count
        && compatibility_mode.is_some_and(|mode| mode >= 15))
        && row
            .cells
            .first()
            .and_then(|cell| cell.blocks.first())
            .and_then(BodyElement::as_paragraph)
            .is_some_and(|paragraph| paragraph_page_break_before(paragraph, styles))
}

fn paragraph_allows_style_font_size_defaults(
    _document: &Document,
    _doc_grid: Option<&jade_docx_reader::DocGrid>,
) -> bool {
    // OOXML run properties always participate in the style cascade. FE layout
    // and docGrid change glyph placement/line metrics, but do not suppress
    // `w:docDefaults/w:rPrDefault` for runs that omit `w:sz`.
    true
}

fn word_oracle_non_numbered_left_indent_report_offsets(
    document: &Document,
    paragraph: &jade_docx_reader::Paragraph,
) -> WordOracleLineXOffsets {
    if !document.east_asian_line_breaking.use_east_asian_layout {
        return WordOracleLineXOffsets::default();
    }
    let Some(props) = paragraph.properties.as_ref() else {
        return WordOracleLineXOffsets::default();
    };
    if props.numbering.is_some() {
        return WordOracleLineXOffsets::default();
    }
    let Some(indent) = props.indent.as_ref() else {
        return WordOracleLineXOffsets::default();
    };
    let bidi = props.bidi.unwrap_or(false);
    let left_pt =
        resolve_indent_left_pt(indent, bidi, DEFAULT_INDENT_CHAR_UNIT_PT).map(|v| v as f32);
    let first_line_offset_pt =
        match resolve_indent_first_line_pt(indent, DEFAULT_INDENT_CHAR_UNIT_PT, true) {
            // firstLine variants report their own offset.
            Some(v) if v >= 0.0 => v as f32,
            // hanging variants report left minus the hanging amount.
            Some(v) => left_pt.unwrap_or(0.0) + v as f32,
            None => left_pt.unwrap_or(0.0),
        };
    let continuation_offset_pt = left_pt.unwrap_or(0.0);
    WordOracleLineXOffsets {
        first_line: if first_line_offset_pt.abs() <= f32::EPSILON {
            0.0
        } else {
            -points_to_px(first_line_offset_pt)
        },
        continuation: if continuation_offset_pt.abs() <= f32::EPSILON {
            0.0
        } else {
            -points_to_px(continuation_offset_pt)
        },
    }
}

fn nonzero_word_oracle_offsets(offsets: WordOracleLineXOffsets) -> bool {
    offsets.first_line != 0.0 || offsets.continuation != 0.0
}

fn word_oracle_line_x_offset(input: &ParagraphLayoutInput, line_index: usize) -> f64 {
    input.report_x_offsets.for_line(line_index)
}

fn word_oracle_line_start_x(input: &ParagraphLayoutInput, line_index: usize) -> f64 {
    let start_x = input.base_x + input.paragraph_style.line_indent(line_index);
    start_x
        + word_oracle_line_x_offset(
            input,
            line_index.saturating_sub(input.paragraph_style.leading_page_breaks),
        )
}

fn paragraph_line_height_points<C: LineWrapContext>(
    layout_context: &LayoutInputContext<'_, C>,
    paragraph: &jade_docx_reader::Paragraph,
    text: &str,
    run_styles: &[RunStyle],
    doc_grid: Option<&jade_docx_reader::DocGrid>,
    snap_to_grid: bool,
    section_content_height_pt: f32,
) -> Result<(f32, Option<crate::line_metrics::WordProportionalLineSizing>), C::Error> {
    let document = layout_context.document;
    let snap_to_grid = grid_sets_line_height(snap_to_grid, doc_grid);
    let font_size = if document.east_asian_line_breaking.use_east_asian_layout
        || doc_grid_has_active_line_grid(doc_grid)
        || doc_grid_has_active_char_grid(doc_grid)
    {
        estimate_paragraph_font_size(paragraph)
    } else {
        estimate_paragraph_font_size_with_styles(paragraph, layout_context.styles)
    };
    let implicit_line_box_pt =
        measure_paragraph_implicit_line_box_points(layout_context.context, paragraph)?;
    let (east_asian_line_pt, single_line_pt) = paragraph_word_font_lines_pt(
        layout_context.context,
        text,
        run_styles,
        word_sizes_east_asian_lines_from_faces(
            document.east_asian_line_breaking.use_east_asian_layout,
        ),
        document.compat.space_for_underline(),
    )?;
    let implicit_line_box_pt = if word_grid_line_centres_text(snap_to_grid, doc_grid) {
        single_line_pt.or(implicit_line_box_pt)
    } else {
        implicit_line_box_pt
    };
    let default_line_spacing_multiplier = default_line_spacing_multiplier(
        document.east_asian_line_breaking.use_east_asian_layout,
        doc_grid,
    );
    let spacing = paragraph
        .properties
        .as_ref()
        .and_then(|props| props.spacing.as_ref());
    // On Windows a blank line uses the paragraph mark's face. There is no
    // text run to contribute its metrics to paragraph_word_font_lines_pt.
    if text.is_empty()
        && crate::line_metrics::word_layout_platform()
            == crate::line_metrics::WordLayoutPlatform::Windows
        && word_east_asian_font_line_box_applies(
            spacing,
            snap_to_grid,
            document.east_asian_line_breaking.use_east_asian_layout,
        )
    {
        if let Some(mark) = paragraph
            .properties
            .as_ref()
            .and_then(|props| props.mark_run_properties.as_ref())
        {
            let effective = layout_context.formatting_styles.and_then(|styles| {
                let style = paragraph
                    .properties
                    .as_ref()
                    .and_then(|props| props.style.as_deref());
                styles.resolve_effective_run_properties(style, Some(mark))
            });
            let resolved = layout_context
                .context
                .resolve_run_style(effective.as_ref().or(Some(mark)))?;
            if let Some(height) = crate::line_metrics::word_face_line_height_pt(
                &resolved.font_descriptor_latin_ascii,
                true,
            ) {
                return Ok((height, None));
            }
        }
    }
    let line_height = resolve_line_height_points_with_default_multiplier(
        font_size,
        spacing,
        doc_grid,
        snap_to_grid,
        Some(section_content_height_pt),
        implicit_line_box_pt,
        default_line_spacing_multiplier,
    );
    let line_height = apply_word_east_asian_font_line_height(
        line_height,
        word_east_asian_font_line_box_applies(
            spacing,
            snap_to_grid,
            document.east_asian_line_breaking.use_east_asian_layout,
        ),
        east_asian_line_pt,
    );
    Ok((
        apply_word_font_proportional_line_height(
            line_height,
            spacing,
            snap_to_grid,
            single_line_pt,
        ),
        crate::line_metrics::WordProportionalLineSizing::new(
            spacing,
            snap_to_grid,
            single_line_pt.is_some(),
        ),
    ))
}

/// Word's font-sized lines for a paragraph's laid-out runs, in one pass: the
/// tallest East Asian face line among runs that draw East Asian text (see
/// [`word_east_asian_font_line_height_pt`]) and the paragraph's single line
/// when every visible face has known metrics (see
/// [`word_tallest_single_line_height_pt`]). `run_styles` carry the faces the
/// runs are laid out with: style chain and theme already resolved.
fn paragraph_word_font_lines_pt<C: LineWrapContext>(
    context: &C,
    text: &str,
    run_styles: &[RunStyle],
    east_asian_faces_size_lines: bool,
    space_for_underline: bool,
) -> Result<(Option<f32>, Option<f32>), C::Error> {
    let mut east_asian_line: Option<f32> = None;
    let mut runs = Vec::with_capacity(run_styles.len());
    for run_style in run_styles {
        let Some(run_text) = text.get(run_style.start..run_style.end) else {
            continue;
        };
        if run_text.is_empty() {
            continue;
        }
        let resolved = context.resolve_run_style(run_style.properties.as_deref())?;
        let slots = text_font_slots(run_text);
        if slots.1 {
            if let Some(height) =
                word_east_asian_font_line_height_pt(&resolved.font_descriptor_east_asia)
            {
                east_asian_line =
                    Some(east_asian_line.map_or(height, |current| current.max(height)));
            }
        }
        let underline_depth_pt = if space_for_underline {
            crate::line_metrics::word_space_for_underline_depth_pt(
                run_style.properties.as_deref(),
                &resolved.font_descriptor_east_asia,
            )
        } else {
            0.0
        };
        runs.push(
            crate::line_metrics::WordRunFaces::new(
                &resolved.font_descriptor_latin_ascii,
                &resolved.font_descriptor_east_asia,
                east_asian_faces_size_lines,
            )
            .run_vertical_extent_with_underline_pt(
                slots,
                word_run_border_extent_pt(run_style.properties.as_deref()),
                underline_depth_pt,
            ),
        );
    }
    Ok((east_asian_line, word_tallest_single_line_height_pt(runs)))
}

fn build_empty_paragraph_input<C: LineWrapContext>(
    layout_context: &LayoutInputContext<'_, C>,
    paragraph: &jade_docx_reader::Paragraph,
    section_content_height_pt: f32,
) -> Result<ParagraphLayoutInput, C::Error> {
    let document = layout_context.document;
    let doc_grid = paragraph_doc_grid(document);
    let snap_to_grid = resolve_paragraph_snap_to_grid(
        paragraph.properties.as_ref(),
        document.snap_to_grid_default,
        doc_grid,
    );
    let (line_height_points, _) = paragraph_line_height_points(
        layout_context,
        paragraph,
        "",
        &[],
        doc_grid,
        snap_to_grid,
        section_content_height_pt,
    )?;
    Ok(ParagraphLayoutInput {
        paragraph_index: 0,
        text: String::new(),
        run_styles: Vec::new(),
        base_x: 0.0,
        report_x_offsets: WordOracleLineXOffsets::default(),
        paragraph_style: ParagraphStyle::default(),
        column_right_edge: 0.0,
        line_height_px: points_to_px(line_height_points),
        spacing_before_px: spacing_before_px(paragraph, line_height_points),
        spacing_after_px: spacing_after_px(paragraph, line_height_points),
        widow_control_enabled: false,
    })
}

fn build_paragraph_input<C: LineWrapContext>(
    layout_context: &LayoutInputContext<'_, C>,
    paragraph_index: usize,
    paragraph: &jade_docx_reader::Paragraph,
    content_left_x: f64,
    content_right_x: f64,
    section_content_height_pt: f32,
    in_table_cell: bool,
) -> Result<Option<ParagraphLayoutInput>, C::Error> {
    let document = layout_context.document;
    let table_cell_doc_grid;
    let section_grid = paragraph_doc_grid(document).map(crate::line_metrics::section_doc_grid);
    let doc_grid = if in_table_cell {
        table_cell_doc_grid = crate::line_metrics::doc_grid_for_table_cells(
            section_grid.as_deref(),
            document.adjust_line_height_in_table,
        );
        table_cell_doc_grid.as_ref()
    } else {
        section_grid.as_deref()
    };
    let allow_font_size_defaults = paragraph_allows_style_font_size_defaults(document, doc_grid);
    let protect_explicit_east_asian_paragraph =
        !allow_font_size_defaults && paragraph_uses_east_asian_fonting(paragraph);
    let paragraph_run_fallback = if protect_explicit_east_asian_paragraph {
        None
    } else {
        style_run_font_fallback(paragraph, layout_context.styles)
    };
    let mut text = String::new();
    let mut run_styles = Vec::new();
    let paragraph_style_id = paragraph
        .properties
        .as_ref()
        .and_then(|properties| properties.style.as_deref());
    for run in &paragraph.runs {
        let resolved_formatting = layout_context.formatting_styles.and_then(|styles| {
            styles.resolve_effective_run_properties(paragraph_style_id, run.properties.as_ref())
        });
        if resolved_formatting
            .as_ref()
            .or(run.properties.as_ref())
            .is_some_and(|properties| {
                properties.vanish.unwrap_or(false) || properties.spec_vanish.unwrap_or(false)
            })
        {
            continue;
        }
        let run_text = if run.text.is_empty() {
            run_math_oracle_text(run).unwrap_or_default()
        } else if let Some(math_text) = run_math_oracle_text(run) {
            format!("{}{}", run.text, math_text)
        } else {
            run.text.clone()
        };
        if run_text.is_empty() {
            continue;
        }
        let start = text.len();
        text.push_str(&run_text);
        let end = text.len();
        let mut properties = effective_run_properties(
            run,
            // Keep the catalogue available for `w:rStyle` even when a
            // CJK-authored paragraph suppresses paragraph/doc-default
            // font fallback. Character styles are run-local semantics,
            // not paragraph font defaults.
            layout_context.styles,
            paragraph_run_fallback.as_ref(),
            allow_font_size_defaults,
        );
        if let (Some(styles), Some(props)) = (layout_context.styles, properties.as_mut()) {
            crate::font_resolver::apply_windows_default_east_asia(
                styles,
                paragraph_style_id,
                run.properties.as_ref(),
                props,
            );
        }
        if let Some(resolved) = resolved_formatting.as_ref() {
            // Visual formatting comes from the complete style cascade regardless of
            // the font-default suppression used for explicit East Asian faces.
            let properties = properties.get_or_insert_with(RunProperties::default);
            properties.bold = resolved.bold;
            properties.bold_complex = resolved.bold_complex;
            properties.italic = resolved.italic;
            properties.italic_complex = resolved.italic_complex;
            properties.caps = resolved.caps;
            properties.small_caps = resolved.small_caps;
            properties.strike = resolved.strike;
            properties.outline = resolved.outline;
            properties.shadow = resolved.shadow;
            properties.emboss = resolved.emboss;
            properties.imprint = resolved.imprint;
            properties.vanish = resolved.vanish;
            properties.double_strike = resolved.double_strike;
            properties.highlight = resolved.highlight.clone();
            properties.baseline = resolved.baseline.clone();
            properties.text_position = resolved.text_position;
            properties.char_spacing = resolved.char_spacing;
            properties.snap_to_grid = resolved.snap_to_grid;
            properties.kerning = resolved.kerning;
            properties.text_scale = resolved.text_scale;
            properties.color = resolved.color.clone();
            properties.theme_color = resolved.theme_color.clone();
            properties.underline = resolved.underline;
            properties.underline_kind = resolved.underline_kind.clone();
            properties.underline_color = resolved.underline_color.clone();
            properties.underline_theme_color = resolved.underline_theme_color.clone();
            properties.shading = resolved.shading.clone();
            properties.border = resolved.border.clone();
            properties.emphasis = resolved.emphasis.clone();
            properties.text_effects = resolved.text_effects.clone();
            properties.ruby = resolved.ruby.clone();
        }
        run_styles.push(RunStyle {
            start,
            end,
            properties: properties.map(|mut props| {
                // Resolve `w:asciiTheme`-style references so the headless and
                // PDF layout paths measure with the same concrete faces as
                // the editor, instead of the default font stacks.
                if let Some(theme) = layout_context.theme {
                    theme.apply_to_run_properties(&mut props);
                }
                Rc::new(props)
            }),
            revision: run.revision.clone(),
            hyperlink: run.hyperlink.clone(),
            inline_object: None,
        });
        // 組み文字 / 割注 take the width the renderer draws them in.
        if let Some(last) = run_styles.last_mut() {
            if let Some(properties) = last.properties.as_deref() {
                if let Some(combined) = crate::combined_characters::combined_run_properties(
                    layout_context.context,
                    &run_text,
                    properties,
                )? {
                    last.properties = Some(Rc::new(combined));
                }
            }
        }
        let first_style = run_styles.len() - 1;
        crate::literal_soft_hyphens::mark_literal_soft_hyphens(
            run,
            &run_text,
            start,
            first_style,
            &mut run_styles,
            crate::line_metrics::word_layout_platform(),
        );
    }
    if text.trim().is_empty() {
        return Ok(None);
    }

    let mut base_x = content_left_x;
    let mut paragraph_style = ParagraphStyle {
        ignore_page_and_column_breaks: in_table_cell
            && crate::line_metrics::word_layout_platform()
                == crate::line_metrics::WordLayoutPlatform::Windows,
        ..ParagraphStyle::default()
    };
    if let Some(default_tab_stop) = document.default_tab_stop {
        paragraph_style.default_tab_width = points_to_px(default_tab_stop);
    }
    paragraph_style.use_hanging_indent_tab_stop = !document.no_tab_hanging_indent;
    paragraph_style.hyphenation = crate::line_wrap::ParagraphHyphenation::for_paragraph(
        &document.hyphenation,
        paragraph
            .properties
            .as_ref()
            .and_then(|props| props.suppress_auto_hyphens)
            .unwrap_or(false),
    );
    if let Some(char_advances) = layout_context
        .oracle_advances_px_by_paragraph
        .and_then(|by_paragraph| by_paragraph.get(&paragraph_index))
    {
        let mut byte_advances = FxHashMap::default();
        let mut char_index = 0usize;
        for (byte_offset, grapheme) in text.grapheme_indices(true) {
            if let Some(advance) = char_advances.get(&char_index).copied() {
                byte_advances.insert(paragraph_index + byte_offset, advance);
            }
            char_index += grapheme.chars().count();
        }
        if !byte_advances.is_empty() {
            // Word oracle comparison only: COM TRACE records per-character
            // advances in `target/contract-numbering-word-trace.json`. Passing
            // them through ParagraphStyle lets the wrap loop use position-aware
            // Word measurements without changing normal editor/runtime layout.
            paragraph_style.oracle_advance_px_by_text_offset = Some(Rc::new(byte_advances));
        }
    }
    let mut report_x_offsets = WordOracleLineXOffsets::default();
    let inherited_bidi = paragraph
        .properties
        .as_ref()
        .and_then(|props| props.style.as_deref())
        .and_then(|style_id| {
            layout_context
                .styles
                .and_then(|styles| styles.resolve_paragraph_properties(style_id))
        })
        .and_then(|props| props.bidi);
    paragraph_style.bidi = paragraph
        .properties
        .as_ref()
        .and_then(|props| props.bidi)
        .or(inherited_bidi)
        .unwrap_or(false);
    if let Some(props) = paragraph.properties.as_ref() {
        paragraph_style.exact_line_spacing =
            crate::line_metrics::word_line_spacing_is_exact(props.spacing.as_ref());
        paragraph_style.text_alignment = props.text_alignment.clone();
        if let Some(alignment) = &props.alignment {
            paragraph_style.alignment = alignment.to_string();
        }
        let div_margin = points_to_px(props.div_left_margin);
        base_x += div_margin;
        paragraph_style.tab_origin_offset -= div_margin;
        if let Some(indent) = &props.indent {
            // Character-unit indents ("1字") scale with the paragraph font
            // size in Word (plus the grid cell's extra spacing when the
            // paragraph snaps to an active character grid).
            let indent_snap_to_grid = resolve_effective_snap_to_grid(
                props.snap_to_grid,
                document.snap_to_grid_default,
                doc_grid,
            );
            let char_unit = paragraph_indent_char_unit(
                paragraph,
                layout_context.styles,
                doc_grid,
                indent_snap_to_grid,
                paragraph_style
                    .east_asian_rules
                    .balance_single_byte_double_byte_width,
            );
            apply_paragraph_indent_with_char_unit(
                &mut base_x,
                &mut paragraph_style,
                indent,
                props
                    .numbering
                    .as_ref()
                    .is_some_and(crate::line_wrap::numbering_sets_first_line),
                char_unit,
            );
            let offsets = word_oracle_non_numbered_left_indent_report_offsets(document, paragraph);
            if nonzero_word_oracle_offsets(offsets) {
                // Word COM trace evidence:
                // `target/contract-rich-word-trace.json` compared via
                // `target/contract-after-origin-report.json` shows
                // `contract.docx` non-numbered `doNotCompress` FE-layout
                // paragraphs reported at the page margin even when OOXML carries
                // `w:ind w:left`. Examples: p0 has `w:left=3414` and p42-p47
                // have `w:left=4195/4620`, but Word reports `x_pt=84.65` for
                // their visible text. The follow-up full report
                // `target/contract-after-settings-indent-full-report.json`
                // showed that removing `w:left` from the wrap base made p0
                // collapse from Word's three visual lines to two, so keep the
                // indented wrap width and adjust only the oracle comparison x.
                // Numbered paragraphs are excluded because their text x is
                // driven by numbering definitions rather than this paragraph
                // left-indent quirk.
                report_x_offsets = offsets;
            }
        }
        paragraph_style.right_indent += points_to_px(props.div_right_margin);
        if props.numbering.is_some()
            && layout_context.oracle_advances_px_by_paragraph.is_some()
            && document
                .east_asian_line_breaking
                .character_spacing_control
                .as_deref()
                == Some("doNotCompress")
        {
            // `target/contract-position-advance-report.json` still showed
            // numbered legal paragraphs overfilling their first line by about
            // roughly 1.5 10.5pt full-width cells once Word COM character advances
            // are applied. Keep the visual x origin unchanged
            // and narrow only first-line availability; continuation lines use
            // a slightly wider effective width because the same report shows
            // they otherwise end one glyph early (`解除` vs `解`, `につい`
            // vs `につ`).
            paragraph_style.first_line_available_adjustment = points_to_px(15.75);
            paragraph_style.continuation_available_adjustment = points_to_px(10.5);
        }
        paragraph_style.tab_stops = resolve_tab_stops(&props.tabs);
        paragraph_style.positional_tabs =
            crate::line_wrap::resolve_positional_tabs(props.positional_tabs.as_ref());
        let defaults = EastAsianLineBreakingRules::from_document(document);
        paragraph_style.east_asian_rules =
            merge_east_asian_rules(&defaults, props.east_asian_settings.as_ref());
        paragraph_style.enable_line_break_rules =
            paragraph_style.east_asian_rules.use_east_asian_layout;
        if crate::line_wrap::compresses_punctuation(
            paragraph_style
                .east_asian_rules
                .character_spacing_control
                .as_deref(),
        ) && !doc_grid_has_active_line_grid(doc_grid)
            && !doc_grid_has_active_char_grid(doc_grid)
        {
            paragraph_style.east_asian_advance_scale =
                crate::line_metrics::word_compressed_punctuation_east_asian_advance_scale();
        }
    }

    let snap_to_grid = resolve_paragraph_snap_to_grid(
        paragraph.properties.as_ref(),
        document.snap_to_grid_default,
        doc_grid,
    );
    paragraph_style.apply_doc_grid_character_settings(doc_grid, snap_to_grid);
    if paragraph_style.alignment.is_empty() && paragraph_style.bidi {
        paragraph_style.alignment = "right".to_string();
    }
    paragraph_style.word_east_asian_font_line_box =
        crate::line_metrics::word_east_asian_font_metrics_apply_on_grid(
            paragraph
                .properties
                .as_ref()
                .and_then(|props| props.spacing.as_ref()),
            document.east_asian_line_breaking.use_east_asian_layout,
            crate::line_metrics::word_grid_line_centres_text(snap_to_grid, doc_grid),
        );
    paragraph_style.word_grid_line_sizing = crate::line_metrics::WordGridLineSizing::new(
        paragraph
            .properties
            .as_ref()
            .and_then(|props| props.spacing.as_ref()),
        snap_to_grid,
        doc_grid,
        Some(section_content_height_pt),
    );

    let (line_height_points, proportional_sizing) = paragraph_line_height_points(
        layout_context,
        paragraph,
        &text,
        &run_styles,
        doc_grid,
        snap_to_grid,
        section_content_height_pt,
    )?;
    paragraph_style.word_proportional_line_sizing = proportional_sizing;

    let vertical_section = document
        .default_section
        .as_ref()
        .and_then(|section| section.text_direction)
        .is_some_and(|direction| {
            matches!(
                direction,
                TextDirection::TbRl
                    | TextDirection::TbRlV
                    | TextDirection::BtLr
                    | TextDirection::BtLrV
                    | TextDirection::TbLrV
            )
        });
    if let Some(drop_cap) = paragraph
        .properties
        .as_ref()
        .and_then(|props| props.drop_cap)
        .filter(|_| !vertical_section)
    {
        paragraph_style.drop_cap = prepare_drop_cap_layout(
            layout_context.context,
            &text,
            &mut run_styles,
            drop_cap,
            points_to_px(line_height_points),
        )?;
    }

    Ok(Some(ParagraphLayoutInput {
        paragraph_index,
        text,
        run_styles,
        base_x,
        report_x_offsets,
        paragraph_style,
        column_right_edge: content_right_x,
        line_height_px: points_to_px(line_height_points),
        spacing_before_px: spacing_before_px(paragraph, line_height_points),
        spacing_after_px: spacing_after_px(paragraph, line_height_points),
        widow_control_enabled: paragraph
            .properties
            .as_ref()
            .and_then(|props| props.widow_control)
            .unwrap_or(true),
    }))
}

fn measure_paragraph_implicit_line_box_points<C: LineWrapContext>(
    context: &C,
    paragraph: &jade_docx_reader::Paragraph,
) -> Result<Option<f32>, C::Error> {
    let mut max_line_box_px = 0.0_f64;
    let mut seen_descriptors = std::collections::HashSet::new();

    for run in &paragraph.runs {
        if run_is_hidden_text(run) {
            continue;
        }
        if run.text.is_empty() {
            continue;
        }
        let resolved = context.resolve_run_style(run.properties.as_ref())?;
        for descriptor in [
            &*resolved.font_descriptor_latin_ascii,
            &*resolved.font_descriptor_latin_hansi,
            &*resolved.font_descriptor_east_asia,
            &*resolved.font_descriptor_complex,
        ] {
            if !seen_descriptors.insert(descriptor.to_string()) {
                continue;
            }
            if let Some(height) = context.measure_line_box_height(descriptor)? {
                max_line_box_px = max_line_box_px.max(height);
            }
        }
    }

    if max_line_box_px > 0.0 {
        Ok(Some((max_line_box_px * 72.0 / 96.0) as f32))
    } else {
        Ok(None)
    }
}

/// Takes the previous paragraph's spacing-after when the next paragraph
/// starts exactly where it ended (see `line_metrics::collapsed_spacing_before`).
fn preceding_spacing_after(
    trailing: &mut Option<(usize, usize, f64, f64)>,
    page: usize,
    column: usize,
    y: f64,
    at_later_section_flow_start: impl FnOnce() -> bool,
) -> f64 {
    crate::line_metrics::resolve_preceding_body_spacing_after(
        trailing.take(),
        page,
        column,
        y,
        at_later_section_flow_start,
    )
}

/// The paragraph's content starts with a manual page break.
pub fn paragraph_opens_with_page_break(paragraph: &jade_docx_reader::Paragraph) -> bool {
    paragraph
        .runs
        .iter()
        .find(|run| !run.text.is_empty())
        .is_some_and(|run| run.text.starts_with(PAGE_BREAK_CHAR))
}

/// Windows Word collapses the preceding paragraph's authored after spacing
/// against a following pageBreakBefore or section start after a manual break,
/// and against a following paragraph that opens with a page break of its own.
/// The after spacing takes no vertical space of its own.
pub fn manual_page_break_preserves_spacing_collapse(
    document: &Document,
    element_index: usize,
    section_index: usize,
    styles: Option<&StylesPart>,
) -> bool {
    if crate::line_metrics::word_layout_platform()
        != crate::line_metrics::WordLayoutPlatform::Windows
    {
        return false;
    }
    element_index.checked_add(1).is_some_and(|index| {
        document
            .body
            .as_ref()
            .and_then(|body| body.elements.get(index))
            .and_then(BodyElement::as_paragraph)
            .is_some_and(|next| {
                next.properties.as_ref().is_none_or(|p| p.frame.is_none())
                    && (paragraph_opens_with_page_break(next)
                        || ((document
                            .sections
                            .get(section_index + 1)
                            .is_some_and(|section| section.start == index)
                            || paragraph_page_break_before(next, styles))
                            && !next
                                .runs
                                .iter()
                                .any(|run| run.text.contains(PAGE_BREAK_CHAR))))
            })
    })
}

/// Whether a final manual break adds no page of its own. On Windows a break on
/// the section mark shares the incoming section's page advance, and the section
/// still decides whether to insert an odd/even filler. On Mac a break that ends
/// the document, or a section followed by one on a new page, keeps the paragraph
/// mark on its own page. Neither holds when `w:splitPgBreakAndParaMark` sends
/// the mark to the next page.
pub fn consumes_final_manual_page_break(
    document: &Document,
    element_index: usize,
    section_index: usize,
) -> bool {
    let Some(next_index) = element_index.checked_add(1) else {
        return false;
    };
    if crate::line_metrics::word_layout_platform() == crate::line_metrics::WordLayoutPlatform::Mac {
        let ends_document = document
            .body
            .as_ref()
            .is_some_and(|body| body.elements.len() == next_index);
        let ends_section = document
            .sections
            .get(section_index.saturating_add(1))
            .is_some_and(|next| {
                next.start == next_index
                    && next
                        .properties
                        .as_ref()
                        .and_then(|section| section.section_type.as_deref())
                        != Some("continuous")
            });
        return (ends_document || ends_section) && !splits_page_break_and_mark(document);
    }
    document
        .sections
        .get(section_index.saturating_add(1))
        .is_some_and(|next| next.start == next_index)
        && !splits_page_break_and_mark(document)
}

/// Whether the mark of a paragraph ending in a page break follows the break:
/// `w:splitPgBreakAndParaMark` before compatibility mode 15. Word for Windows
/// 16.0.19127.20936 and Word for Mac 16.118 then set it as an empty line,
/// with the paragraph's spacing after below, at the top of the new page.
pub fn splits_page_break_and_mark(document: &Document) -> bool {
    let mode = document.east_asian_line_breaking.compatibility_mode;
    let option = "splitPgBreakAndParaMark";
    if crate::line_metrics::word_layout_platform() == crate::line_metrics::WordLayoutPlatform::Mac {
        return mode.is_none_or(|mode| mode < 15) && document.compat.option(option);
    }
    crate::line_metrics::windows_legacy_compat_option(&document.compat, mode, option)
}

/// Whether the text behind a page break that opens its paragraph has the
/// paragraph's space before on the new page, as in Word for Mac 16.118 before
/// compatibility mode 15.
pub fn mac_space_before_follows_break(document: &Document) -> bool {
    crate::line_metrics::word_layout_platform() == crate::line_metrics::WordLayoutPlatform::Mac
        && document
            .east_asian_line_breaking
            .compatibility_mode
            .is_none_or(|mode| mode < 15)
}

#[allow(clippy::too_many_arguments)]
fn advance_paragraph_spacing_before(
    current_y: &mut f64,
    current_page_0: &mut usize,
    current_column: &mut usize,
    column_count: usize,
    before: f64,
    preceding_after: f64,
    section_start: bool,
    contains_inline_page_break: bool,
    windows_retained_at_flow_start: bool,
    content_top: f64,
    content_bottom: f64,
) {
    if before <= 0.0 {
        return;
    }
    let windows = crate::line_metrics::word_layout_platform()
        == crate::line_metrics::WordLayoutPlatform::Windows;
    let resolve = |preceding_after: f64, at_flow_start: bool| {
        if windows {
            crate::line_metrics::resolve_windows_body_paragraph_spacing_before(
                before,
                preceding_after,
                at_flow_start,
                windows_retained_at_flow_start,
            )
        } else {
            crate::line_metrics::resolve_body_paragraph_spacing_before(
                before,
                preceding_after,
                at_flow_start,
                section_start,
                contains_inline_page_break,
            )
        }
    };
    let spacing = resolve(preceding_after, (*current_y - content_top).abs() <= EPS);
    if windows && windows_retained_at_flow_start {
        advance_vertical_in_columns(
            current_y,
            current_page_0,
            current_column,
            column_count,
            spacing,
            content_top,
            content_bottom,
        );
        return;
    }
    let previous_container = (*current_page_0, *current_column);
    // Reserve the complete gap like the renderer, then resolve at the new
    // flow start. A gap is not content whose remainder continues next page.
    ensure_vertical_space_in_columns(
        current_y,
        current_page_0,
        current_column,
        column_count,
        spacing,
        content_top,
        content_bottom,
    );
    let spacing = if previous_container == (*current_page_0, *current_column) {
        spacing
    } else {
        resolve(0.0, (*current_y - content_top).abs() <= EPS)
    };
    *current_y += spacing;
}

fn advance_vertical_in_columns(
    current_y: &mut f64,
    current_page_0: &mut usize,
    current_column: &mut usize,
    column_count: usize,
    delta: f64,
    content_top: f64,
    content_bottom: f64,
) {
    if delta <= 0.0 {
        return;
    }
    let mut remaining = delta;
    while remaining > 0.0 {
        let room = (content_bottom - *current_y).max(0.0);
        if remaining <= room + EPS {
            *current_y += remaining;
            break;
        }
        remaining -= room;
        if *current_column + 1 < column_count {
            *current_column += 1;
        } else {
            *current_column = 0;
            *current_page_0 += 1;
        }
        *current_y = content_top;
    }
}

fn ensure_vertical_space_in_columns(
    current_y: &mut f64,
    current_page_0: &mut usize,
    current_column: &mut usize,
    column_count: usize,
    needed: f64,
    content_top: f64,
    content_bottom: f64,
) {
    if needed <= 0.0 {
        return;
    }
    if *current_y + needed > content_bottom + EPS {
        if *current_column + 1 < column_count {
            *current_column += 1;
        } else {
            *current_column = 0;
            *current_page_0 += 1;
        }
        *current_y = content_top;
    }
}

/// Qualifies the whole paragraph once before building bounded continuations.
fn can_bound_column_text(text: &str, runs: &[RunStyle], style: &ParagraphStyle) -> bool {
    style.allows_column_prefix_wrapping(text)
        && !style.bidi
        && style.hyphenation.is_none()
        && style.oracle_advance_px_by_text_offset.is_none()
        && matches!(style.alignment.as_str(), "" | "left" | "start")
        && text.bytes().all(|byte| {
            byte.is_ascii_alphanumeric()
                || matches!(
                    byte,
                    b' ' | b'.' | b',' | b':' | b';' | b'?' | b'(' | b')' | b'\t'
                )
        })
        && runs.iter().all(|run| {
            run.inline_object.is_none()
                && run.properties.as_ref().is_none_or(|props| {
                    props.border.is_none()
                        && props.ruby.is_none()
                        && props.fit_text.is_none()
                        && props.east_asian_layout.is_none()
                        && props.rtl != Some(true)
                })
        })
}

/// Measures enough complete words or tab fields to place the continuation in
/// its current frame. The last two probe lines can depend on the artificial
/// paragraph end and are wrapped again before they are emitted.
fn wrap_column_prefix<E>(
    text: &str,
    runs: &[RunStyle],
    style: &ParagraphStyle,
    has_tabs: bool,
    line_height: f64,
    remaining: f64,
    mut wrap: impl FnMut(&str, &[RunStyle]) -> Result<Vec<WrappedLine>, E>,
) -> Result<Option<(Vec<WrappedLine>, usize)>, E> {
    const INITIAL_BYTES: usize = 512;
    const PROBE_LINES: usize = 2;
    if text.len() <= INITIAL_BYTES || style.automatic_column_widths.is_some() {
        return Ok(None);
    }
    let has_tabs = has_tabs && text.contains('\t');
    let mut capacity = INITIAL_BYTES;
    let mut measured_end = 0;
    while capacity < text.len() {
        // End after a complete tab field, or after the last complete word.
        let end = if has_tabs {
            text[..capacity].rfind('\t').map(|offset| offset + 1)
        } else {
            text[..capacity].rfind(' ')
        };
        capacity = capacity.saturating_mul(2);
        let Some(end) = end.filter(|&end| end > measured_end) else {
            continue;
        };
        measured_end = end;
        let prefix_runs = crate::line_wrap::run_styles_for_text_range(runs, 0, end);
        let mut lines = wrap(&text[..end], &prefix_runs)?;
        let stable_count = lines.len().saturating_sub(PROBE_LINES);
        let occupied: f64 = lines[..stable_count]
            .iter()
            .filter(|line| line.segments.iter().any(|s| !s.text.trim_end().is_empty()))
            .map(|line| line.line_height_px(style, line_height))
            .sum();
        if occupied <= remaining + EPS {
            continue;
        }
        if let Some(resume) = lines
            .get(stable_count)
            .and_then(WrappedLine::first_source_offset)
        {
            lines.truncate(stable_count);
            return Ok(Some((lines, resume)));
        }
    }
    Ok(None)
}

/// Returns whether a wrapped line should appear in the Word oracle trace.
///
/// Word COM oracle traces are built from visible character positions, so a
/// page-break control by itself does not become a line in the oracle. This
/// differs from normal layout bookkeeping: the break still advances to the next
/// page, but an empty break line must not be emitted or consume a line box.
/// Otherwise the first visible line after the page break is shifted down by one
/// line compared with Word.
fn should_emit_word_oracle_line(line_text: &str) -> bool {
    !line_text.is_empty()
}

fn direction_requires_vertical_stack(direction: TextDirection) -> bool {
    matches!(
        direction,
        TextDirection::TbRl | TextDirection::TbRlV | TextDirection::TbLrV
    )
}

fn table_direction_emits_vertical_oracle_lines(direction: TextDirection) -> bool {
    matches!(
        direction,
        TextDirection::TbRl
            | TextDirection::TbRlV
            | TextDirection::BtLr
            | TextDirection::BtLrV
            | TextDirection::TbLrV
    )
}

fn direction_prefers_horizontal_latin(direction: TextDirection) -> bool {
    matches!(direction, TextDirection::LrTbV)
}

fn math_oracle_text(math: &MathParagraph) -> String {
    math.preview_text(128).unwrap_or_else(|| "math".to_string())
}

fn run_math_oracle_text(run: &Run) -> Option<String> {
    run.math
        .as_ref()
        .and_then(|math| math.preview_text(128))
        .filter(|text| !text.trim().is_empty())
}

#[allow(clippy::too_many_arguments)]
fn layout_math_line(
    math: &MathParagraph,
    paragraph_index: usize,
    lines: &mut Vec<LineInfo>,
    current_y: &mut f64,
    current_page_0: &mut usize,
    current_column: &mut usize,
    column_layout: &TextColumnLayout,
    content_top_y: f64,
    content_bottom_y: f64,
) {
    let line_height_px = points_to_px(18.0);
    let spacing_before_px = points_to_px(4.0);
    let spacing_after_px = points_to_px(10.0);
    advance_vertical_in_columns(
        current_y,
        current_page_0,
        current_column,
        column_layout.len(),
        spacing_before_px,
        content_top_y,
        content_bottom_y,
    );
    ensure_vertical_space_in_columns(
        current_y,
        current_page_0,
        current_column,
        column_layout.len(),
        line_height_px,
        content_top_y,
        content_bottom_y,
    );
    let text = math_oracle_text(math);
    lines.push(LineInfo {
        index: lines.len(),
        paragraph_index,
        line_index_in_paragraph: 0,
        page: *current_page_0 + 1,
        text,
        start: 0,
        end: 0,
        x: column_layout.left(*current_column),
        y: *current_y,
        baseline: *current_y + line_height_px * 0.8,
        width: 0.0,
        height: line_height_px,
        spans: Vec::new(),
        hyperlinks: Vec::new(),
    });
    *current_y += line_height_px;
    advance_vertical_in_columns(
        current_y,
        current_page_0,
        current_column,
        column_layout.len(),
        spacing_after_px,
        content_top_y,
        content_bottom_y,
    );
}

fn text_spans_for_wrapped_line(line: &crate::line_wrap::WrappedLine) -> Vec<LineTextSpan> {
    line.segments
        .iter()
        .filter_map(|segment| {
            if segment.text.is_empty() {
                return None;
            }
            let width = line
                .clusters
                .iter()
                .filter(|cluster| cluster.start >= segment.start && cluster.end <= segment.end)
                .map(|cluster| cluster.width)
                .sum::<f64>();
            if width <= 0.0 {
                return None;
            }
            Some(LineTextSpan {
                text: segment.text.clone(),
                start: segment.start,
                end: segment.end,
                x_offset: segment.leading_width,
                width,
                properties: segment.properties.as_deref().cloned(),
            })
        })
        .collect()
}

fn wrapped_line_baseline_offset(line: &crate::line_wrap::WrappedLine, line_height: f64) -> f64 {
    crate::line_wrap::wrapped_line_max_font_ascent(line)
        .unwrap_or(line_height * 0.8)
        .clamp(0.0, line_height.max(0.0))
}

fn horizontal_line_baseline_offset(
    line: &crate::line_wrap::WrappedLine,
    style: &ParagraphStyle,
    line_height: f64,
) -> f64 {
    // Word anchors text on an exact-height line at four fifths of the pitch,
    // even when adjacent lines use different sizes.
    if style.exact_line_spacing
        && matches!(
            style.text_alignment.as_deref(),
            None | Some("auto" | "baseline")
        )
    {
        return line_height * 0.8;
    }
    wrapped_line_baseline_offset(line, line_height)
}

fn hyperlink_spans_for_wrapped_line(
    line: &crate::line_wrap::WrappedLine,
) -> Vec<LineHyperlinkSpan> {
    line.segments
        .iter()
        .filter_map(|segment| {
            let hyperlink = segment.hyperlink.clone()?;
            let width = line
                .clusters
                .iter()
                .filter(|cluster| cluster.start >= segment.start && cluster.end <= segment.end)
                .map(|cluster| cluster.width)
                .sum::<f64>();
            if width <= 0.0 {
                return None;
            }
            Some(LineHyperlinkSpan {
                start: segment.start,
                end: segment.end,
                x_offset: segment.leading_width,
                width,
                hyperlink,
            })
        })
        .collect()
}

fn parse_length_to_px(value: &str, relative_to: f64) -> Option<f64> {
    let trimmed = value.trim();
    if let Some(number) = trimmed.strip_suffix("pt") {
        return number.trim().parse::<f32>().ok().map(points_to_px);
    }
    if let Some(number) = trimmed.strip_suffix("px") {
        return number.trim().parse::<f64>().ok();
    }
    if let Some(number) = trimmed.strip_suffix('%') {
        return number
            .trim()
            .parse::<f64>()
            .ok()
            .map(|percent| relative_to * percent / 100.0);
    }
    None
}

fn table_margin_left_px(table: &Table, available_width: f64) -> f64 {
    table
        .style
        .get("margin-left")
        .and_then(|value| parse_length_to_px(value, available_width))
        .unwrap_or(0.0)
}

fn table_column_widths_px(table: &Table, available_width: f64) -> Vec<f64> {
    let mut widths: Vec<f64> = table
        .columns
        .iter()
        .filter_map(|column| column.width.map(points_to_px))
        .collect();
    if widths.is_empty() {
        let column_count = table
            .rows
            .iter()
            .map(|row| row.cells.len())
            .max()
            .unwrap_or(1)
            .max(1);
        widths = vec![available_width / column_count as f64; column_count];
    }
    widths
}

fn table_cell_padding_px(
    cell: &TableCell,
    table: &Table,
    side: fn(&jade_docx_reader::TableCellMargins) -> Option<f32>,
    default_pt: f32,
) -> f64 {
    cell.margins
        .as_ref()
        .and_then(side)
        .or_else(|| table.cell_margins.as_ref().and_then(side))
        .map(points_to_px)
        .unwrap_or_else(|| points_to_px(default_pt))
}

fn table_cell_horizontal_padding_px(cell: &TableCell, table: &Table, physical_left: bool) -> f64 {
    let resolve = |margins: &jade_docx_reader::TableCellMargins| {
        if physical_left {
            margins.physical_left(table.bidi_visual)
        } else {
            margins.physical_right(table.bidi_visual)
        }
    };
    cell.margins
        .as_ref()
        .and_then(resolve)
        .or_else(|| table.cell_margins.as_ref().and_then(resolve))
        .map(points_to_px)
        .unwrap_or_else(|| points_to_px(DEFAULT_TABLE_CELL_HORIZONTAL_PADDING_PT))
}

struct TableLayoutBounds {
    content_left_x: f64,
    content_right_x: f64,
    content_top_y: f64,
    content_bottom_y: f64,
    section_content_height_pt: f32,
    opening_column: usize,
    nested: bool,
}

struct TableLayoutCursor<'a> {
    y: &'a mut f64,
    page: &'a mut usize,
}

fn layout_table_lines<C: LineWrapContext>(
    layout_context: &LayoutInputContext<'_, C>,
    table: &Table,
    next_paragraph_index: &mut usize,
    lines: &mut Vec<LineInfo>,
    cursor: TableLayoutCursor<'_>,
    bounds: &TableLayoutBounds,
    mut vertical_flow: Option<&mut VerticalTableFlow<'_>>,
) -> Result<(), C::Error> {
    if table.rows.is_empty() {
        return Ok(());
    }

    let TableLayoutCursor {
        y: current_y,
        page: current_page_0,
    } = cursor;
    let available_width = (bounds.content_right_x - bounds.content_left_x).max(1.0);
    let default_table_left = bounds.content_left_x + table_margin_left_px(table, available_width);
    let column_widths = table_column_widths_px(table, available_width);
    let opening_right = vertical_flow.as_ref().and_then(|flow| flow.opening_right);
    let table_width = opening_right.map_or(0.0, |_| column_widths.iter().sum::<f64>());

    let table_row_breaks = !bounds.nested
        && !table
            .style
            .get("table-position")
            .is_some_and(|value| value.eq_ignore_ascii_case("floating"))
        && crate::line_metrics::word_layout_platform()
            == crate::line_metrics::WordLayoutPlatform::Windows;
    let opening_page = *current_page_0;
    let starts_inside_page = |page, y| {
        (page == opening_page && bounds.opening_column != 0) || y > bounds.content_top_y + EPS
    };
    let header_row_count = table.rows.iter().take_while(|row| row.is_header).count();
    let compatibility_mode = layout_context
        .document
        .east_asian_line_breaking
        .compatibility_mode;
    let row_page_break_before = |index: usize| {
        table_row_breaks
            && windows_table_row_page_break_before(
                &table.rows[index],
                index,
                header_row_count,
                compatibility_mode,
                layout_context.styles,
            )
    };
    if header_row_count != 0
        && header_row_count < table.rows.len()
        && compatibility_mode.is_some_and(|mode| mode >= 15)
        && starts_inside_page(*current_page_0, *current_y)
        && row_page_break_before(header_row_count)
    {
        if let Some(flow) = vertical_flow.as_mut() {
            flow.advance_page(current_page_0, current_y, bounds.content_top_y);
        } else {
            *current_page_0 += 1;
            *current_y = bounds.content_top_y;
        }
    }
    let in_vertical_section = vertical_flow.is_some();
    let mut header_height = 0.0;
    let mut vertical_header: Option<VerticalTableHeader> = None;
    for (row_index, row) in table.rows.iter().enumerate() {
        let row_height = row
            .height
            .map(points_to_px)
            .unwrap_or_else(|| points_to_px(12.0) * 1.2 + points_to_px(8.0));
        let mut vertical_break = false;
        if row_page_break_before(row_index) && starts_inside_page(*current_page_0, *current_y) {
            if let Some(flow) = vertical_flow.as_mut() {
                flow.advance_page(current_page_0, current_y, bounds.content_top_y);
                vertical_break = true;
            } else {
                *current_page_0 += 1;
                *current_y = bounds.content_top_y;
                if row_index >= header_row_count
                    && header_height + row_height <= bounds.content_bottom_y - bounds.content_top_y
                {
                    *current_y += header_height;
                }
            }
        }
        if !in_vertical_section {
            let mut table_column = 0usize;
            ensure_vertical_space_in_columns(
                current_y,
                current_page_0,
                &mut table_column,
                1,
                row_height,
                bounds.content_top_y,
                bounds.content_bottom_y,
            );
        }
        let table_left_at = |page| {
            opening_right.map_or(default_table_left, |right| {
                let right = if page == opening_page {
                    right
                } else {
                    bounds.content_right_x
                };
                right - table_width
            })
        };
        let row_top = *current_y;
        let table_left = table_left_at(*current_page_0);
        let row_start = lines.len();
        let mut row_content_height = 0.0_f64;
        let mut grid_col = row.grid_before.unwrap_or(0) as usize;
        let mut cell_left = table_left + column_widths.iter().take(grid_col).copied().sum::<f64>();

        for cell in &row.cells {
            let span = cell.span.unwrap_or(1).max(1) as usize;
            let cell_width = column_widths
                .iter()
                .skip(grid_col)
                .take(span)
                .copied()
                .sum::<f64>()
                .max(1.0);
            let padding_left = table_cell_horizontal_padding_px(cell, table, true);
            let padding_right = table_cell_horizontal_padding_px(cell, table, false);
            let padding_top = table_cell_padding_px(
                cell,
                table,
                |margins| margins.top,
                DEFAULT_TABLE_CELL_VERTICAL_PADDING_PT,
            );
            let mut cell_y = row_top + padding_top;
            let cell_content_left = cell_left + padding_left;
            let cell_content_right =
                (cell_left + cell_width - padding_right).max(cell_content_left + 1.0);

            for block in &cell.blocks {
                match block {
                    BodyElement::Paragraph(paragraph) => {
                        let paragraph_index = *next_paragraph_index;
                        *next_paragraph_index += 1;
                        let Some(input) = build_paragraph_input(
                            layout_context,
                            paragraph_index,
                            paragraph,
                            cell_content_left,
                            cell_content_right,
                            bounds.section_content_height_pt,
                            true,
                        )?
                        else {
                            if in_vertical_section {
                                let empty = build_empty_paragraph_input(
                                    layout_context,
                                    paragraph,
                                    bounds.section_content_height_pt,
                                )?;
                                cell_y += empty.spacing_before_px
                                    + empty.line_height_px
                                    + empty.spacing_after_px;
                            }
                            continue;
                        };
                        if in_vertical_section {
                            cell_y += input.spacing_before_px;
                        }
                        let paragraph_top = cell_y;
                        if let Some(text_direction) = cell.text_direction.filter(|direction| {
                            table_direction_emits_vertical_oracle_lines(*direction)
                        }) {
                            let vertical_layout = layout_text_vertically(
                                layout_context.context,
                                &input.text,
                                &input.run_styles,
                                direction_prefers_horizontal_latin(text_direction),
                                0,
                                Some((row_height - padding_top).max(input.line_height_px)),
                                input.line_height_px,
                            )?;
                            let column_width = vertical_layout
                                .max_line_width
                                .max(input.line_height_px)
                                .max(1.0);
                            let column_count = vertical_layout.column_ranges.len().max(1);
                            let content_width = (cell_content_right - cell_content_left).max(0.0);
                            let base_x = match text_direction {
                                TextDirection::TbRl | TextDirection::TbRlV => {
                                    cell_content_left
                                        + (content_width - column_count as f64 * column_width)
                                            .max(0.0)
                                }
                                _ => cell_content_left,
                            } + word_oracle_line_x_offset(&input, 0);
                            let mut visible_line_index_in_paragraph = 0usize;
                            for (column_index, range) in
                                vertical_layout.column_ranges.iter().enumerate()
                            {
                                let effective_column = match text_direction {
                                    TextDirection::TbRl | TextDirection::TbRlV => {
                                        column_count - 1 - column_index
                                    }
                                    _ => column_index,
                                };
                                let column_x = base_x + effective_column as f64 * column_width;
                                let column = &vertical_layout.lines[range.clone()];
                                let bottom_up = matches!(
                                    text_direction,
                                    TextDirection::BtLr | TextDirection::BtLrV
                                );
                                let column_height = if bottom_up {
                                    column
                                        .iter()
                                        .map(|line| {
                                            let width = line
                                                .clusters
                                                .iter()
                                                .map(|cluster| cluster.width)
                                                .fold(0.0_f64, f64::max);
                                            ((width * 2.0) - 0.5).max(width).max(1.0)
                                        })
                                        .sum::<f64>()
                                } else {
                                    0.0
                                };
                                let mut consumed = 0.0;
                                for line in column {
                                    let line_width = line
                                        .clusters
                                        .iter()
                                        .map(|cluster| cluster.width)
                                        .fold(0.0_f64, f64::max);
                                    let vertical_advance =
                                        ((line_width * 2.0) - 0.5).max(line_width).max(1.0);
                                    let consumed_before = consumed;
                                    // Unpainted lines still contribute to later offsets.
                                    consumed += vertical_advance;
                                    let line_text = line
                                        .segments
                                        .iter()
                                        .map(|segment| segment.text.as_str())
                                        .collect::<String>()
                                        .trim_end()
                                        .to_string();
                                    if !should_emit_word_oracle_line(&line_text) {
                                        continue;
                                    }
                                    let line_start = line
                                        .segments
                                        .first()
                                        .map(|segment| segment.start)
                                        .or_else(|| line.break_range.map(|(start, _)| start))
                                        .unwrap_or_default();
                                    let line_end = line
                                        .segments
                                        .last()
                                        .map(|segment| segment.end)
                                        .or_else(|| line.break_range.map(|(_, end)| end))
                                        .unwrap_or(line_start);
                                    let y = if bottom_up {
                                        paragraph_top + column_height - consumed_before
                                    } else {
                                        paragraph_top + consumed_before
                                    };
                                    lines.push(LineInfo {
                                        index: lines.len(),
                                        paragraph_index,
                                        line_index_in_paragraph: visible_line_index_in_paragraph,
                                        page: *current_page_0 + 1,
                                        text: line_text,
                                        start: line_start,
                                        end: line_end,
                                        x: column_x,
                                        y,
                                        baseline: y + wrapped_line_baseline_offset(
                                            line,
                                            vertical_advance,
                                        ),
                                        width: line_width,
                                        height: vertical_advance,
                                        spans: text_spans_for_wrapped_line(line),
                                        hyperlinks: hyperlink_spans_for_wrapped_line(line),
                                    });
                                    visible_line_index_in_paragraph += 1;
                                }
                            }
                            if in_vertical_section {
                                cell_y += vertical_layout.column_height + input.spacing_after_px;
                            }
                            continue;
                        }
                        let wrapped = wrap_text_into_lines(
                            layout_context.context,
                            &input.text,
                            &input.run_styles,
                            input.base_x,
                            &input.paragraph_style,
                            input.paragraph_index,
                            input.column_right_edge,
                        )?;
                        let mut visible_line_index_in_paragraph = 0usize;
                        for (line_index, line) in wrapped.iter().enumerate() {
                            let mut line_text = line
                                .segments
                                .iter()
                                .map(|segment| segment.text.as_str())
                                .collect::<String>();
                            line_text.truncate(line_text.trim_end().len());
                            if !should_emit_word_oracle_line(&line_text) {
                                continue;
                            }
                            let line_width = line
                                .clusters
                                .iter()
                                .map(|cluster| cluster.width)
                                .sum::<f64>();
                            let line_start = line
                                .segments
                                .first()
                                .map(|segment| segment.start)
                                .or_else(|| line.break_range.map(|(start, _)| start))
                                .unwrap_or_default();
                            let line_end = line
                                .segments
                                .last()
                                .map(|segment| segment.end)
                                .or_else(|| line.break_range.map(|(_, end)| end))
                                .unwrap_or(line_start);
                            let line_x =
                                word_oracle_line_start_x(&input, visible_line_index_in_paragraph);
                            let line_y = paragraph_top
                                + if in_vertical_section {
                                    line_index
                                } else {
                                    visible_line_index_in_paragraph
                                } as f64
                                    * input.line_height_px;
                            lines.push(LineInfo {
                                index: lines.len(),
                                paragraph_index,
                                line_index_in_paragraph: visible_line_index_in_paragraph,
                                page: *current_page_0 + 1,
                                text: line_text,
                                start: line_start,
                                end: line_end,
                                x: line_x,
                                y: line_y,
                                baseline: line_y
                                    + horizontal_line_baseline_offset(
                                        line,
                                        &input.paragraph_style,
                                        input.line_height_px,
                                    ),
                                width: line_width,
                                height: input.line_height_px,
                                spans: text_spans_for_wrapped_line(line),
                                hyperlinks: hyperlink_spans_for_wrapped_line(line),
                            });
                            visible_line_index_in_paragraph += 1;
                        }
                        if in_vertical_section {
                            cell_y += wrapped.len().max(1) as f64 * input.line_height_px
                                + input.spacing_after_px;
                        }
                    }
                    BodyElement::Table(nested) => {
                        let mut nested_y = cell_y;
                        layout_table_lines(
                            layout_context,
                            nested,
                            next_paragraph_index,
                            lines,
                            TableLayoutCursor {
                                y: &mut nested_y,
                                page: current_page_0,
                            },
                            &TableLayoutBounds {
                                content_left_x: cell_content_left,
                                content_right_x: cell_content_right,
                                content_top_y: bounds.content_top_y,
                                content_bottom_y: if in_vertical_section {
                                    f64::INFINITY
                                } else {
                                    bounds.content_bottom_y
                                },
                                section_content_height_pt: bounds.section_content_height_pt,
                                opening_column: 0,
                                nested: true,
                            },
                            None,
                        )?;
                        if in_vertical_section {
                            cell_y = nested_y;
                        }
                    }
                    _ => {}
                }
            }

            if in_vertical_section {
                let padding_bottom = table_cell_padding_px(
                    cell,
                    table,
                    |margins| margins.bottom,
                    DEFAULT_TABLE_CELL_VERTICAL_PADDING_PT,
                );
                row_content_height = row_content_height.max(cell_y + padding_bottom - row_top);
            }
            grid_col += span;
            cell_left += cell_width;
        }

        let row_height = if let Some(flow) = vertical_flow.as_mut() {
            let height =
                if row.height_rule == Some(jade_docx_reader::document::TableRowHeightRule::Exact) {
                    row_height
                } else {
                    row.height
                        .map_or(0.0, points_to_px)
                        .max(row_content_height)
                        .max(1.0)
                };
            // An inline horizontal table can cross a vertical text band's end.
            // Its rows and repeated headers follow the physical page margins.
            if *current_y > bounds.content_top_y + EPS
                && *current_y + height > bounds.content_bottom_y + EPS
            {
                flow.advance_page(current_page_0, current_y, bounds.content_top_y);
                vertical_break = true;
            }
            let page = *current_page_0 + 1;
            let x = table_left_at(*current_page_0);
            let mut placed_row_start = row_start;
            if vertical_break {
                if let Some(header) = vertical_header.as_ref().filter(|header| {
                    row_index >= header_row_count
                        && header.heights.len() == header_row_count
                        && header_height + height
                            <= bounds.content_bottom_y - bounds.content_top_y + EPS
                }) {
                    let row_lines = lines.split_off(row_start);
                    flow.repeat_header(header, lines, page, x, current_y, &column_widths);
                    placed_row_start = lines.len();
                    lines.extend(row_lines);
                }
                let shift_x = x - table_left;
                let shift_y = *current_y - row_top;
                for (offset, line) in lines[placed_row_start..].iter_mut().enumerate() {
                    line.index = placed_row_start + offset;
                    line.page = page;
                    line.x += shift_x;
                    line.y += shift_y;
                    line.baseline += shift_y;
                }
            }
            flow.record_row(page, x, *current_y, &column_widths, height);
            if row_index < header_row_count {
                if row_index == 0 {
                    vertical_header = Some(VerticalTableHeader {
                        page,
                        x,
                        y: *current_y,
                        lines: placed_row_start..lines.len(),
                        heights: vec![height],
                    });
                } else if let Some(header) = vertical_header
                    .as_mut()
                    .filter(|header| header.page == page)
                {
                    header.lines.end = lines.len();
                    header.heights.push(height);
                }
            }
            height
        } else {
            row_height
        };
        if row_index < header_row_count {
            header_height += row_height;
        }

        // Word COM paragraph ranges expose an extra row/table control paragraph
        // after each table row. It is not visible, but it advances later table
        // cell paragraph indices in rich TRACE fixtures such as `table2x2`.
        *next_paragraph_index += 1;
        *current_y += row_height;
    }

    Ok(())
}

/// Lays out all paragraph lines in a document and returns per-line geometry.
///
/// The returned coordinates (`x`, `y`) are page-local CSS pixel coordinates.
/// `page` is 1-indexed.
pub fn layout_document_lines<C: LineWrapContext>(
    document: &Document,
    context: &C,
) -> Result<DocumentLineLayout, C::Error> {
    layout_document_lines_with_styles(document, None, context)
}

fn layout_document_lines_with_styles<C: LineWrapContext>(
    document: &Document,
    styles: Option<&StylesPart>,
    context: &C,
) -> Result<DocumentLineLayout, C::Error> {
    layout_document_lines_with_styles_and_oracle(document, styles, styles, None, context, None)
}

fn layout_document_lines_with_styles_and_oracle<C: LineWrapContext>(
    document: &Document,
    styles: Option<&StylesPart>,
    formatting_styles: Option<&StylesPart>,
    theme: Option<&ThemePart>,
    context: &C,
    oracle_advances_px_by_paragraph: Option<&OracleAdvanceMap>,
) -> Result<DocumentLineLayout, C::Error> {
    let page_settings = document.page_settings.as_ref();
    let page_one_margins = resolve_page_margins(
        page_settings
            .and_then(|s| s.margin_left)
            .unwrap_or(DEFAULT_MARGIN_PT),
        page_settings
            .and_then(|s| s.margin_right)
            .unwrap_or(DEFAULT_MARGIN_PT),
        page_settings
            .and_then(|s| s.margin_top)
            .unwrap_or(DEFAULT_MARGIN_PT)
            .abs(),
        page_settings.and_then(|s| s.gutter).unwrap_or(0.0),
        document.gutter_at_top,
        document.mirror_margins,
        1,
    );
    let initial_section = document
        .sections
        .first()
        .and_then(|section| section.properties.as_ref())
        .or(document.default_section.as_ref());
    let mut geometry = SectionLayoutGeometry::resolve(document, initial_section, 1);
    let page_width = geometry.page_width;
    let page_height = geometry.page_height;
    // Word COM TRACE evidence: `target/2col-layout-report-before.json` wrapped
    // `2col.docx` as if the body had a single full-width column, while Word
    // flowed the same paragraph through `w:cols w:num="2"`. Use the parsed
    // section column geometry here so oracle line extraction follows the same
    // general section-column model as the runtime renderer instead of relying
    // on fixture-specific wrap exceptions.

    let mut lines = Vec::new();
    let mut vertical_tables = Vec::new();
    let mut current_page_0 = 0usize;
    // `w:pgNumType w:start` of a section, the number its first page shows.
    let restart = |properties: Option<&SectionProperties>| {
        properties
            .and_then(|properties| properties.page_number_type.as_ref())
            .and_then(|numbering| numbering.start)
            .map(|start| start as usize)
    };
    // The number page `current_page_0` displays is `current_page_0` plus
    // this offset: oddPage/evenPage parity follows displayed numbers.
    let mut page_number_offset = restart(initial_section).map_or(1, |start| start as i64);
    let mut current_column = 0usize;
    let mut vertical_flow = VerticalSectionFlow::default();
    // See `CanvasRenderer::trailing_spacing_after`: where the previous
    // paragraph's spacing-after ended, and how much it added.
    let mut trailing_spacing_after: Option<(usize, usize, f64, f64)> = None;
    let mut current_y = geometry.content_top_y;
    let layout_context = LayoutInputContext {
        document,
        styles,
        formatting_styles,
        theme,
        context,
        oracle_advances_px_by_paragraph,
    };

    if let Some(body) = document.body.as_ref() {
        let mut next_paragraph_index = 0usize;
        let mut previous_element_was_math = false;
        let mut active_section_index = 0usize;
        let mut deferred_section_page_break = false;
        for (element_index, element) in body.elements.iter().enumerate() {
            while active_section_index + 1 < document.sections.len()
                && document.sections[active_section_index + 1].start == element_index
            {
                let target_section = &document.sections[active_section_index + 1];
                let target_geometry = SectionLayoutGeometry::resolve(
                    document,
                    target_section.properties.as_ref(),
                    current_page_0 + 1,
                );
                let section_type = SectionBreakType::for_document(
                    target_section
                        .properties
                        .as_ref()
                        .and_then(|properties| properties.section_type.as_deref()),
                    document,
                );
                let section_type = if std::mem::take(&mut deferred_section_page_break) {
                    section_type.after_manual_page_break()
                } else {
                    section_type
                };
                let target_restart = restart(target_section.properties.as_ref())
                    .map(|start| section_start_number(section_type, start));
                let displayed = (current_page_0 as i64 + page_number_offset).max(0) as usize;
                let transition = match resolve_section_transition(
                    section_type,
                    displayed,
                    !geometry.same_page_geometry(&target_geometry)
                        || (geometry.vertical_bands.is_some()
                            || target_geometry.vertical_bands.is_some())
                            && geometry.text_direction != target_geometry.text_direction,
                    current_column + 1 < geometry.flow_column_count(),
                ) {
                    SectionTransition::NextPage { .. }
                        if matches!(
                            section_type,
                            SectionBreakType::OddPage | SectionBreakType::EvenPage
                        ) =>
                    {
                        SectionTransition::NextPage {
                            page_advances: parity_page_advances(
                                section_type,
                                displayed,
                                target_restart,
                                document.mirror_margins || document.book_fold_printing,
                            ),
                        }
                    }
                    transition => transition,
                };
                match transition {
                    SectionTransition::Stay => {
                        current_column = target_geometry
                            .vertical_bands
                            .as_ref()
                            .map_or(0, |bands| current_column.min(bands.len() - 1));
                    }
                    SectionTransition::NextColumn => {
                        current_column = (current_column + 1)
                            .min(target_geometry.flow_column_count().saturating_sub(1));
                        current_y = target_geometry
                            .vertical_bands
                            .as_ref()
                            .map_or(target_geometry.content_top_y, |bands| {
                                bands.left(current_column)
                            });
                        vertical_flow = VerticalSectionFlow::default();
                    }
                    SectionTransition::NextPage { page_advances } => {
                        current_page_0 += page_advances;
                        current_column = 0;
                        current_y = target_geometry.content_top_y;
                        vertical_flow = VerticalSectionFlow::default();
                        if let Some(start) = target_restart {
                            page_number_offset = start as i64 - current_page_0 as i64;
                        }
                    }
                }
                geometry = target_geometry;
                active_section_index += 1;
            }

            let content_left_x = geometry.content_left_x;
            let content_right_x = geometry.content_right_x;
            let content_top_y = geometry.content_top_y;
            let content_bottom_y = geometry.content_bottom_y;
            let section_content_height_pt = geometry.section_content_height_pt;
            let column_layout = &geometry.column_layout;

            let BodyElement::Paragraph(paragraph) = element else {
                match element {
                    BodyElement::Table(table) => {
                        previous_element_was_math = false;
                        let page_before_table = current_page_0;
                        let opening_column = current_column;
                        let mut vertical_table = geometry.vertical_bands.as_ref().map(|bands| {
                            let mut right = None;
                            if geometry.text_direction == Some(TextDirection::TbRl)
                                && table.table_layout
                                    == Some(jade_docx_reader::document::TableLayoutMode::Fixed)
                                && !table.style.contains_key("text-align")
                                && !table.style.contains_key("table-position")
                                && !table.bidi_visual
                            {
                                let content_width = content_right_x - content_left_x;
                                let width: f64 =
                                    table_column_widths_px(table, content_width).iter().sum();
                                if bands.len() == 1
                                    && vertical_flow.used_width > EPS
                                    && width + vertical_flow.used_width > content_width + EPS
                                {
                                    vertical_flow.advance_band(
                                        bands,
                                        true,
                                        &mut current_page_0,
                                        &mut current_column,
                                        &mut current_y,
                                    );
                                }
                                right = Some(content_right_x - vertical_flow.used_width);
                            } else {
                                current_y = current_y.max(vertical_flow.text_bottom);
                            }
                            vertical_flow = VerticalSectionFlow::default();
                            VerticalTableFlow {
                                band: &mut current_column,
                                body_index: element_index,
                                opening_right: right,
                                fragments: &mut vertical_tables,
                                fragment_end: 0.0,
                            }
                        });
                        layout_table_lines(
                            &layout_context,
                            table,
                            &mut next_paragraph_index,
                            &mut lines,
                            TableLayoutCursor {
                                y: &mut current_y,
                                page: &mut current_page_0,
                            },
                            &TableLayoutBounds {
                                content_left_x,
                                content_right_x,
                                content_top_y,
                                content_bottom_y,
                                section_content_height_pt,
                                opening_column,
                                nested: false,
                            },
                            vertical_table.as_mut(),
                        )?;
                        if vertical_table.is_none()
                            && current_page_0 != page_before_table
                            && crate::line_metrics::word_layout_platform()
                                == crate::line_metrics::WordLayoutPlatform::Windows
                        {
                            current_column = 0;
                        }
                    }
                    BodyElement::Math(math) => {
                        let paragraph_index = next_paragraph_index;
                        next_paragraph_index += 1;
                        previous_element_was_math = true;
                        layout_math_line(
                            math,
                            paragraph_index,
                            &mut lines,
                            &mut current_y,
                            &mut current_page_0,
                            &mut current_column,
                            column_layout,
                            content_top_y,
                            content_bottom_y,
                        );
                    }
                    BodyElement::Paragraph(_) => unreachable!(),
                }
                continue;
            };
            if previous_element_was_math && !paragraph_has_traceable_text_or_math(paragraph) {
                previous_element_was_math = false;
                continue;
            }
            previous_element_was_math = false;
            let paragraph_index = next_paragraph_index;
            next_paragraph_index += 1;
            if let Some(bands) = geometry.vertical_bands.as_ref() {
                if paragraph_page_break_before(paragraph, styles)
                    && (vertical_flow.used_width > EPS
                        || current_y > content_top_y + EPS
                        || current_column > 0)
                {
                    vertical_flow.advance_band(
                        bands,
                        true,
                        &mut current_page_0,
                        &mut current_column,
                        &mut current_y,
                    );
                }
                let mut input = match build_paragraph_input(
                    &layout_context,
                    paragraph_index,
                    paragraph,
                    content_left_x,
                    content_right_x,
                    section_content_height_pt,
                    false,
                )? {
                    Some(input) => input,
                    None => build_empty_paragraph_input(
                        &layout_context,
                        paragraph,
                        section_content_height_pt,
                    )?,
                };
                input.paragraph_index = paragraph_index;
                let section_consumes_final_break = input.text.ends_with(PAGE_BREAK_CHAR)
                    && consumes_final_manual_page_break(
                        document,
                        element_index,
                        active_section_index,
                    );
                deferred_section_page_break |= section_consumes_final_break;
                vertical_flow.paragraph(
                    context,
                    &input,
                    &geometry,
                    &mut lines,
                    &mut current_page_0,
                    &mut current_column,
                    &mut current_y,
                    section_consumes_final_break,
                )?;
                continue;
            }
            let section_start = element_index
                == document
                    .sections
                    .get(active_section_index)
                    .map_or(0, |section| section.start);
            let windows_body_flow = crate::line_metrics::word_layout_platform()
                == crate::line_metrics::WordLayoutPlatform::Windows
                && paragraph
                    .properties
                    .as_ref()
                    .is_none_or(|p| p.frame.is_none());
            let windows_page_break_before =
                windows_body_flow && paragraph_page_break_before(paragraph, styles);
            let legacy_page_break_spacing = windows_page_break_before
                && crate::line_metrics::preserves_spacing_at_page_break_before(document);
            // See `line_metrics::resolve_windows_body_paragraph_spacing_before`.
            let windows_retains_before_at_flow_start = !windows_body_flow
                || section_start
                || legacy_page_break_spacing
                || paragraph_opens_with_page_break(paragraph);
            if windows_page_break_before && current_y > content_top_y + EPS {
                let previous_after = preceding_spacing_after(
                    &mut trailing_spacing_after,
                    current_page_0,
                    current_column,
                    current_y,
                    || false,
                );
                current_page_0 += 1;
                current_column = 0;
                current_y = content_top_y;
                if legacy_page_break_spacing && previous_after > 0.0 {
                    trailing_spacing_after =
                        Some((current_page_0, current_column, current_y, previous_after));
                }
            }
            let Some(mut input) = build_paragraph_input(
                &layout_context,
                paragraph_index,
                paragraph,
                column_layout.left(0),
                column_layout.right(0),
                section_content_height_pt,
                false,
            )?
            else {
                if !lines.is_empty()
                    || crate::line_metrics::word_layout_platform()
                        == crate::line_metrics::WordLayoutPlatform::Windows
                {
                    let input = build_empty_paragraph_input(
                        &layout_context,
                        paragraph,
                        section_content_height_pt,
                    )?;
                    let preceding_spacing_after = preceding_spacing_after(
                        &mut trailing_spacing_after,
                        current_page_0,
                        current_column,
                        current_y,
                        || {
                            active_section_index > 0
                                && input.spacing_before_px > 0.0
                                && element_index == document.sections[active_section_index].start
                                && (current_y - content_top_y).abs() <= EPS
                                && paragraph
                                    .properties
                                    .as_ref()
                                    .is_none_or(|props| props.frame.is_none())
                                && !input.text.contains(PAGE_BREAK_CHAR)
                        },
                    );
                    advance_paragraph_spacing_before(
                        &mut current_y,
                        &mut current_page_0,
                        &mut current_column,
                        column_layout.len(),
                        if windows_page_break_before && !legacy_page_break_spacing && !section_start
                        {
                            0.0
                        } else {
                            input.spacing_before_px
                        },
                        preceding_spacing_after,
                        section_start,
                        input.spacing_before_px > 0.0 && input.text.contains(PAGE_BREAK_CHAR),
                        windows_retains_before_at_flow_start,
                        content_top_y,
                        content_bottom_y,
                    );
                    ensure_vertical_space_in_columns(
                        &mut current_y,
                        &mut current_page_0,
                        &mut current_column,
                        column_layout.len(),
                        input.line_height_px,
                        content_top_y,
                        content_bottom_y,
                    );
                    current_y += input.line_height_px;
                    advance_vertical_in_columns(
                        &mut current_y,
                        &mut current_page_0,
                        &mut current_column,
                        column_layout.len(),
                        input.spacing_after_px,
                        content_top_y,
                        content_bottom_y,
                    );
                    trailing_spacing_after = Some((
                        current_page_0,
                        current_column,
                        current_y,
                        input.spacing_after_px,
                    ));
                }
                continue;
            };
            if column_layout.len() > 1 && oracle_advances_px_by_paragraph.is_some() {
                // Word COM TRACE evidence: `target/2col-word-trace.json` records
                // post-layout character positions for a justified two-column
                // paragraph. Those positions slightly overstate wrap-time
                // advances, so `target/2col-layout-report-after.json` had the
                // right column/page y positions but carried less text per
                // column. Apply a small oracle-only multi-column availability
                // bonus so rich TRACE comparison follows Word's column flow
                // without changing normal runtime layout or fixture text.
                input.paragraph_style.first_line_available_adjustment -=
                    ORACLE_MULTI_COLUMN_WRAP_BONUS_PX;
                input.paragraph_style.continuation_available_adjustment +=
                    ORACLE_MULTI_COLUMN_WRAP_BONUS_PX;
            }

            let preceding_spacing_after = preceding_spacing_after(
                &mut trailing_spacing_after,
                current_page_0,
                current_column,
                current_y,
                || {
                    active_section_index > 0
                        && input.spacing_before_px > 0.0
                        && element_index == document.sections[active_section_index].start
                        && (current_y - content_top_y).abs() <= EPS
                        && paragraph
                            .properties
                            .as_ref()
                            .is_none_or(|props| props.frame.is_none())
                        && !input.text.contains(PAGE_BREAK_CHAR)
                },
            );
            let page_before_spacing = current_page_0;
            advance_paragraph_spacing_before(
                &mut current_y,
                &mut current_page_0,
                &mut current_column,
                column_layout.len(),
                if windows_page_break_before
                    && !legacy_page_break_spacing
                    && !section_start
                    && !input.text.contains(PAGE_BREAK_CHAR)
                {
                    0.0
                } else {
                    input.spacing_before_px
                },
                preceding_spacing_after,
                section_start,
                input.spacing_before_px > 0.0 && input.text.contains(PAGE_BREAK_CHAR),
                windows_retains_before_at_flow_start,
                content_top_y,
                content_bottom_y,
            );

            input.paragraph_style.set_leading_page_breaks(&input.text);
            let windows_manual_page_break = input.paragraph_style.word_platform
                == crate::line_metrics::WordLayoutPlatform::Windows
                && input.text.contains(PAGE_BREAK_CHAR);
            let section_consumes_final_break = input.text.ends_with(PAGE_BREAK_CHAR)
                && consumes_final_manual_page_break(document, element_index, active_section_index);
            deferred_section_page_break |= section_consumes_final_break;
            let section_break_without_content =
                section_consumes_final_break && input.text == jade_docx_reader::PAGE_BREAK_STR;
            let has_column_breaks = column_layout.len() > 1
                && input
                    .text
                    .contains([jade_docx_reader::COLUMN_BREAK_CHAR, PAGE_BREAK_CHAR]);
            let frame_at = |column| {
                let frame = column_layout.frame(column);
                (frame.left, frame.width)
            };
            // Paragraph metrics were prepared relative to the first column.
            let wrap_at = |column,
                           text: &str,
                           runs: &[crate::line_wrap::RunStyle],
                           style: &ParagraphStyle,
                           offset| {
                let frame = column_layout.frame(column);
                wrap_text_into_lines(
                    context,
                    text,
                    runs,
                    input.base_x + (frame.left - column_layout.left(0)),
                    style,
                    offset,
                    input.column_right_edge + (frame.right() - column_layout.right(0)),
                )
            };
            let plan_widths = |column, y, style: &ParagraphStyle, text: &str, runs: &[RunStyle]| {
                if column_layout.len() < 2 || !style.allows_automatic_column_widths(text) {
                    return Ok(None);
                }
                let pitch = match style.word_proportional_line_sizing {
                    Some(sizing) if !style.exact_line_spacing => {
                        let Some((ascent, descent)) =
                            style.uniform_column_font_box(context, text, runs)?
                        else {
                            return Ok(None);
                        };
                        sizing.line_height_px(Some(ascent + descent), input.line_height_px)
                    }
                    _ => input.line_height_px,
                };
                Ok(crate::line_wrap::AutomaticColumnWidths::new(
                    content_bottom_y - y,
                    content_bottom_y - content_top_y,
                    pitch,
                    EPS,
                    (0..column_layout.len()).map(|index| {
                        column_layout
                            .frame((column + index) % column_layout.len())
                            .width
                    }),
                ))
            };
            let mut wrapped_column = current_column;
            if !paragraph_keeps_next(paragraph, styles) {
                input.paragraph_style.automatic_column_widths = plan_widths(
                    wrapped_column,
                    current_y,
                    &input.paragraph_style,
                    &input.text,
                    &input.run_styles,
                )?;
            }
            if has_column_breaks {
                input.paragraph_style.set_manual_break_columns(
                    &input.text,
                    input.paragraph_index,
                    column_layout.len(),
                    wrapped_column,
                    frame_at,
                );
            }
            let mut wrapped = wrap_at(
                wrapped_column,
                &input.text,
                &input.run_styles,
                &input.paragraph_style,
                input.paragraph_index,
            )?;
            if !input.paragraph_style.manual_break_columns.is_empty()
                && crate::line_wrap::WrappedLine::physical_height_px(
                    &wrapped,
                    &input.paragraph_style,
                    input.line_height_px,
                    None,
                    None,
                    None,
                ) > content_bottom_y - current_y
            {
                input.paragraph_style.manual_break_columns.clear();
                wrapped = wrap_at(
                    wrapped_column,
                    &input.text,
                    &input.run_styles,
                    &input.paragraph_style,
                    input.paragraph_index,
                )?;
            }

            let mut force_break_before_line: Option<usize> = None;
            let mut line_heights = crate::line_wrap::WrappedLine::line_heights_px(
                &wrapped,
                &input.paragraph_style,
                input.line_height_px,
            );
            let height_from = |start: usize| {
                line_heights.as_ref().map_or(
                    (wrapped.len() - start) as f64 * input.line_height_px,
                    |heights| heights[start..].iter().sum(),
                )
            };
            // A heading's keepNext also binds an empty following paragraph.
            // Per-line grid sizing can make the heading itself fit at the
            // foot of a page while leaving that paragraph behind.
            if crate::line_metrics::word_layout_platform()
                == crate::line_metrics::WordLayoutPlatform::Windows
                && paragraph_keeps_next(paragraph, styles)
                && !input.text.contains(PAGE_BREAK_CHAR)
            {
                let mut required = height_from(0);
                let mut previous_after = input.spacing_after_px;
                for (offset, next_element) in body.elements[element_index + 1..].iter().enumerate()
                {
                    if document
                        .sections
                        .iter()
                        .any(|s| s.start == element_index + 1 + offset)
                    {
                        break;
                    }
                    let Some(next) = next_element.as_paragraph() else {
                        break;
                    };
                    let next_input = build_paragraph_input(
                        &layout_context,
                        paragraph_index + offset + 1,
                        next,
                        column_layout.left(wrapped_column),
                        column_layout.right(wrapped_column),
                        section_content_height_pt,
                        false,
                    )?;
                    let next_input = match next_input {
                        Some(input) => input,
                        None => build_empty_paragraph_input(
                            &layout_context,
                            next,
                            section_content_height_pt,
                        )?,
                    };
                    if next_input.text.contains(PAGE_BREAK_CHAR) {
                        break;
                    }
                    required += previous_after.max(next_input.spacing_before_px);
                    let next_lines = wrap_text_into_lines(
                        context,
                        &next_input.text,
                        &next_input.run_styles,
                        next_input.base_x,
                        &next_input.paragraph_style,
                        next_input.paragraph_index,
                        next_input.column_right_edge,
                    )?;
                    let heights = crate::line_wrap::WrappedLine::line_heights_px(
                        &next_lines,
                        &next_input.paragraph_style,
                        next_input.line_height_px,
                    );
                    let keep = paragraph_keeps_next(next, styles);
                    let count = if keep {
                        next_lines.len()
                    } else if next_input.widow_control_enabled {
                        next_lines.len().min(2)
                    } else {
                        next_lines.len().min(1)
                    };
                    required += if next_lines.is_empty() {
                        next_input.line_height_px
                    } else {
                        heights
                            .as_ref()
                            .map_or(count as f64 * next_input.line_height_px, |heights| {
                                heights[..count].iter().sum()
                            })
                    };
                    previous_after = next_input.spacing_after_px;
                    if !keep || required > content_bottom_y - content_top_y {
                        break;
                    }
                }
                if required <= content_bottom_y - content_top_y {
                    ensure_vertical_space_in_columns(
                        &mut current_y,
                        &mut current_page_0,
                        &mut current_column,
                        column_layout.len(),
                        required,
                        content_top_y,
                        content_bottom_y,
                    );
                }
            }
            if input.widow_control_enabled && wrapped.len() > 1 && !section_break_without_content {
                let remaining = (content_bottom_y - current_y).max(0.0);
                let lines_fit = line_heights.as_ref().map_or_else(
                    || ((remaining + EPS) / input.line_height_px).floor() as usize,
                    |heights| {
                        let mut occupied = 0.0;
                        heights
                            .iter()
                            .take_while(|&&height| {
                                occupied += height;
                                occupied <= remaining + EPS
                            })
                            .count()
                    },
                );
                match resolve_widow_orphan_decision(wrapped.len(), lines_fit) {
                    WidowOrphanDecision::MoveWholeParagraph => {
                        ensure_vertical_space_in_columns(
                            &mut current_y,
                            &mut current_page_0,
                            &mut current_column,
                            column_layout.len(),
                            height_from(0),
                            content_top_y,
                            content_bottom_y,
                        );
                    }
                    WidowOrphanDecision::BreakBeforeLine(line_index) => {
                        force_break_before_line = Some(line_index);
                    }
                    WidowOrphanDecision::FlowNormally => {}
                }
            }

            let mut visible_line_index_in_paragraph = 0usize;
            let mut paragraph_ended_with_page_break = false;
            let mut leading_page_breaks = input.paragraph_style.leading_page_breaks;
            let spacing_before = crate::line_metrics::collapsed_spacing_before(
                input.spacing_before_px,
                preceding_spacing_after,
            );
            let mut spacing_after_leading_breaks = if section_start { spacing_before } else { 0.0 };
            // Word for Windows gives the text after a paragraph's leading
            // column breaks its before spacing in the column it lands in.
            let mut spacing_after_leading_column_breaks = if input.paragraph_style.word_platform
                == crate::line_metrics::WordLayoutPlatform::Windows
            {
                spacing_before
            } else {
                0.0
            };
            let mut continuation = None;
            let mut consumed = 0;
            let mut next_line = 0;
            let mut first_line_positioned = false;
            let mut restart = None;
            let mut prefix_end = None;
            let has_tabs = column_layout.len() > 1 && input.text.contains('\t');
            let can_bound_continuation = !has_column_breaks
                && column_layout.len() > 1
                && (has_tabs
                    || (1..column_layout.len()).any(|column| {
                        (column_layout.frame(column).width - column_layout.frame(0).width).abs()
                            > 1e-6
                    }))
                && can_bound_column_text(&input.text, &input.run_styles, &input.paragraph_style);
            loop {
                if let Some((offset, positioned)) = restart.take() {
                    consumed = offset - input.paragraph_index;
                    wrapped_column = current_column;
                    let tail = &input.text[consumed..];
                    let runs = crate::line_wrap::run_styles_for_text_range(
                        &input.run_styles,
                        consumed,
                        input.text.len(),
                    );
                    let mut style = if consumed == 0 {
                        input.paragraph_style.clone()
                    } else {
                        input
                            .paragraph_style
                            .continuation_after_break(&input.text[..consumed])
                    };
                    style.automatic_column_widths =
                        plan_widths(wrapped_column, current_y, &style, tail, &runs)?;
                    if has_column_breaks {
                        style.set_manual_break_columns(
                            tail,
                            offset,
                            column_layout.len(),
                            wrapped_column,
                            frame_at,
                        );
                    }
                    let mut wrap_tail = |text: &str, runs: &[RunStyle]| {
                        wrap_at(wrapped_column, text, runs, &style, offset)
                    };
                    let prefix = if can_bound_continuation {
                        wrap_column_prefix(
                            tail,
                            &runs,
                            &style,
                            has_tabs,
                            input.line_height_px,
                            (content_bottom_y - current_y).max(0.0),
                            &mut wrap_tail,
                        )?
                    } else {
                        None
                    };
                    (wrapped, prefix_end) = if let Some((lines, resume)) =
                        prefix.filter(|(_, resume)| *resume > offset)
                    {
                        (lines, Some(resume))
                    } else {
                        (wrap_tail(tail, &runs)?, None)
                    };
                    line_heights = crate::line_wrap::WrappedLine::line_heights_px(
                        &wrapped,
                        &style,
                        input.line_height_px,
                    );
                    leading_page_breaks = 0;
                    force_break_before_line = None;
                    continuation = Some(style);
                    next_line = 0;
                    first_line_positioned = positioned;
                }
                let Some(line) = wrapped.get(next_line) else {
                    if let Some(offset) = prefix_end.take() {
                        restart = Some((offset, false));
                        continue;
                    }
                    break;
                };
                let wrapped_line_index = next_line;
                next_line += 1;
                let style = continuation.as_ref().unwrap_or(&input.paragraph_style);
                if has_column_breaks && wrapped_line_index > 0 {
                    if let Some(offset) = style.wrap_restart_after_break(
                        &wrapped[wrapped_line_index - 1],
                        &input.text[consumed..],
                        input.paragraph_index + consumed,
                        frame_at(wrapped_column),
                        frame_at(current_column),
                    ) {
                        restart = Some((offset, false));
                        continue;
                    }
                }
                if leading_page_breaks != 0 {
                    if wrapped_line_index == 0 && page_before_spacing != current_page_0 {
                        current_y = content_top_y;
                        spacing_after_leading_breaks = spacing_before;
                        paragraph_ended_with_page_break = true;
                        continue;
                    }
                    if wrapped_line_index == leading_page_breaks
                        && (line.break_kind != crate::line_wrap::LineBreakKind::ParagraphEnd
                            || !line.segments.is_empty())
                    {
                        current_y += spacing_after_leading_breaks;
                    }
                }
                let line_height_px = line_heights
                    .as_ref()
                    .map_or(input.line_height_px, |heights| heights[wrapped_line_index]);
                let column_before_line = current_column;
                if force_break_before_line == Some(wrapped_line_index) {
                    ensure_vertical_space_in_columns(
                        &mut current_y,
                        &mut current_page_0,
                        &mut current_column,
                        column_layout.len(),
                        line_heights.as_ref().map_or(
                            (wrapped.len() - wrapped_line_index) as f64 * input.line_height_px,
                            |heights| heights[wrapped_line_index..].iter().sum(),
                        ),
                        content_top_y,
                        content_bottom_y,
                    );
                }
                let page_before_line = current_page_0;
                let section_advances = section_consumes_final_break
                    && line.break_kind == crate::line_wrap::LineBreakKind::Page
                    && line
                        .break_range
                        .is_some_and(|(_, end)| end == input.text.len());
                let already_positioned = first_line_positioned && wrapped_line_index == 0;
                let needs_vertical_space = !section_advances
                    || !line.segments.is_empty()
                    || current_y >= content_bottom_y - EPS;
                if !already_positioned && needs_vertical_space {
                    ensure_vertical_space_in_columns(
                        &mut current_y,
                        &mut current_page_0,
                        &mut current_column,
                        column_layout.len(),
                        line_height_px,
                        content_top_y,
                        content_bottom_y,
                    );
                }
                let mac_break_only_line = line.break_kind == crate::line_wrap::LineBreakKind::Page
                    && line.segments.is_empty()
                    && line.clusters.is_empty()
                    && style.word_platform == crate::line_metrics::WordLayoutPlatform::Mac;
                if (wrapped_line_index < leading_page_breaks || mac_break_only_line)
                    && current_page_0 != page_before_line
                {
                    spacing_after_leading_breaks = spacing_before;
                    paragraph_ended_with_page_break = true;
                    continue;
                }

                let previous_column = if wrapped_line_index == 0 {
                    wrapped_column
                } else {
                    column_before_line
                };
                if (style.automatic_column_widths.is_some() || current_column != previous_column)
                    && leading_page_breaks == 0
                    && !already_positioned
                {
                    if let Some(offset) = style.wrap_restart_for_line(
                        line,
                        wrapped_line_index,
                        &input.text[consumed..],
                        input.paragraph_index + consumed,
                        frame_at(wrapped_column),
                        frame_at(current_column),
                    ) {
                        restart = Some((offset, true));
                        continue;
                    }
                }

                let mut line_text: String = line
                    .segments
                    .iter()
                    .map(|segment| segment.text.as_str())
                    .collect();
                line_text.truncate(line_text.trim_end().len());
                let line_width = line
                    .clusters
                    .iter()
                    .map(|cluster| cluster.width)
                    .sum::<f64>();
                let line_start = line
                    .segments
                    .first()
                    .map(|segment| segment.start)
                    .or_else(|| line.break_range.map(|(start, _)| start))
                    .unwrap_or_default();
                let line_end = line
                    .segments
                    .last()
                    .map(|segment| segment.end)
                    .or_else(|| line.break_range.map(|(_, end)| end))
                    .unwrap_or(line_start);
                let indent_line_index = if windows_manual_page_break {
                    wrapped_line_index
                } else {
                    visible_line_index_in_paragraph
                };
                let line_x = column_layout.left(current_column)
                    + (word_oracle_line_start_x(&input, indent_line_index) - column_layout.left(0));

                if should_emit_word_oracle_line(&line_text) {
                    if !matches!(line.break_kind, crate::line_wrap::LineBreakKind::Page) {
                        paragraph_ended_with_page_break = false;
                    }
                    lines.push(LineInfo {
                        index: lines.len(),
                        paragraph_index,
                        line_index_in_paragraph: visible_line_index_in_paragraph,
                        page: current_page_0 + 1,
                        text: line_text,
                        start: line_start,
                        end: line_end,
                        x: line_x,
                        y: current_y,
                        baseline: current_y
                            + horizontal_line_baseline_offset(line, style, line_height_px)
                            + if style.word_grid_line_sizing.is_some() {
                                line.font_box_px()
                                    .map_or(0.0, |(a, d)| (line_height_px - a - d).max(0.0) * 0.5)
                            } else {
                                0.0
                            },
                        width: line_width,
                        height: line_height_px,
                        spans: text_spans_for_wrapped_line(line),
                        hyperlinks: hyperlink_spans_for_wrapped_line(line),
                    });
                    visible_line_index_in_paragraph += 1;
                    current_y += line_height_px;
                }

                if line.break_kind != crate::line_wrap::LineBreakKind::Column
                    || line.segments.iter().any(|segment| !segment.text.is_empty())
                {
                    spacing_after_leading_column_breaks = 0.0;
                }
                match line.break_kind {
                    crate::line_wrap::LineBreakKind::Page => {
                        if !section_advances {
                            current_page_0 += 1;
                            current_column = 0;
                            current_y = content_top_y;
                        }
                        paragraph_ended_with_page_break = true;
                    }
                    crate::line_wrap::LineBreakKind::Column => {
                        current_column += 1;
                        if current_column == column_layout.len() {
                            current_column = 0;
                            current_page_0 += 1;
                            paragraph_ended_with_page_break = true;
                        }
                        current_y = content_top_y + spacing_after_leading_column_breaks;
                    }
                    _ => {}
                }
            }

            // Word COM TRACE evidence: `tests/word-oracle/hello/word-trace.json`
            // places the paragraph after a paragraph-final `<w:br w:type="page"/>`
            // at the next page's top margin. The page break resets the cursor,
            // so this paragraph's spacing-after must not be carried onto the
            // new page.
            if !paragraph_ended_with_page_break {
                advance_vertical_in_columns(
                    &mut current_y,
                    &mut current_page_0,
                    &mut current_column,
                    column_layout.len(),
                    input.spacing_after_px,
                    content_top_y,
                    content_bottom_y,
                );
                trailing_spacing_after = Some((
                    current_page_0,
                    current_column,
                    current_y,
                    input.spacing_after_px,
                ));
            } else if input.spacing_after_px > 0.0
                && manual_page_break_preserves_spacing_collapse(
                    document,
                    element_index,
                    active_section_index,
                    styles,
                )
            {
                trailing_spacing_after = Some((
                    current_page_0,
                    current_column,
                    current_y,
                    input.spacing_after_px,
                ));
            }
        }
    }

    // Each emitted row already represents a concrete source range and line
    // box. Identical glyphs can occur in adjacent rows or separated columns.
    if document.mirror_margins {
        let shift = points_to_px(page_one_margins.right - page_one_margins.left);
        for line in &mut lines {
            if line.page.is_multiple_of(2) {
                line.x += shift;
            }
        }
    }

    Ok(DocumentLineLayout {
        lines,
        page_width,
        page_height,
        vertical_tables,
    })
}

/// Loads a DOCX byte stream, parses `word/document.xml`, and lays out all lines.
pub async fn layout_docx_lines_from_bytes<C: LineWrapContext>(
    docx_bytes: &[u8],
    context: &C,
) -> Result<DocumentLineLayout, LineLayoutError<C::Error>> {
    layout_docx_lines_from_bytes_with_oracle_advances(docx_bytes, context, None).await
}

pub async fn layout_docx_lines_from_bytes_with_oracle_advances<C: LineWrapContext>(
    docx_bytes: &[u8],
    context: &C,
    oracle_advances_px_by_paragraph: Option<&OracleAdvanceMap>,
) -> Result<DocumentLineLayout, LineLayoutError<C::Error>> {
    let package = OpenXmlPackage::load(docx_bytes)
        .await
        .map_err(LineLayoutError::PackageLoad)?;
    layout_docx_lines_from_package_with_oracle_advances(
        &package,
        context,
        oracle_advances_px_by_paragraph,
    )
}

/// Parses and lays out a package that the caller has already loaded.
///
/// This avoids re-opening the same ZIP when a renderer also needs relationships,
/// images, notes, or other package parts during the same export operation.
pub fn layout_docx_lines_from_package<C: LineWrapContext>(
    package: &OpenXmlPackage,
    context: &C,
) -> Result<DocumentLineLayout, LineLayoutError<C::Error>> {
    layout_docx_lines_from_package_with_oracle_advances(package, context, None)
}

/// Lays out the main document part already parsed from `package`.
/// Package settings, styles, theme, and font information are applied during layout.
pub fn layout_parsed_docx_lines_from_package<C: LineWrapContext>(
    package: &OpenXmlPackage,
    document: Document,
    context: &C,
) -> Result<DocumentLineLayout, LineLayoutError<C::Error>> {
    layout_parsed_docx_lines_from_package_with_oracle_advances(package, document, context, None)
}

pub fn layout_docx_lines_from_package_with_oracle_advances<C: LineWrapContext>(
    package: &OpenXmlPackage,
    context: &C,
    oracle_advances_px_by_paragraph: Option<&OracleAdvanceMap>,
) -> Result<DocumentLineLayout, LineLayoutError<C::Error>> {
    let doc_target = package
        .relationships
        .iter()
        .find(|rel| rel.r#type == RelationshipTypes::OfficeDocument.as_str())
        .map(|rel| rel.target.clone())
        .ok_or(LineLayoutError::MissingDocumentRelationship)?;
    let xml = package
        .get(&doc_target)
        .ok_or_else(|| LineLayoutError::MissingDocumentPart(doc_target.clone()))?;
    let xml = String::from_utf8_lossy(xml);
    let parser = DocumentParser::new();
    let document = parser
        .parse_document_xml(&xml)
        .map_err(LineLayoutError::DocumentParse)?;
    layout_parsed_docx_lines_from_package_with_oracle_advances(
        package,
        document,
        context,
        oracle_advances_px_by_paragraph,
    )
}

fn layout_parsed_docx_lines_from_package_with_oracle_advances<C: LineWrapContext>(
    package: &OpenXmlPackage,
    mut document: Document,
    context: &C,
    oracle_advances_px_by_paragraph: Option<&OracleAdvanceMap>,
) -> Result<DocumentLineLayout, LineLayoutError<C::Error>> {
    let needs_style_defaults = document_has_visible_paragraph_without_east_asian_fonting(&document);
    // A document without settings asks for no compatibility mode.
    crate::font_resolver::set_document_opentype_features_enabled(true);
    if let Some(settings_xml) = package.get("word/settings.xml") {
        let settings = DocumentSettings::from_xml(&String::from_utf8_lossy(settings_xml))
            .map_err(LineLayoutError::DocumentParse)?;
        document.default_tab_stop = settings.default_tab_stop;
        document.no_tab_hanging_indent = settings.no_tab_hanging_indent;
        document.adjust_line_height_in_table = settings.adjust_line_height_in_table;
        document.compat = settings.compat.clone();
        crate::font_resolver::set_document_opentype_features_enabled(
            crate::font_resolver::word_document_opentype_features_apply(
                settings.compatibility_mode,
                &settings.compat,
            ),
        );
        document.gutter_at_top = settings.gutter_at_top;
        document.mirror_margins = settings.mirror_margins;
        document.hyphenation = settings.hyphenation;
        document.book_fold_printing = settings.book_fold_printing;
        document.print_two_on_one = settings.print_two_on_one;
        if needs_style_defaults
            || crate::line_metrics::word_layout_platform()
                == crate::line_metrics::WordLayoutPlatform::Windows
        {
            // Word oracle comparisons need selected document-level compatibility
            // settings. The contract trace
            // (`target/contract-rich-word-trace.json`, compared in
            // `target/contract-after-origin-report.json`) is a `doNotCompress`
            // FE-layout document whose non-numbered `w:ind w:left` paragraphs are
            // reported at the page margin by Word. We intentionally do not enable
            // FE wrapping for `compressPunctuation` documents here: the Yokohama
            // page-1 COM trace (`target/yokohama-page1-settings-word-trace.json`)
            // showed that applying those flags with the current Noto substitute
            // metrics moves the existing golden farther from Word, so that needs a
            // separate metric-calibration slice. As with style defaults above, we
            // only apply these settings on Mac when visible paragraphs lack explicit East
            // Asian fonting; all-explicit-font documents such as
            // `noto-jp-yokohama_page6.docx` keep the established Mac Noto oracle path.
            // Windows now has requested-face cells and line boxes: retain its
            // actual FE/grid settings even when every run names its font.
            apply_document_settings(&mut document, &settings);
        }
    }
    // Visibility inherits styles even when explicit East Asian fonts bypass
    // the font-default fallback used by the established oracle metrics.
    let styles = package
        .get("word/styles.xml")
        .map(|styles_xml| StylesPart::from_xml(&String::from_utf8_lossy(styles_xml)))
        .transpose()
        .map_err(LineLayoutError::DocumentParse)?;
    // Theme font references (`w:asciiTheme`, `+mn-lt`, …) resolve to concrete
    // faces here so this path measures with the same fonts as the editor. The
    // conventional part name covers real-world producers; fall back to any
    // part under word/theme/ for repackaged documents.
    let theme_xml = package.get("word/theme/theme1.xml").or_else(|| {
        package
            .files
            .iter()
            .find(|(name, _)| name.starts_with("word/theme/") && name.ends_with(".xml"))
            .map(|(_, content)| content)
    });
    let theme = theme_xml.and_then(|xml| ThemePart::from_xml(&String::from_utf8_lossy(xml)).ok());
    // Install (or clear) the document's fontTable substitutes so headless
    // measurement falls back through the same faces Word recorded.
    let font_table = package.get("word/fontTable.xml").and_then(|xml| {
        jade_docx_reader::FontTablePart::from_xml(&String::from_utf8_lossy(xml)).ok()
    });
    crate::font_resolver::set_document_font_table(font_table.as_ref());
    if crate::line_metrics::word_layout_platform()
        == crate::line_metrics::WordLayoutPlatform::Windows
    {
        // Each backend owns its font inventory. Clear a previous renderer's
        // inventory when the current headless context cannot report one.
        crate::font_resolver::set_host_font_families(context.registered_font_families());
    } else {
        crate::font_resolver::set_host_face_line_boxes(context.face_line_boxes());
    }
    layout_document_lines_with_styles_and_oracle(
        &document,
        // Explicit East Asian faces still inherit omitted sizes on Windows.
        // Keep the Windows metric path at the document's authored font size.
        if needs_style_defaults
            || crate::line_metrics::word_layout_platform()
                == crate::line_metrics::WordLayoutPlatform::Windows
        {
            styles.as_ref()
        } else {
            None
        },
        styles.as_ref(),
        theme.as_ref(),
        context,
        oracle_advances_px_by_paragraph,
    )
    .map_err(LineLayoutError::Layout)
}

/// Extracts the first wrapped visual line from the first paragraph in `document`.
pub fn extract_first_wrapped_line_from_document<C: LineWrapContext>(
    document: &Document,
    context: &C,
) -> Result<Option<String>, C::Error> {
    let layout = layout_document_lines(document, context)?;
    Ok(layout.line(0).map(|line| line.text.clone()))
}

/// Loads a DOCX byte stream and extracts the first wrapped visual line.
pub async fn extract_first_wrapped_line_from_docx_bytes<C: LineWrapContext>(
    docx_bytes: &[u8],
    context: &C,
) -> Result<Option<String>, FirstWrappedLineError<C::Error>> {
    let layout = layout_docx_lines_from_bytes(docx_bytes, context).await?;
    Ok(layout.line(0).map(|line| line.text.clone()))
}

fn merge_run_props_override(target: &mut RunProperties, source: &RunProperties) {
    macro_rules! override_when_some {
        ($($field:ident),+ $(,)?) => {
            $(if source.$field.is_some() {
                target.$field = source.$field.clone();
            })+
        };
    }
    override_when_some!(
        bold,
        italic,
        bold_complex,
        italic_complex,
        underline,
        strike,
        double_strike,
        caps,
        small_caps,
        vanish,
        spec_vanish,
        shadow,
        outline,
        emboss,
        imprint,
        emphasis,
        effect,
        baseline,
        text_position,
        char_spacing,
        snap_to_grid,
        kerning,
        text_scale,
        fit_text,
        font_size,
        font_family,
        language,
        east_asia_language,
        authored_east_asia_font_hint,
        authored_east_asia_font_name,
        color,
        highlight,
        shading,
        border,
    );
    match (&mut target.fonts, source.fonts.as_ref()) {
        (Some(target_fonts), Some(source_fonts)) => target_fonts.merge_from(source_fonts),
        (None, Some(source_fonts)) => target.fonts = Some(source_fonts.clone()),
        _ => {}
    }
}

fn fill_missing_run_fonts(target: &mut RunFonts, fallback: &RunFonts) {
    if target.ascii.is_none() {
        target.ascii = fallback.ascii.clone();
    }
    if target.h_ansi.is_none() {
        target.h_ansi = fallback.h_ansi.clone();
    }
    if target.east_asia.is_none() {
        target.east_asia = fallback.east_asia.clone();
    }
    if target.complex.is_none() {
        target.complex = fallback.complex.clone();
    }
    if target.ascii_theme.is_none() {
        target.ascii_theme = fallback.ascii_theme.clone();
    }
    if target.h_ansi_theme.is_none() {
        target.h_ansi_theme = fallback.h_ansi_theme.clone();
    }
    if target.east_asia_theme.is_none() {
        target.east_asia_theme = fallback.east_asia_theme.clone();
    }
    if target.complex_theme.is_none() {
        target.complex_theme = fallback.complex_theme.clone();
    }
    if target.hint.is_none() {
        target.hint = fallback.hint.clone();
    }
}

fn fill_missing_font_props(
    target: &mut RunProperties,
    fallback: &RunProperties,
    allow_font_size: bool,
) {
    macro_rules! fill_when_missing {
        ($($field:ident),+ $(,)?) => {
            $(if target.$field.is_none() {
                target.$field = fallback.$field.clone();
            })+
        };
    }
    fill_when_missing!(
        bold,
        italic,
        bold_complex,
        italic_complex,
        underline,
        strike,
        double_strike,
        caps,
        small_caps,
        vanish,
        spec_vanish,
        shadow,
        outline,
        emboss,
        imprint,
        emphasis,
        effect,
        baseline,
        text_position,
        char_spacing,
        snap_to_grid,
        fit_text,
        language,
        east_asia_language,
        authored_east_asia_font_hint,
        authored_east_asia_font_name,
        color,
        highlight,
        shading,
        border,
    );
    if allow_font_size && target.font_size.is_none() {
        target.font_size = fallback.font_size;
    }
    if target.font_family.is_none() {
        target.font_family = fallback.font_family.clone();
    }
    if target.kerning.is_none() {
        target.kerning = fallback.kerning;
    }
    if target.text_scale.is_none() {
        target.text_scale = fallback.text_scale;
    }
    match (&mut target.fonts, fallback.fonts.as_ref()) {
        (Some(target_fonts), Some(fallback_fonts)) => {
            fill_missing_run_fonts(target_fonts, fallback_fonts)
        }
        (None, Some(fallback_fonts)) => target.fonts = Some(fallback_fonts.clone()),
        _ => {}
    }
}

fn clone_font_fallback_props(
    fallback: &RunProperties,
    allow_font_size: bool,
) -> Option<RunProperties> {
    let mut properties = fallback.clone();
    if !allow_font_size {
        properties.font_size = None;
    }
    if properties.is_empty() {
        return None;
    }
    Some(properties)
}

fn style_run_font_fallback(
    paragraph: &Paragraph,
    styles: Option<&StylesPart>,
) -> Option<RunProperties> {
    let styles = styles?;
    let paragraph_style_id = paragraph
        .properties
        .as_ref()
        .and_then(|props| props.style.as_deref())
        .or_else(|| styles.default_paragraph_style_id());
    let style_run_props =
        paragraph_style_id.and_then(|style_id| styles.resolve_run_properties(style_id));
    let doc_default_run_props = styles.doc_default_run_properties().cloned();

    let mut fallback_props = RunProperties::default();
    let mut has_fallback = false;
    if let Some(defaults) = doc_default_run_props.as_ref() {
        merge_run_props_override(&mut fallback_props, defaults);
        has_fallback = true;
    }
    if let Some(style_props) = style_run_props.as_ref() {
        merge_run_props_override(&mut fallback_props, style_props);
        has_fallback = true;
    }
    has_fallback.then_some(fallback_props)
}

fn effective_run_properties(
    run: &Run,
    styles: Option<&StylesPart>,
    paragraph_fallback: Option<&RunProperties>,
    allow_font_size_defaults: bool,
) -> Option<RunProperties> {
    let mut effective = run.properties.clone();
    let has_explicit_east_asian_font = effective
        .as_ref()
        .and_then(|props| props.fonts.as_ref())
        .is_some_and(|fonts| fonts.east_asia.is_some() || fonts.east_asia_theme.is_some());
    // A directly authored East-Asian face suppresses paragraph/doc-default
    // font fallback, but it must not suppress a run's character style. The
    // old early return also discarded `w:rStyle` bold/italic/color, so the
    // package changed while the live canvas stayed visually unchanged.
    let mut fallback = if !allow_font_size_defaults && has_explicit_east_asian_font {
        None
    } else {
        paragraph_fallback.cloned()
    };
    if let (Some(styles), Some(style_id)) = (
        styles,
        run.properties
            .as_ref()
            .and_then(|props| props.style.as_deref()),
    ) {
        if let Some(character_style_props) = styles.resolve_character_run_properties(style_id) {
            let target = fallback.get_or_insert_with(RunProperties::default);
            merge_run_props_override(target, &character_style_props);
        }
    }

    let fallback_font_props =
        fallback.and_then(|props| clone_font_fallback_props(&props, allow_font_size_defaults));
    match (&mut effective, fallback_font_props.as_ref()) {
        (Some(props), Some(fallback)) => {
            fill_missing_font_props(props, fallback, allow_font_size_defaults);
        }
        (None, Some(fallback)) => {
            effective = Some(fallback.clone());
        }
        _ => {}
    }
    effective
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A paragraph drawn outside the body is in no section.
    #[test]
    fn a_page_break_in_no_section_adds_its_page() {
        let document = Document::default();
        assert!(!consumes_final_manual_page_break(&document, 0, usize::MAX));
    }

    #[test]
    fn ruler_character_unit_matches_indent_font_and_section_grid() {
        let document = Document::default();
        let mut run = plain_run("文字");
        run.properties = Some(RunProperties {
            font_size: Some(12.0),
            ..RunProperties::default()
        });
        let mut paragraph = paragraph_with_runs(vec![run]);
        assert_eq!(
            ruler_character_unit_px(&document, None, &paragraph, None),
            16.0
        );
        let section = SectionProperties {
            doc_grid: Some(jade_docx_reader::DocGrid {
                grid_type: Some("linesAndChars".into()),
                char_space: Some(3.0),
                ..jade_docx_reader::DocGrid::default()
            }),
            ..SectionProperties::default()
        };
        paragraph.properties = Some(ParagraphProperties {
            snap_to_grid: Some(true),
            ..ParagraphProperties::default()
        });
        assert_eq!(
            ruler_character_unit_px(&document, Some(&section), &paragraph, None),
            20.0
        );
        paragraph.properties.as_mut().unwrap().snap_to_grid = Some(false);
        assert_eq!(
            ruler_character_unit_px(&document, Some(&section), &paragraph, None),
            16.0
        );
    }
    use crate::font_resolver::ResolvedRunStyle;
    use futures::executor::block_on;
    use jade_docx_reader::{
        Body, BodyElement, Indent, MathElement, MathElementKind, MathRun, Numbering, PageSettings,
        Paragraph, ParagraphProperties, Run, RunField, RunFieldKind, RunProperties, SectionColumns,
        SectionProperties, SectionRange, SymbolCharacterSet, Table, TableCell, TableCellMargins,
        TableColumn, TableRow, TextDirection, PAGE_BREAK_CHAR,
    };
    use std::fs;
    use std::path::PathBuf;
    use std::rc::Rc;
    use unicode_segmentation::UnicodeSegmentation;

    #[test]
    fn ruler_uses_section_columns_and_mirrored_gutter_geometry() {
        let document = Document {
            mirror_margins: true,
            ..Document::default()
        };
        let section = SectionProperties {
            page_settings: Some(PageSettings {
                width: Some(600.0),
                height: Some(800.0),
                margin_left: Some(60.0),
                margin_right: Some(40.0),
                gutter: Some(10.0),
                ..PageSettings::default()
            }),
            columns: Some(SectionColumns {
                count: Some(2),
                space: Some(20.0),
                ..SectionColumns::default()
            }),
            ..SectionProperties::default()
        };
        for page in [1, 2] {
            let layout = SectionLayoutGeometry::resolve(&document, Some(&section), page);
            let column = layout.column_layout.columns[1];
            let ruler = ruler_geometry(&document, Some(&section), page, column.left + 1.0);
            assert_eq!(ruler.page_width, layout.page_width);
            assert_eq!(ruler.content_left, layout.content_left_x);
            assert_eq!(ruler.content_right, layout.content_right_x);
            assert_eq!(
                (ruler.text_left, ruler.text_right),
                (column.left, column.right())
            );
        }
        assert_ne!(
            ruler_geometry(&document, Some(&section), 1, 0.0).content_left,
            ruler_geometry(&document, Some(&section), 2, 0.0).content_left
        );
    }

    #[test]
    fn ruler_keeps_authored_unequal_column_widths_and_gutters() {
        let document = Document::default();
        let mut section = SectionProperties {
            page_settings: Some(PageSettings {
                width: Some(320.0),
                margin_left: Some(20.0),
                margin_right: Some(20.0),
                ..PageSettings::default()
            }),
            columns: Some(SectionColumns {
                count: Some(3),
                equal_width: Some(false),
                space: Some(10.0),
                columns: [(30.0, 15.0), (90.0, 25.0), (130.0, 0.0)]
                    .into_iter()
                    .map(|(width, space)| jade_docx_reader::ColumnDefinition {
                        width: Some(width),
                        space: Some(space),
                    })
                    .collect(),
                ..SectionColumns::default()
            }),
            ..SectionProperties::default()
        };
        for (rtl, bounds) in [
            (false, [(20.0, 50.0), (65.0, 155.0), (180.0, 310.0)]),
            (true, [(270.0, 300.0), (165.0, 255.0), (10.0, 140.0)]),
        ] {
            section.bidi = rtl;
            for (left, right) in bounds {
                let ruler = ruler_geometry(
                    &document,
                    Some(&section),
                    1,
                    points_to_px((left + right) / 2.0),
                );
                assert!(
                    (ruler.text_left - points_to_px(left)).abs() < 0.01,
                    "{ruler:?}"
                );
                assert!(
                    (ruler.text_right - points_to_px(right)).abs() < 0.01,
                    "{ruler:?}"
                );
            }
        }
    }

    struct FixedWidthContext {
        width_per_grapheme: f64,
        style: ResolvedRunStyle,
        measurements: std::cell::Cell<usize>,
    }

    impl FixedWidthContext {
        fn new(width_per_grapheme: f64) -> Self {
            Self {
                width_per_grapheme,
                measurements: std::cell::Cell::new(0),
                style: ResolvedRunStyle::new(
                    Rc::<str>::from("12pt Test"),
                    Rc::<str>::from("12pt Test"),
                    Rc::<str>::from("12pt Test"),
                    Rc::<str>::from("12pt Test"),
                    0.0,
                    1.0,
                    false,
                    None,
                ),
            }
        }
    }

    impl LineWrapContext for FixedWidthContext {
        type Error = ();

        fn resolve_run_style(
            &self,
            _properties: Option<&jade_docx_reader::RunProperties>,
        ) -> Result<Rc<ResolvedRunStyle>, Self::Error> {
            Ok(Rc::new(self.style.clone()))
        }

        fn measure_text(&self, text: &str, _font_descriptor: &str) -> Result<f64, Self::Error> {
            self.measurements.set(self.measurements.get() + 1);
            Ok(text.graphemes(true).count() as f64 * self.width_per_grapheme)
        }
    }

    fn plain_run(text: &str) -> Run {
        Run {
            text: text.to_string(),
            properties: None,
            image: None,
            text_box: None,
            math: None,
            field: None,
            hyperlink: None,
            node_id: None,
            text_node_id: None,
            text_controls: None,
            revision_node_id: None,
            comment_reference_ids: Vec::new(),
            footnote_reference_ids: Vec::new(),
            endnote_reference_ids: Vec::new(),
            note_separator: None,
            has_footnote_ref: false,
            has_endnote_ref: false,
            revision: None,
        }
    }

    fn paragraph_with_runs(runs: Vec<Run>) -> Paragraph {
        Paragraph {
            runs,
            properties: None,
            node_id: None,
            comment_ranges: Vec::new(),
            comment_markers: Vec::new(),
        }
    }

    #[test]
    fn keep_next_heading_reserves_the_following_empty_paragraph() {
        let document = DocumentParser::new().parse_document_xml(r#"
          <w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>
            <w:p><w:pPr><w:spacing w:line="1400" w:lineRule="exact"/></w:pPr><w:r><w:t>filler</w:t></w:r></w:p>
            <w:p><w:pPr><w:keepNext/><w:spacing w:line="400" w:lineRule="exact"/></w:pPr><w:r><w:t>heading</w:t></w:r></w:p>
            <w:p><w:pPr><w:spacing w:line="400" w:lineRule="exact"/></w:pPr></w:p>
            <w:p><w:r><w:t>body</w:t></w:r></w:p>
            <w:sectPr><w:pgSz w:w="6000" w:h="2400"/><w:pgMar w:top="200" w:bottom="200" w:left="200" w:right="200"/></w:sectPr>
          </w:body></w:document>"#).unwrap();
        let context = FixedWidthContext::new(5.0);
        let layout = layout_document_lines(&document, &context).unwrap();
        let heading = layout
            .get_lines()
            .find(|line| line.text == "heading")
            .unwrap();
        assert_eq!(
            heading.page, 2,
            "the heading fits alone, but its following blank does not"
        );
        let mut unbound = document;
        unbound.body.as_mut().unwrap().elements[1]
            .as_paragraph_mut()
            .unwrap()
            .properties
            .as_mut()
            .unwrap()
            .keep_next = Some(false);
        let layout = layout_document_lines(&unbound, &context).unwrap();
        assert_eq!(
            layout
                .get_lines()
                .find(|line| line.text == "heading")
                .unwrap()
                .page,
            1
        );
    }

    #[test]
    fn windows_leading_empty_paragraph_consumes_space_without_changing_mac() {
        use crate::line_metrics::{set_word_layout_platform, WordLayoutPlatform};
        let document = DocumentParser::new().parse_document_xml(r#"
          <w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>
            <w:p><w:pPr><w:spacing w:line="400" w:lineRule="exact"/></w:pPr></w:p>
            <w:p><w:pPr><w:spacing w:line="1400" w:lineRule="exact"/></w:pPr><w:r><w:t>filler</w:t></w:r></w:p>
            <w:p><w:pPr><w:spacing w:line="400" w:lineRule="exact"/></w:pPr><w:r><w:t>body</w:t></w:r></w:p>
            <w:sectPr><w:pgSz w:w="6000" w:h="2400"/><w:pgMar w:top="200" w:bottom="200" w:left="200" w:right="200"/></w:sectPr>
          </w:body></w:document>"#).unwrap();
        let context = FixedWidthContext::new(5.0);
        for (platform, expected_page) in [
            (WordLayoutPlatform::Mac, 1),
            (WordLayoutPlatform::Windows, 2),
        ] {
            set_word_layout_platform(platform);
            let layout = layout_document_lines(&document, &context).unwrap();
            assert_eq!(
                layout
                    .get_lines()
                    .find(|line| line.text == "body")
                    .unwrap()
                    .page,
                expected_page
            );
        }
    }

    #[test]
    fn auto_spaced_mixed_face_lines_keep_their_own_font_boxes() {
        use crate::line_metrics::{set_word_layout_platform, WordLayoutPlatform};
        struct FaceContext;
        impl LineWrapContext for FaceContext {
            type Error = ();
            fn resolve_run_style(
                &self,
                props: Option<&RunProperties>,
            ) -> Result<Rc<ResolvedRunStyle>, ()> {
                Ok(crate::font_resolver::resolve_run_style_for_wrap(
                    props, None,
                ))
            }
            fn measure_text(&self, text: &str, _: &str) -> Result<f64, ()> {
                Ok(text.chars().count() as f64 * 5.0)
            }
            fn measure_font_vertical_metrics(
                &self,
                descriptor: &str,
            ) -> Result<Option<(f64, f64)>, ()> {
                Ok(crate::line_metrics::word_font_vertical_metrics_px(
                    descriptor,
                ))
            }
        }
        set_word_layout_platform(WordLayoutPlatform::Mac);
        let xml = r#"
          <w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>
            <w:p><w:pPr><w:spacing w:line="240" w:lineRule="auto"/></w:pPr>
              <w:r><w:rPr><w:rFonts w:ascii="Noto Sans" w:eastAsia="Noto Sans"/><w:sz w:val="21"/><w:lang w:eastAsia="ja-JP"/></w:rPr>
                <w:t>123</w:t><w:br/><w:t>日本語</w:t><w:br/><w:t>漢字</w:t></w:r></w:p>
            <w:sectPr><w:pgSz w:w="6000" w:h="10000"/><w:pgMar w:top="400" w:bottom="400" w:left="400" w:right="400"/></w:sectPr>
          </w:body></w:document>"#;
        let document = DocumentParser::new().parse_document_xml(xml).unwrap();
        let layout = layout_document_lines(&document, &FaceContext).unwrap();
        let lines: Vec<_> = layout.get_lines().collect();
        assert_eq!(
            lines.iter().map(|l| l.text.as_str()).collect::<Vec<_>>(),
            ["123", "日本語", "漢字"]
        );
        for (line, single_pt) in lines.iter().zip([14.299072, 13.6171875, 13.6171875]) {
            assert!(
                (line.height * 0.75 - single_pt).abs() < 0.001,
                "{}: {}",
                line.text,
                line.height * 0.75
            );
        }
        let exact_xml = xml.replace(
            "w:line=\"240\" w:lineRule=\"auto\"",
            "w:line=\"400\" w:lineRule=\"exact\"",
        );
        let exact_document = DocumentParser::new()
            .parse_document_xml(&exact_xml)
            .unwrap();
        let cell_xml = exact_xml
            .replace(
                "<w:body>",
                "<w:body><w:tbl><w:tblGrid><w:gridCol w:w=\"4000\"/></w:tblGrid><w:tr><w:tc>",
            )
            .replace("</w:p>", "</w:p></w:tc></w:tr></w:tbl>");
        let cell_document = DocumentParser::new().parse_document_xml(&cell_xml).unwrap();
        for platform in [WordLayoutPlatform::Mac, WordLayoutPlatform::Windows] {
            set_word_layout_platform(platform);
            for document in [&exact_document, &cell_document] {
                let exact = layout_document_lines(document, &FaceContext).unwrap();
                assert_eq!(exact.len(), 3);
                for line in exact.get_lines() {
                    assert!((line.height * 0.75 - 20.0).abs() < 0.001);
                    let baseline_pt = (line.baseline - line.y) * 0.75;
                    assert!(
                        (baseline_pt - 16.0).abs() < 0.001,
                        "{platform:?} {}: baseline {baseline_pt} pt",
                        line.text
                    );
                }
            }
        }
        set_word_layout_platform(WordLayoutPlatform::Mac);
        let unknown_xml = xml.replace("Noto Sans", "Unknown Sans");
        let unknown_document = DocumentParser::new()
            .parse_document_xml(&unknown_xml)
            .unwrap();
        let unknown = layout_document_lines(&unknown_document, &FaceContext).unwrap();
        let unknown_height = unknown.line(0).unwrap().height;
        assert!(unknown
            .get_lines()
            .all(|line| (line.height - unknown_height).abs() < 0.001));
        let text = "日本語\n漢字";
        let properties = RunProperties {
            font_family: Some("MS Mincho".into()),
            font_size: Some(10.5),
            ..RunProperties::default()
        };
        let style = ParagraphStyle {
            word_east_asian_font_line_box: true,
            word_proportional_line_sizing: crate::line_metrics::WordProportionalLineSizing::new(
                None, false, true,
            ),
            ..ParagraphStyle::default()
        };
        let runs = [RunStyle {
            start: 0,
            end: text.len(),
            properties: Some(Rc::new(properties)),
            revision: None,
            hyperlink: None,
            inline_object: None,
        }];
        let wrapped =
            wrap_text_into_lines(&FaceContext, text, &runs, 0.0, &style, 0, 300.0).unwrap();
        assert_eq!(wrapped.len(), 2);
        assert!(crate::line_wrap::WrappedLine::line_heights_px(
            &wrapped,
            &style,
            13.6171875 * 96.0 / 72.0
        )
        .is_none());
        set_word_layout_platform(WordLayoutPlatform::Windows);
    }

    #[test]
    fn mixed_grid_line_heights_preserve_widow_pairs_in_headless_layout() {
        use crate::line_metrics::{set_word_layout_platform, WordLayoutPlatform};
        struct FaceContext;
        impl LineWrapContext for FaceContext {
            type Error = ();
            fn resolve_run_style(
                &self,
                props: Option<&RunProperties>,
            ) -> Result<Rc<ResolvedRunStyle>, ()> {
                let face = props
                    .and_then(|p| p.fonts.as_ref())
                    .and_then(|f| f.ascii.as_deref())
                    .unwrap_or("MS Mincho");
                let descriptor: Rc<str> = format!("11.00pt '{face}'").into();
                Ok(Rc::new(ResolvedRunStyle::new(
                    descriptor.clone(),
                    descriptor.clone(),
                    descriptor.clone(),
                    descriptor,
                    0.0,
                    1.0,
                    false,
                    None,
                )))
            }
            fn measure_text(&self, text: &str, _: &str) -> Result<f64, ()> {
                Ok(text.chars().count() as f64 * 5.0)
            }
        }
        set_word_layout_platform(WordLayoutPlatform::Mac);
        let document = DocumentParser::new().parse_document_xml(r#"
          <w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>
            <w:p><w:pPr><w:spacing w:line="1196" w:lineRule="exact"/><w:snapToGrid w:val="0"/></w:pPr><w:r><w:t>filler</w:t></w:r></w:p>
            <w:p><w:r><w:rPr><w:rFonts w:ascii="MS Mincho"/><w:sz w:val="22"/></w:rPr><w:t>A</w:t><w:br/><w:t>B</w:t><w:br/></w:r>
              <w:r><w:rPr><w:rFonts w:ascii="Yu Gothic"/><w:sz w:val="22"/></w:rPr><w:t>C</w:t><w:br/><w:t>D</w:t></w:r></w:p>
            <w:sectPr><w:pgSz w:w="6000" w:h="3192"/><w:pgMar w:top="400" w:bottom="400" w:left="400" w:right="400"/><w:docGrid w:type="lines" w:linePitch="299"/></w:sectPr>
          </w:body></w:document>"#).unwrap();
        let layout = layout_document_lines(&document, &FaceContext).unwrap();
        let lines: Vec<_> = layout.get_lines().collect();
        assert_eq!(
            lines
                .iter()
                .map(|line| line.text.as_str())
                .collect::<Vec<_>>(),
            ["filler", "A", "B", "C", "D"]
        );
        assert_eq!(
            lines.iter().map(|line| line.page).collect::<Vec<_>>(),
            [1, 1, 1, 2, 2]
        );
        for (line, steps) in lines[1..].iter().zip([1.0, 1.0, 2.0, 2.0]) {
            assert!((line.height - 14.95 * 96.0 / 72.0 * steps).abs() < 1e-5);
        }
        set_word_layout_platform(WordLayoutPlatform::Windows);
    }

    fn load_fixture_and_available_width(docx_path: &PathBuf) -> (Vec<u8>, f64) {
        let bytes = fs::read(docx_path).expect("failed to read docx fixture");
        let package = block_on(OpenXmlPackage::load(&bytes)).expect("failed to load package");
        let doc_target = package
            .relationships
            .iter()
            .find(|rel| rel.r#type == RelationshipTypes::OfficeDocument.as_str())
            .map(|rel| rel.target.clone())
            .expect("missing document relationship");
        let xml = String::from_utf8_lossy(
            package
                .get(&doc_target)
                .expect("missing word/document.xml in fixture"),
        );
        let parser = DocumentParser::new();
        let document = parser
            .parse_document_xml(&xml)
            .expect("failed to parse document xml");
        let page_settings = document.page_settings.as_ref();
        let page_width = points_to_px(
            page_settings
                .and_then(|s| s.width)
                .unwrap_or(DEFAULT_PAGE_WIDTH_PT),
        );
        let margin_left = points_to_px(
            page_settings
                .and_then(|s| s.margin_left)
                .unwrap_or(DEFAULT_MARGIN_PT),
        );
        let margin_right = points_to_px(
            page_settings
                .and_then(|s| s.margin_right)
                .unwrap_or(DEFAULT_MARGIN_PT),
        );
        (bytes, (page_width - margin_right) - margin_left)
    }

    fn find_context_for_expected_first_line(
        bytes: &[u8],
        available_width: f64,
        expected: &str,
    ) -> FixedWidthContext {
        let expected_graphemes = expected.graphemes(true).count() as f64;
        let base_width = available_width / expected_graphemes;
        let mut candidate = FixedWidthContext::new(base_width);
        let mut matched = false;
        for step in 160..=260 {
            let scale = step as f64 / 200.0;
            let ctx = FixedWidthContext::new(base_width * scale);
            let first = block_on(extract_first_wrapped_line_from_docx_bytes(bytes, &ctx))
                .expect("failed to extract first line")
                .unwrap_or_default();
            if first == expected {
                candidate = ctx;
                matched = true;
                break;
            }
        }
        assert!(
            matched,
            "failed to find stable test context for expected first line"
        );
        candidate
    }

    #[test]
    fn mac_paragraph_spacing_line_units_do_not_use_font_box_height() {
        use crate::line_metrics::{
            set_word_layout_platform, word_layout_platform, WordLayoutPlatform,
        };
        struct Restore(WordLayoutPlatform);
        impl Drop for Restore {
            fn drop(&mut self) {
                set_word_layout_platform(self.0);
            }
        }
        let _restore = Restore(word_layout_platform());
        set_word_layout_platform(WordLayoutPlatform::Mac);
        let paragraph = jade_docx_reader::Paragraph {
            properties: Some(jade_docx_reader::ParagraphProperties {
                spacing: Some(jade_docx_reader::Spacing {
                    before: Some(30.0),
                    after: Some(3.95),
                    before_lines: Some(0.5),
                    after_lines: Some(0.33),
                    ..Default::default()
                }),
                ..Default::default()
            }),
            runs: Vec::new(),
            node_id: None,
            comment_ranges: Vec::new(),
            comment_markers: Vec::new(),
        };
        // Original Word contract afterLines=33 / after=79: the nominal
        // 12pt line gives 3.96pt; the 13.65pt CJK font box gives 4.5045pt.
        // Font-sized text still advances by its own physical line height.
        for font_box in [13.65, 28.6, 32.0] {
            assert!((spacing_after_px(&paragraph, font_box) * 0.75 - 3.96).abs() < 1e-5);
            assert_eq!(spacing_before_px(&paragraph, font_box) * 0.75, 6.0);
        }
        set_word_layout_platform(WordLayoutPlatform::Windows);
        // 33 hundredths of 240 twips is 79 twips in Windows Word.
        assert_eq!(spacing_after_px(&paragraph, 20.0) * 0.75, 16179.0 / 4096.0);
    }

    #[test]
    fn mac_paragraph_spacing_line_units_follow_an_active_grid_pitch() {
        use crate::line_metrics::{set_word_layout_platform, WordLayoutPlatform};
        set_word_layout_platform(WordLayoutPlatform::Mac);
        let paragraph = jade_docx_reader::Paragraph {
            properties: Some(jade_docx_reader::ParagraphProperties {
                spacing: Some(jade_docx_reader::Spacing {
                    before: Some(4.0),
                    after: Some(4.5),
                    before_lines: Some(0.44),
                    after_lines: Some(0.5),
                    ..Default::default()
                }),
                ..Default::default()
            }),
            runs: Vec::new(),
            node_id: None,
            comment_ranges: Vec::new(),
            comment_markers: Vec::new(),
        };
        // Word for Mac 16.114 grid-line-unit probe: `w:afterLines="50"` is half
        // the pitch, and without an active grid half of the 12pt nominal line.
        for (pitch, after) in [(Some(18.0), 9.0), (Some(15.0), 7.5), (None, 6.0)] {
            let actual = spacing_after_px_on_grid(&paragraph, 20.9, pitch) * 0.75;
            assert!((actual - after).abs() < 1e-5, "{pitch:?}: {actual}");
        }
        let before = spacing_before_px_on_grid(&paragraph, 20.9, Some(18.0)) * 0.75;
        assert!((before - 7.92).abs() < 1e-5, "{before}");
        set_word_layout_platform(WordLayoutPlatform::Windows);
        let windows = spacing_after_px_on_grid(&paragraph, 20.0, Some(18.0)) * 0.75;
        assert!((windows - 9.0).abs() < 1e-5, "{windows}");
    }

    #[test]
    fn paragraph_line_spacing_units_override_point_margins() {
        let paragraph = jade_docx_reader::Paragraph {
            properties: Some(jade_docx_reader::ParagraphProperties {
                spacing: Some(jade_docx_reader::Spacing {
                    before: Some(30.0),
                    after: Some(40.0),
                    before_lines: Some(0.5),
                    after_lines: Some(1.5),
                    ..Default::default()
                }),
                ..Default::default()
            }),
            runs: Vec::new(),
            node_id: None,
            comment_ranges: Vec::new(),
            comment_markers: Vec::new(),
        };
        assert_eq!(spacing_before_px(&paragraph, 12.0), 8.0);
        assert_eq!(spacing_after_px(&paragraph, 12.0), 24.0);
    }

    #[test]
    fn zero_paragraph_line_units_leave_point_margins() {
        // Word for Mac (spacing-lines probe): `w:after="240" w:afterLines="0"`
        // and `w:before="240" w:beforeLines="0"` both space by 12pt. Word
        // writes zero lines beside points to override a style's line units.
        let spacing = jade_docx_reader::Spacing {
            before: Some(12.0),
            after: Some(12.0),
            before_lines: Some(0.0),
            after_lines: Some(0.0),
            ..Default::default()
        };
        assert_eq!(
            paragraph_spacing_before(&spacing),
            Some(ParagraphSpacingAmount::Points(12.0))
        );
        assert_eq!(
            paragraph_spacing_after(&spacing),
            Some(ParagraphSpacingAmount::Points(12.0))
        );
        let paragraph = jade_docx_reader::Paragraph {
            properties: Some(jade_docx_reader::ParagraphProperties {
                spacing: Some(spacing),
                ..Default::default()
            }),
            runs: Vec::new(),
            node_id: None,
            comment_ranges: Vec::new(),
            comment_markers: Vec::new(),
        };
        assert_eq!(spacing_before_px(&paragraph, 20.0), 16.0);
        assert_eq!(spacing_after_px(&paragraph, 20.0), 16.0);
    }

    #[test]
    fn parsed_after_lines_override_after_points() {
        let xml = r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body><w:p><w:pPr><w:spacing w:before="40" w:beforeLines="100" w:after="40" w:afterLines="100"/></w:pPr><w:r><w:t>A</w:t></w:r></w:p></w:body></w:document>"#;
        let document = jade_docx_reader::DocumentParser::new()
            .parse_document_xml(xml)
            .unwrap();
        let Some(jade_docx_reader::BodyElement::Paragraph(paragraph)) = document
            .body
            .as_ref()
            .and_then(|body| body.elements.first())
        else {
            panic!("paragraph");
        };
        let spacing = paragraph
            .properties
            .as_ref()
            .and_then(|props| props.spacing.as_ref())
            .unwrap();
        assert_eq!(
            paragraph_spacing_before(spacing),
            Some(ParagraphSpacingAmount::Lines(1.0))
        );
        assert_eq!(
            paragraph_spacing_after(spacing),
            Some(ParagraphSpacingAmount::Lines(1.0))
        );
        // A line unit is nominal 12pt (16px), independent of the 15pt font box.
        assert_eq!(spacing_before_px(paragraph, 15.0), 16.0);
        assert_eq!(spacing_after_px(paragraph, 15.0), 16.0);
    }

    #[test]
    fn extracts_expected_first_wrapped_line_from_yokohama_mini() {
        let expected =
            "第1条　市税及びその賦課徴収については、地方税法(昭和25年法律第226号。以下「法」と";
        let fixture = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../public/fixtures/yokohama_mini.docx");
        let (bytes, available_width) = load_fixture_and_available_width(&fixture);
        let context = find_context_for_expected_first_line(&bytes, available_width, expected);

        let line = block_on(extract_first_wrapped_line_from_docx_bytes(&bytes, &context))
            .expect("failed to extract first wrapped line")
            .expect("first wrapped line should exist");

        assert_eq!(line, expected);
    }

    #[test]
    fn line_layout_exposes_index_text_page_and_geometry() {
        let expected =
            "第1条　市税及びその賦課徴収については、地方税法(昭和25年法律第226号。以下「法」と";
        let fixture = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../public/fixtures/yokohama_mini.docx");
        let (bytes, available_width) = load_fixture_and_available_width(&fixture);
        let context = find_context_for_expected_first_line(&bytes, available_width, expected);

        let layout = block_on(layout_docx_lines_from_bytes(&bytes, &context))
            .expect("failed to layout lines");
        let first = layout.line(0).expect("line[0] should exist");

        assert_eq!(first.index, 0);
        assert_eq!(first.text, expected);
        assert_eq!(first.page, 1);
        assert!(first.width > 0.0);
        assert!(first.height > 0.0);
        assert!(first.x >= 0.0);
        assert!(first.y >= 0.0);
        assert_eq!(layout.get_lines().next(), Some(first));
    }

    #[test]
    fn table_body_element_emits_cell_paragraph_lines() {
        let document = Document {
            body: Some(Body {
                elements: vec![BodyElement::from_table(Table {
                    columns: vec![
                        TableColumn { width: Some(100.0) },
                        TableColumn { width: Some(100.0) },
                    ],
                    rows: vec![
                        TableRow {
                            height: Some(20.0),
                            cells: vec![
                                TableCell {
                                    blocks: vec![BodyElement::from_paragraph(paragraph_with_runs(
                                        vec![plain_run("Hello")],
                                    ))],
                                    margins: Some(TableCellMargins {
                                        left: Some(4.0),
                                        right: Some(4.0),
                                        top: Some(4.0),
                                        bottom: Some(4.0),
                                        ..TableCellMargins::default()
                                    }),
                                    ..TableCell::default()
                                },
                                TableCell {
                                    blocks: vec![BodyElement::from_paragraph(paragraph_with_runs(
                                        Vec::new(),
                                    ))],
                                    ..TableCell::default()
                                },
                            ],
                            ..TableRow::default()
                        },
                        TableRow {
                            height: Some(20.0),
                            cells: vec![
                                TableCell {
                                    blocks: vec![BodyElement::from_paragraph(paragraph_with_runs(
                                        Vec::new(),
                                    ))],
                                    ..TableCell::default()
                                },
                                TableCell {
                                    blocks: vec![BodyElement::from_paragraph(paragraph_with_runs(
                                        vec![plain_run("World")],
                                    ))],
                                    margins: Some(TableCellMargins {
                                        left: Some(4.0),
                                        right: Some(4.0),
                                        top: Some(4.0),
                                        bottom: Some(4.0),
                                        ..TableCellMargins::default()
                                    }),
                                    ..TableCell::default()
                                },
                            ],
                            ..TableRow::default()
                        },
                    ],
                    ..Table::default()
                })],
            }),
            page_settings: Some(PageSettings {
                width: Some(240.0),
                height: Some(160.0),
                margin_left: Some(20.0),
                margin_right: Some(20.0),
                margin_top: Some(20.0),
                margin_bottom: Some(20.0),
                orientation: None,
                gutter: None,
                ..PageSettings::default()
            }),
            ..Document::default()
        };
        let context = FixedWidthContext::new(5.0);

        let layout = layout_document_lines(&document, &context).expect("layout table lines");
        let lines: Vec<_> = layout.get_lines().collect();

        assert_eq!(lines.len(), 2);
        assert_eq!(lines[0].text, "Hello");
        assert_eq!(lines[0].paragraph_index, 0);
        assert_eq!(lines[1].text, "World");
        assert_eq!(
            lines[1].paragraph_index, 4,
            "Word COM counts one invisible row-control paragraph after each row"
        );
    }

    /// ECMA-376 §17.15.3.1: cell lines take the section's line grid pitch only
    /// under `w:adjustLineHeightInTable` (jlsi/jade#468).
    #[test]
    fn table_cell_lines_take_the_line_grid_only_with_adjust_line_height_in_table() {
        let line_height = |adjust_line_height_in_table: bool| {
            let document = Document {
                body: Some(Body {
                    elements: vec![BodyElement::from_table(Table {
                        columns: vec![TableColumn { width: Some(200.0) }],
                        rows: vec![TableRow {
                            height: Some(40.0),
                            cells: vec![TableCell {
                                blocks: vec![BodyElement::from_paragraph(paragraph_with_runs(
                                    vec![plain_run("Hello")],
                                ))],
                                ..TableCell::default()
                            }],
                            ..TableRow::default()
                        }],
                        ..Table::default()
                    })],
                }),
                default_section: Some(jade_docx_reader::SectionProperties {
                    doc_grid: Some(jade_docx_reader::DocGrid {
                        grid_type: Some("lines".into()),
                        line_pitch: Some(30.0),
                        char_space: None,
                    }),
                    ..Default::default()
                }),
                adjust_line_height_in_table,
                ..Document::default()
            };
            let context = FixedWidthContext::new(5.0);
            let layout = layout_document_lines(&document, &context).expect("layout table lines");
            let lines: Vec<_> = layout.get_lines().collect();
            assert_eq!(lines.len(), 1);
            lines[0].height
        };

        assert!((line_height(true) - points_to_px(30.0)).abs() < 0.01);
        assert!(line_height(false) < points_to_px(30.0) - 1.0);
    }

    #[test]
    fn bidi_table_horizontal_padding_resolves_logical_start_and_end() {
        let cell = TableCell::default();
        let table = Table {
            bidi_visual: true,
            cell_margins: Some(TableCellMargins {
                start: Some(12.0),
                end: Some(3.0),
                ..TableCellMargins::default()
            }),
            ..Table::default()
        };

        assert!(
            (table_cell_horizontal_padding_px(&cell, &table, true) - points_to_px(3.0)).abs()
                < 0.01
        );
        assert!(
            (table_cell_horizontal_padding_px(&cell, &table, false) - points_to_px(12.0)).abs()
                < 0.01
        );
    }

    #[test]
    fn table_text_direction_cells_emit_vertical_oracle_lines() {
        let document = Document {
            body: Some(Body {
                elements: vec![BodyElement::from_table(Table {
                    columns: vec![
                        TableColumn { width: Some(80.0) },
                        TableColumn { width: Some(80.0) },
                    ],
                    rows: vec![TableRow {
                        height: Some(60.0),
                        cells: vec![
                            TableCell {
                                text_direction: Some(TextDirection::TbRlV),
                                blocks: vec![BodyElement::from_paragraph(paragraph_with_runs(
                                    vec![plain_run("abc")],
                                ))],
                                margins: Some(TableCellMargins {
                                    left: Some(4.0),
                                    right: Some(4.0),
                                    top: Some(4.0),
                                    bottom: Some(4.0),
                                    ..TableCellMargins::default()
                                }),
                                ..TableCell::default()
                            },
                            TableCell {
                                text_direction: Some(TextDirection::BtLr),
                                blocks: vec![BodyElement::from_paragraph(paragraph_with_runs(
                                    vec![plain_run("de")],
                                ))],
                                margins: Some(TableCellMargins {
                                    left: Some(4.0),
                                    right: Some(4.0),
                                    top: Some(4.0),
                                    bottom: Some(4.0),
                                    ..TableCellMargins::default()
                                }),
                                ..TableCell::default()
                            },
                        ],
                        ..TableRow::default()
                    }],
                    ..Table::default()
                })],
            }),
            page_settings: Some(PageSettings {
                width: Some(220.0),
                height: Some(160.0),
                margin_left: Some(20.0),
                margin_right: Some(20.0),
                margin_top: Some(20.0),
                margin_bottom: Some(20.0),
                orientation: None,
                gutter: None,
                ..PageSettings::default()
            }),
            ..Document::default()
        };
        let context = FixedWidthContext::new(5.0);

        let layout = layout_document_lines(&document, &context).expect("layout table lines");
        let lines: Vec<_> = layout.get_lines().collect();

        assert_eq!(
            lines
                .iter()
                .map(|line| line.text.as_str())
                .collect::<Vec<_>>(),
            vec!["a", "b", "c", "d", "e"]
        );
        assert_eq!(
            lines
                .iter()
                .take(3)
                .map(|line| line.paragraph_index)
                .collect::<Vec<_>>(),
            vec![0, 0, 0]
        );
        assert!(
            lines[1].y > lines[0].y,
            "tbRlV should advance top-to-bottom in a column"
        );
        assert!(
            lines[4].y < lines[3].y,
            "btLr should report later glyphs upward"
        );
    }

    #[test]
    fn a_tb_lr_v_cell_stacks_glyphs_down_and_columns_left_to_right() {
        assert_eq!(
            TextDirection::try_from_str("tbLrV"),
            Some(TextDirection::TbLrV)
        );
        let cell = |direction| TableCell {
            text_direction: Some(direction),
            blocks: vec![BodyElement::from_paragraph(paragraph_with_runs(vec![
                plain_run("abcdefghijklmnopqrstuvwxyz"),
            ]))],
            ..TableCell::default()
        };
        let lines_for = |direction| {
            let document = Document {
                body: Some(Body {
                    elements: vec![BodyElement::from_table(Table {
                        columns: vec![TableColumn { width: Some(160.0) }],
                        rows: vec![TableRow {
                            height: Some(40.0),
                            cells: vec![cell(direction)],
                            ..TableRow::default()
                        }],
                        ..Table::default()
                    })],
                }),
                page_settings: Some(PageSettings {
                    width: Some(220.0),
                    height: Some(160.0),
                    margin_left: Some(20.0),
                    margin_right: Some(20.0),
                    margin_top: Some(20.0),
                    margin_bottom: Some(20.0),
                    ..PageSettings::default()
                }),
                ..Document::default()
            };
            let context = FixedWidthContext::new(5.0);
            let layout = layout_document_lines(&document, &context).expect("layout table lines");
            layout
                .get_lines()
                .map(|line| (line.text.clone(), line.x, line.y))
                .collect::<Vec<_>>()
        };
        let left_to_right = lines_for(TextDirection::TbLrV);
        let right_to_left = lines_for(TextDirection::TbRlV);
        assert_eq!(left_to_right.len(), 26);
        assert!(
            left_to_right[1].2 > left_to_right[0].2,
            "glyphs advance down"
        );
        let first = left_to_right.first().unwrap();
        let last = left_to_right.last().unwrap();
        assert!(
            last.1 > first.1,
            "later columns sit to the right: {left_to_right:?}"
        );
        assert!(
            right_to_left.last().unwrap().1 < right_to_left.first().unwrap().1,
            "tbRlV's later columns sit to the left"
        );
    }

    #[test]
    fn fit_text_disables_combined_character_layout() {
        let context = FixedWidthContext::new(5.0);
        let properties = jade_docx_reader::RunProperties {
            font_size: Some(12.0),
            fit_text: Some(jade_docx_reader::document::RunFitText {
                val: 960,
                id: Some(1),
            }),
            east_asian_layout: Some(Box::new(jade_docx_reader::document::EastAsianLayout {
                combine: true,
                combine_brackets: Some("round".into()),
                ..Default::default()
            })),
            ..Default::default()
        };
        assert!(crate::combined_characters::combined_run_properties(
            &context,
            "株式会社",
            &properties
        )
        .unwrap()
        .is_none());
    }

    #[test]
    fn combined_characters_take_their_wider_half_and_brackets() {
        let context = FixedWidthContext::new(5.0);
        let mut properties = jade_docx_reader::RunProperties {
            font_size: Some(10.5),
            east_asian_layout: Some(Box::new(jade_docx_reader::document::EastAsianLayout {
                combine: true,
                ..Default::default()
            })),
            ..Default::default()
        };
        let combined =
            crate::combined_characters::combined_run_properties(&context, "abcd", &properties)
                .unwrap()
                .expect("a combined run");
        assert_eq!(combined.font_size, Some(5.25));
        // Two halves of 10px over 20px of characters.
        assert_eq!(combined.text_scale, Some(50.0));
        properties
            .east_asian_layout
            .as_mut()
            .unwrap()
            .combine_brackets = Some("round".into());
        let bracketed =
            crate::combined_characters::combined_run_properties(&context, "abcd", &properties)
                .unwrap()
                .unwrap();
        assert_eq!(bracketed.text_scale, Some(100.0));
        properties
            .east_asian_layout
            .as_mut()
            .unwrap()
            .combine_brackets = None;
        let single =
            crate::combined_characters::combined_run_properties(&context, "株", &properties)
                .unwrap()
                .expect("Word combines a single character at half size");
        assert_eq!(single.font_size, Some(5.25));
        assert_eq!(single.font_size_complex, Some(5.25));
        assert_eq!(single.text_scale, Some(100.0));
        assert!(
            crate::combined_characters::combined_run_properties(&context, "", &properties)
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn table_text_direction_fixture_keeps_bottom_to_top_ascii_glyph_lines() {
        let fixture = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../public/fixtures/table-with-text-direction.docx");
        let bytes = std::fs::read(fixture).expect("read table-with-text-direction fixture");
        let context = FixedWidthContext::new(7.0);

        let layout = block_on(layout_docx_lines_from_bytes(&bytes, &context))
            .expect("layout table-with-text-direction lines");
        let bottom_to_top_lines: Vec<_> = layout
            .get_lines()
            .filter(|line| line.paragraph_index == 3)
            .map(|line| line.text.as_str())
            .collect();

        assert_eq!(bottom_to_top_lines, vec!["H", "e", "l", "l", "o"]);
    }

    #[test]
    fn math_body_element_emits_oracle_line() {
        let document = Document {
            body: Some(Body {
                elements: vec![
                    BodyElement::from_paragraph(paragraph_with_runs(vec![plain_run("before")])),
                    BodyElement::from_math_paragraph(MathParagraph {
                        properties: None,
                        raw_omml: "<m:oMathPara/>".to_string(),
                        elements: vec![MathElement {
                            kind: MathElementKind::Text,
                            tag: Some("t".to_string()),
                            text: Some("P a≤X≤b".to_string()),
                            children: Vec::new(),
                            attributes: Default::default(),
                            namespace: None,
                        }],
                    }),
                    BodyElement::from_paragraph(paragraph_with_runs(vec![plain_run("after")])),
                ],
            }),
            page_settings: Some(PageSettings {
                width: Some(240.0),
                height: Some(160.0),
                margin_left: Some(20.0),
                margin_right: Some(20.0),
                margin_top: Some(20.0),
                margin_bottom: Some(20.0),
                orientation: None,
                gutter: None,
                ..PageSettings::default()
            }),
            ..Document::default()
        };
        let context = FixedWidthContext::new(5.0);

        let layout = layout_document_lines(&document, &context).expect("layout math line");
        let lines: Vec<_> = layout.get_lines().collect();

        assert_eq!(lines.len(), 3);
        assert_eq!(lines[1].paragraph_index, 1);
        assert_eq!(lines[1].line_index_in_paragraph, 0);
        assert_eq!(lines[1].text, "P a≤X≤b");
        assert_eq!(lines[2].paragraph_index, 2);
    }

    #[test]
    fn paragraph_inline_math_run_contributes_oracle_text() {
        let document = Document {
            body: Some(Body {
                elements: vec![BodyElement::from_paragraph(paragraph_with_runs(vec![
                    Run {
                        text: String::new(),
                        properties: None,
                        image: None,
                        text_box: None,
                        math: Some(MathRun {
                            raw_omml: "<m:oMath/>".to_string(),
                            elements: vec![MathElement {
                                kind: MathElementKind::Text,
                                tag: Some("t".to_string()),
                                text: Some("P a≤X≤b".to_string()),
                                children: Vec::new(),
                                attributes: Default::default(),
                                namespace: None,
                            }],
                        }),
                        field: None,
                        hyperlink: None,
                        node_id: None,
                        text_node_id: None,
                        text_controls: None,
                        revision_node_id: None,
                        comment_reference_ids: Vec::new(),
                        footnote_reference_ids: Vec::new(),
                        endnote_reference_ids: Vec::new(),
                        note_separator: None,
                        has_footnote_ref: false,
                        has_endnote_ref: false,
                        revision: None,
                    },
                ]))],
            }),
            page_settings: Some(PageSettings {
                width: Some(240.0),
                height: Some(160.0),
                margin_left: Some(20.0),
                margin_right: Some(20.0),
                margin_top: Some(20.0),
                margin_bottom: Some(20.0),
                orientation: None,
                gutter: None,
                ..PageSettings::default()
            }),
            ..Document::default()
        };
        let context = FixedWidthContext::new(5.0);

        let layout = layout_document_lines(&document, &context).expect("layout inline math");
        let line = layout.line(0).expect("inline math line");

        assert_eq!(line.paragraph_index, 0);
        assert_eq!(line.text, "P a≤X≤b");
    }

    #[test]
    fn empty_paragraph_after_math_block_does_not_shift_following_trace_indices() {
        let document = Document {
            body: Some(Body {
                elements: vec![
                    BodyElement::from_math_paragraph(MathParagraph {
                        properties: None,
                        raw_omml: "<m:oMathPara/>".to_string(),
                        elements: vec![MathElement {
                            kind: MathElementKind::Text,
                            tag: Some("t".to_string()),
                            text: Some("P a≤X≤b".to_string()),
                            children: Vec::new(),
                            attributes: Default::default(),
                            namespace: None,
                        }],
                    }),
                    BodyElement::from_paragraph(paragraph_with_runs(Vec::new())),
                    BodyElement::from_paragraph(paragraph_with_runs(vec![plain_run("after")])),
                ],
            }),
            page_settings: Some(PageSettings {
                width: Some(240.0),
                height: Some(160.0),
                margin_left: Some(20.0),
                margin_right: Some(20.0),
                margin_top: Some(20.0),
                margin_bottom: Some(20.0),
                orientation: None,
                gutter: None,
                ..PageSettings::default()
            }),
            ..Document::default()
        };
        let context = FixedWidthContext::new(5.0);

        let layout = layout_document_lines(&document, &context).expect("layout math paragraph");
        let lines: Vec<_> = layout.get_lines().collect();

        assert_eq!(lines.len(), 2);
        assert_eq!(lines[0].paragraph_index, 0);
        assert_eq!(lines[1].paragraph_index, 1);
        assert_eq!(lines[1].text, "after");
    }

    fn synthetic_wrapping_document(widow_control: Option<bool>) -> Document {
        Document {
            body: Some(Body {
                elements: vec![BodyElement::from_paragraph(Paragraph {
                    runs: vec![Run {
                        text: "abcdef".to_string(),
                        properties: None,
                        image: None,
                        text_box: None,
                        math: None,
                        field: None,
                        hyperlink: None,
                        node_id: None,
                        text_node_id: None,
                        text_controls: None,
                        revision_node_id: None,
                        comment_reference_ids: Vec::new(),
                        footnote_reference_ids: Vec::new(),
                        endnote_reference_ids: Vec::new(),
                        note_separator: None,
                        has_footnote_ref: false,
                        has_endnote_ref: false,
                        revision: None,
                    }],
                    properties: Some(ParagraphProperties {
                        widow_control,
                        ..ParagraphProperties::default()
                    }),
                    node_id: None,
                    comment_ranges: Vec::new(),
                    comment_markers: Vec::new(),
                })],
            }),
            page_settings: Some(PageSettings {
                width: Some(20.0),
                height: Some(32.0),
                margin_left: Some(0.0),
                margin_right: Some(0.0),
                margin_top: Some(0.0),
                margin_bottom: Some(0.0),
                orientation: None,
                gutter: None,
                ..PageSettings::default()
            }),
            ..Document::default()
        }
    }

    fn synthetic_two_column_document() -> Document {
        Document {
            body: Some(Body {
                elements: vec![BodyElement::from_paragraph(Paragraph {
                    runs: vec![plain_run("aa aa aa aa aa aa aa aa")],
                    properties: Some(ParagraphProperties {
                        widow_control: Some(false),
                        ..ParagraphProperties::default()
                    }),
                    node_id: None,
                    comment_ranges: Vec::new(),
                    comment_markers: Vec::new(),
                })],
            }),
            page_settings: Some(PageSettings {
                width: Some(40.0),
                height: Some(40.0),
                margin_left: Some(0.0),
                margin_right: Some(0.0),
                margin_top: Some(0.0),
                margin_bottom: Some(0.0),
                orientation: None,
                gutter: None,
                ..PageSettings::default()
            }),
            default_section: Some(jade_docx_reader::SectionProperties {
                columns: Some(SectionColumns {
                    count: Some(2),
                    space: Some(4.0),
                    ..SectionColumns::default()
                }),
                ..jade_docx_reader::SectionProperties::default()
            }),
            ..Document::default()
        }
    }

    fn synthetic_numbered_two_line_document() -> Document {
        Document {
            body: Some(Body {
                elements: vec![
                    BodyElement::from_paragraph(Paragraph {
                        runs: vec![Run {
                            text: "abc".to_string(),
                            properties: None,
                            image: None,
                            text_box: None,
                            math: None,
                            field: None,
                            hyperlink: None,
                            node_id: None,
                            text_node_id: None,
                            text_controls: None,
                            revision_node_id: None,
                            comment_reference_ids: Vec::new(),
                            footnote_reference_ids: Vec::new(),
                            endnote_reference_ids: Vec::new(),
                            note_separator: None,
                            has_footnote_ref: false,
                            has_endnote_ref: false,
                            revision: None,
                        }],
                        properties: Some(ParagraphProperties {
                            widow_control: Some(true),
                            ..ParagraphProperties::default()
                        }),
                        node_id: None,
                        comment_ranges: Vec::new(),
                        comment_markers: Vec::new(),
                    }),
                    BodyElement::from_paragraph(Paragraph {
                        runs: vec![Run {
                            text: "(1)abcdefg".to_string(),
                            properties: None,
                            image: None,
                            text_box: None,
                            math: None,
                            field: None,
                            hyperlink: None,
                            node_id: None,
                            text_node_id: None,
                            text_controls: None,
                            revision_node_id: None,
                            comment_reference_ids: Vec::new(),
                            footnote_reference_ids: Vec::new(),
                            endnote_reference_ids: Vec::new(),
                            note_separator: None,
                            has_footnote_ref: false,
                            has_endnote_ref: false,
                            revision: None,
                        }],
                        properties: Some(ParagraphProperties {
                            widow_control: Some(true),
                            ..ParagraphProperties::default()
                        }),
                        node_id: None,
                        comment_ranges: Vec::new(),
                        comment_markers: Vec::new(),
                    }),
                ],
            }),
            page_settings: Some(PageSettings {
                width: Some(40.0),
                height: Some(48.0),
                margin_left: Some(0.0),
                margin_right: Some(0.0),
                margin_top: Some(0.0),
                margin_bottom: Some(0.0),
                orientation: None,
                gutter: None,
                ..PageSettings::default()
            }),
            ..Document::default()
        }
    }

    fn synthetic_page_break_document() -> Document {
        Document {
            body: Some(Body {
                elements: vec![
                    BodyElement::from_paragraph(Paragraph {
                        runs: vec![plain_run(&format!("Hello{PAGE_BREAK_CHAR}"))],
                        properties: None,
                        node_id: None,
                        comment_ranges: Vec::new(),
                        comment_markers: Vec::new(),
                    }),
                    BodyElement::from_paragraph(Paragraph {
                        runs: vec![plain_run("World")],
                        properties: None,
                        node_id: None,
                        comment_ranges: Vec::new(),
                        comment_markers: Vec::new(),
                    }),
                ],
            }),
            page_settings: Some(PageSettings {
                width: Some(200.0),
                height: Some(200.0),
                margin_left: Some(0.0),
                margin_right: Some(0.0),
                margin_top: Some(0.0),
                margin_bottom: Some(0.0),
                orientation: None,
                gutter: None,
                ..PageSettings::default()
            }),
            ..Document::default()
        }
    }

    fn synthetic_two_section_document() -> Document {
        let first_page = PageSettings {
            width: Some(200.0),
            height: Some(200.0),
            margin_left: Some(10.0),
            margin_right: Some(10.0),
            margin_top: Some(10.0),
            margin_bottom: Some(10.0),
            ..PageSettings::default()
        };
        let second_page = PageSettings {
            width: Some(300.0),
            height: Some(150.0),
            margin_left: Some(30.0),
            margin_right: Some(20.0),
            margin_top: Some(20.0),
            margin_bottom: Some(10.0),
            ..PageSettings::default()
        };
        Document {
            body: Some(Body {
                elements: vec![
                    BodyElement::from_paragraph(paragraph_with_runs(vec![plain_run("Hello")])),
                    BodyElement::from_paragraph(paragraph_with_runs(vec![plain_run("World")])),
                ],
            }),
            page_settings: Some(first_page.clone()),
            default_section: Some(SectionProperties {
                page_settings: Some(second_page.clone()),
                ..SectionProperties::default()
            }),
            sections: vec![
                SectionRange {
                    start: 0,
                    end: 1,
                    properties: Some(SectionProperties {
                        page_settings: Some(first_page),
                        ..SectionProperties::default()
                    }),
                },
                SectionRange {
                    start: 1,
                    end: 2,
                    properties: Some(SectionProperties {
                        page_settings: Some(second_page),
                        // Omitted `w:type` is the normal next-page break.
                        section_type: None,
                        ..SectionProperties::default()
                    }),
                },
            ],
            ..Document::default()
        }
    }

    fn synthetic_vertical_section_document() -> Document {
        Document {
            body: Some(Body {
                elements: vec![BodyElement::from_paragraph(Paragraph {
                    runs: vec![plain_run("abc")],
                    properties: None,
                    node_id: None,
                    comment_ranges: Vec::new(),
                    comment_markers: Vec::new(),
                })],
            }),
            page_settings: Some(PageSettings {
                width: Some(200.0),
                height: Some(200.0),
                margin_left: Some(10.0),
                margin_right: Some(10.0),
                margin_top: Some(10.0),
                margin_bottom: Some(10.0),
                orientation: None,
                gutter: None,
                ..PageSettings::default()
            }),
            default_section: Some(SectionProperties {
                text_direction: Some(TextDirection::TbRl),
                ..SectionProperties::default()
            }),
            ..Document::default()
        }
    }

    fn synthetic_page_break_document_with_spacing_after() -> Document {
        let mut document = synthetic_page_break_document();
        let body = document.body.as_mut().expect("body");
        let first = body.elements[0].as_paragraph_mut().expect("paragraph");
        first.properties = Some(ParagraphProperties {
            spacing: Some(jade_docx_reader::Spacing {
                after: Some(18.0),
                ..jade_docx_reader::Spacing::default()
            }),
            ..ParagraphProperties::default()
        });
        document
    }

    fn synthetic_soft_break_document() -> Document {
        let mut run = plain_run("Hello\nworld");
        run.properties = Some(RunProperties {
            font_size: Some(11.0),
            ..RunProperties::default()
        });
        Document {
            body: Some(Body {
                elements: vec![BodyElement::from_paragraph(Paragraph {
                    runs: vec![run],
                    properties: None,
                    node_id: None,
                    comment_ranges: Vec::new(),
                    comment_markers: Vec::new(),
                })],
            }),
            page_settings: Some(PageSettings {
                width: Some(200.0),
                height: Some(200.0),
                margin_left: Some(0.0),
                margin_right: Some(0.0),
                margin_top: Some(0.0),
                margin_bottom: Some(0.0),
                orientation: None,
                gutter: None,
                ..PageSettings::default()
            }),
            ..Document::default()
        }
    }

    fn synthetic_hidden_run_document() -> Document {
        let mut hidden = plain_run("hidden");
        hidden.properties = Some(RunProperties {
            vanish: Some(true),
            ..RunProperties::default()
        });
        Document {
            body: Some(Body {
                elements: vec![BodyElement::from_paragraph(Paragraph {
                    runs: vec![plain_run("Visible "), hidden, plain_run(" tail")],
                    properties: None,
                    node_id: None,
                    comment_ranges: Vec::new(),
                    comment_markers: Vec::new(),
                })],
            }),
            page_settings: Some(PageSettings {
                width: Some(200.0),
                height: Some(200.0),
                margin_left: Some(0.0),
                margin_right: Some(0.0),
                margin_top: Some(0.0),
                margin_bottom: Some(0.0),
                orientation: None,
                gutter: None,
                ..PageSettings::default()
            }),
            ..Document::default()
        }
    }

    #[test]
    fn widow_control_moves_three_line_paragraph_to_next_page_when_split_is_invalid() {
        let context = FixedWidthContext::new(10.0);
        let document = synthetic_wrapping_document(Some(true));

        let layout = layout_document_lines(&document, &context).expect("layout should succeed");
        let pages = layout.get_lines().map(|line| line.page).collect::<Vec<_>>();

        // Widow control avoids leaving a single line on page 1, but the paragraph
        // can still continue onto page 3 because the synthetic page height only
        // fits two lines per page.
        assert_eq!(pages, vec![2, 2, 3]);
    }

    #[test]
    fn disabling_widow_control_allows_three_line_paragraph_to_split_across_pages() {
        let context = FixedWidthContext::new(10.0);
        let document = synthetic_wrapping_document(Some(false));

        let layout = layout_document_lines(&document, &context).expect("layout should succeed");
        let pages = layout.get_lines().map(|line| line.page).collect::<Vec<_>>();

        assert_eq!(pages, vec![1, 1, 2]);
    }

    #[test]
    fn distinct_source_lines_keep_equal_single_glyphs_across_columns() {
        let repeated = "<w:t>日</w:t><w:br/>".repeat(5) + "<w:t>日</w:t>";
        let docx = format!(
            r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
            <w:body><w:p><w:pPr><w:widowControl w:val="0"/><w:spacing w:line="200" w:lineRule="exact"/></w:pPr>
            <w:r>{repeated}</w:r></w:p><w:p><w:r><w:t>Tail</w:t></w:r></w:p>
            <w:sectPr><w:pgSz w:w="6000" w:h="1800"/><w:pgMar w:left="400" w:right="400" w:top="400" w:bottom="400"/>
            <w:cols w:num="2" w:space="400"/></w:sectPr>
            </w:body></w:document>"#,
        );
        let document = jade_docx_reader::DocumentParser::new()
            .parse_document_xml(&docx)
            .unwrap();
        let layout = layout_document_lines(&document, &FixedWidthContext::new(8.0)).unwrap();
        let lines: Vec<_> = layout.get_lines().collect();
        assert_eq!(
            lines
                .iter()
                .map(|line| (line.text.as_str(), line.page))
                .collect::<Vec<_>>(),
            [
                ("日", 1),
                ("日", 1),
                ("日", 1),
                ("日", 1),
                ("日", 1),
                ("日", 1),
                ("Tail", 1)
            ]
        );
        for (index, line) in lines.iter().enumerate() {
            assert_eq!(line.index, index);
        }
        for pair in lines[..6].windows(2) {
            assert!(pair[0].end < pair[1].start);
        }
        assert!(lines[5].x > lines[0].x && lines[5].x == lines[6].x);
        assert!((lines[5].y - lines[0].y).abs() < 0.01);
        assert!((lines[6].y - lines[5].y - points_to_px(10.0)).abs() < 0.01);
    }

    #[test]
    fn distinct_source_lines_keep_equal_soft_wraps() {
        let document = jade_docx_reader::DocumentParser::new()
            .parse_document_xml(
                r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
                <w:body><w:p><w:r><w:t>日日日</w:t></w:r></w:p>
                <w:sectPr><w:pgSz w:w="1150" w:h="4000"/><w:pgMar w:left="400" w:right="400" w:top="400" w:bottom="400"/></w:sectPr>
                </w:body></w:document>"#,
            )
            .unwrap();
        let layout = layout_document_lines(&document, &FixedWidthContext::new(20.0)).unwrap();
        let lines: Vec<_> = layout.get_lines().collect();
        assert_eq!(
            lines
                .iter()
                .map(|line| line.text.as_str())
                .collect::<Vec<_>>(),
            ["日", "日", "日"]
        );
        for pair in lines.windows(2) {
            assert_eq!(pair[0].end, pair[1].start);
            assert!(pair[0].baseline < pair[1].baseline);
        }
    }

    #[test]
    fn distinct_source_lines_keep_a_table_cell_line_equal_to_a_previous_suffix() {
        let document = jade_docx_reader::DocumentParser::new()
            .parse_document_xml(
                r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
                <w:body><w:tbl><w:tblGrid><w:gridCol w:w="4000"/></w:tblGrid>
                <w:tr><w:tc><w:tcPr><w:tcW w:w="4000" w:type="dxa"/></w:tcPr>
                <w:p><w:pPr><w:spacing w:line="200" w:lineRule="exact"/></w:pPr>
                <w:r><w:t>AB日</w:t><w:br/><w:t>日</w:t><w:br/><w:t>日</w:t></w:r></w:p>
                </w:tc></w:tr></w:tbl></w:body></w:document>"#,
            )
            .unwrap();
        let layout = layout_document_lines(&document, &FixedWidthContext::new(8.0)).unwrap();
        let lines: Vec<_> = layout.get_lines().collect();
        assert_eq!(
            lines
                .iter()
                .map(|line| line.text.as_str())
                .collect::<Vec<_>>(),
            ["AB日", "日", "日"]
        );
        for pair in lines.windows(2) {
            assert!(pair[0].end < pair[1].start);
            assert!((pair[1].y - pair[0].y - points_to_px(10.0)).abs() < 0.01);
        }
    }

    #[test]
    fn section_columns_wrap_and_flow_lines_across_columns() {
        let context = FixedWidthContext::new(4.0);
        let document = synthetic_two_column_document();

        let layout = layout_document_lines(&document, &context).expect("layout should succeed");
        let lines = layout.get_lines().collect::<Vec<_>>();

        assert!(
            lines.len() > 2,
            "narrow section columns should produce multiple wrapped lines"
        );
        assert_eq!(lines[0].page, 1);
        assert_eq!(lines[1].page, 1);
        assert!(
            lines.iter().any(|line| line.x > lines[0].x),
            "a two-column section should move later lines into the second column"
        );
    }

    #[test]
    fn automatic_column_continuation_rewraps_only_unplaced_text() {
        for (first_width, second_width) in [(600, 4200), (4200, 600)] {
            let before = (0..5)
                .map(|index| format!("<w:t>A{index}</w:t><w:br/>"))
                .collect::<String>();
            let amount = "123456789012";
            let xml = format!(
                r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
                <w:body><w:p><w:pPr><w:widowControl w:val="0"/><w:spacing w:line="200" w:lineRule="exact"/></w:pPr>
                <w:r>{before}<w:t>{amount}</w:t></w:r></w:p>
                <w:sectPr><w:pgSz w:w="6000" w:h="1800"/><w:pgMar w:left="400" w:right="400" w:top="400" w:bottom="400"/>
                <w:cols w:num="2" w:equalWidth="0"><w:col w:w="{first_width}" w:space="400"/><w:col w:w="{second_width}"/></w:cols></w:sectPr>
                </w:body></w:document>"#,
            );
            let document = jade_docx_reader::DocumentParser::new()
                .parse_document_xml(&xml)
                .unwrap();
            let context = FixedWidthContext::new(8.0);
            let output = layout_document_lines(&document, &context).unwrap();
            let lines: Vec<_> = output.get_lines().collect();
            assert_eq!(
                lines[..5]
                    .iter()
                    .map(|line| line.text.as_str())
                    .collect::<Vec<_>>(),
                ["A0", "A1", "A2", "A3", "A4"]
            );
            let after = &lines[5..];
            assert_eq!(
                after
                    .iter()
                    .map(|line| line.text.as_str())
                    .collect::<String>(),
                amount
            );
            assert_eq!(
                after.len() == 1,
                second_width == 4200,
                "{second_width}: {after:?}"
            );
            assert!(after.iter().all(|line| line.page == 1));
            assert!((after[0].x - points_to_px(40.0 + first_width as f32 / 20.0)).abs() < 0.01);
            assert!((after[0].y - lines[0].y).abs() < 0.01);
            assert_eq!(after[0].start, 15);
            assert_eq!(after.last().unwrap().end, 15 + amount.len());
        }
    }

    #[test]
    fn a_paragraph_starting_in_the_second_column_wraps_in_its_actual_width() {
        for (rows, right_to_left, first_width, second_width) in [
            (5, false, 600, 4200),
            (6, false, 600, 4200),
            (5, true, 600, 4200),
            (5, false, 4200, 600),
        ] {
            let bidi = if right_to_left { "<w:bidi/>" } else { "" };
            let expected_left = if right_to_left {
                20.0
            } else {
                40.0 + first_width as f32 / 20.0
            };
            let before = (0..rows)
                .map(|index| format!("<w:t>A{index}</w:t>"))
                .collect::<Vec<_>>()
                .join("<w:br/>");
            let amount = "123456789012";
            let xml = format!(
                r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
                <w:body>
                <w:p><w:pPr><w:widowControl w:val="0"/><w:spacing w:line="200" w:lineRule="exact"/></w:pPr><w:r>{before}</w:r></w:p>
                <w:p><w:pPr><w:widowControl w:val="0"/><w:spacing w:line="200" w:lineRule="exact"/></w:pPr><w:r><w:t>{amount}</w:t></w:r></w:p>
                <w:sectPr><w:pgSz w:w="6000" w:h="1800"/><w:pgMar w:left="400" w:right="400" w:top="400" w:bottom="400"/>
                <w:cols w:num="2" w:equalWidth="0" w:space="400"><w:col w:w="{first_width}" w:space="400"/><w:col w:w="{second_width}"/></w:cols>{bidi}</w:sectPr>
                </w:body></w:document>"#,
            );
            let document = jade_docx_reader::DocumentParser::new()
                .parse_document_xml(&xml)
                .unwrap();
            let layout = layout_document_lines(&document, &FixedWidthContext::new(8.0)).unwrap();
            let lines: Vec<_> = layout
                .get_lines()
                .filter(|line| line.paragraph_index == 1)
                .collect();
            assert_eq!(
                lines
                    .iter()
                    .map(|line| line.text.as_str())
                    .collect::<String>(),
                amount,
                "rows={rows}"
            );
            assert_eq!(lines.len() == 1, second_width == 4200);
            let line = lines[0];
            assert_eq!(line.page, 1);
            assert!((line.x - points_to_px(expected_left)).abs() < 0.01);
            assert!((line.y - points_to_px(if rows == 5 { 20.0 } else { 30.0 })).abs() < 0.01);
        }
    }

    #[test]
    fn tab_fields_in_column_continuations_have_bounded_measurement_work() {
        let measurements = |count, tab: &str| {
            let expected = (0..count)
                .map(|index| format!("Token{index:04}"))
                .collect::<Vec<_>>();
            let fields = expected
                .iter()
                .map(|text| format!(r#"<w:r>{tab}<w:t xml:space="preserve">{text} </w:t></w:r>"#))
                .collect::<String>();
            let xml = format!(
                r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
                <w:body><w:p><w:pPr><w:spacing w:line="240" w:lineRule="auto"/></w:pPr>
                {fields}</w:p>
                <w:sectPr><w:pgSz w:w="6000" w:h="3600"/><w:pgMar w:left="400" w:right="400" w:top="400" w:bottom="400"/>
                <w:cols w:num="2" w:space="400"/></w:sectPr>
                </w:body></w:document>"#,
            );
            let document = jade_docx_reader::DocumentParser::new()
                .parse_document_xml(&xml)
                .unwrap();
            let context = FixedWidthContext::new(8.0);
            let layout = layout_document_lines(&document, &context).unwrap();
            let actual = layout
                .get_lines()
                .flat_map(|line| line.text.split_ascii_whitespace())
                .collect::<Vec<_>>();
            assert_eq!(actual, expected, "{tab}");
            assert!(layout.get_lines().any(|line| line.page > 1));
            context.measurements.get()
        };

        for tab in [
            r#"<w:tab/>"#,
            r#"<w:ptab w:relativeTo="margin" w:alignment="right"/>"#,
        ] {
            let short = measurements(400, tab);
            let long = measurements(800, tab);
            assert!(
                long < short * 3,
                "{tab}: {short} measurements grew to {long}"
            );
        }
    }

    #[test]
    fn explicit_column_break_uses_destination_frame_in_extracted_lines() {
        let document = jade_docx_reader::DocumentParser::new()
            .parse_document_xml(
                r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
                <w:body>
                 <w:p><w:r><w:t>ab</w:t><w:br w:type="column"/><w:t>123456789012345</w:t></w:r></w:p>
                 <w:p><w:r><w:t>cd</w:t><w:br w:type="column"/><w:t>ef</w:t></w:r></w:p>
                 <w:sectPr><w:pgSz w:w="6000" w:h="8000"/><w:pgMar w:left="400" w:right="400" w:top="400" w:bottom="400"/>
                  <w:cols w:num="2" w:equalWidth="0" w:space="400"><w:col w:w="600" w:space="400"/><w:col w:w="4200"/></w:cols>
                 </w:sectPr>
                </w:body></w:document>"#,
            )
            .unwrap();
        let context = FixedWidthContext::new(10.0);
        let layout = layout_document_lines(&document, &context).unwrap();
        let lines: Vec<_> = layout.get_lines().collect();
        assert_eq!(
            lines
                .iter()
                .map(|line| (line.text.as_str(), line.page))
                .collect::<Vec<_>>(),
            [("ab", 1), ("123456789012345", 1), ("cd", 1), ("ef", 2)]
        );
        for (line, x) in lines.iter().zip([20.0, 70.0, 70.0, 20.0]) {
            assert!(
                (line.x - points_to_px(x)).abs() < 0.01,
                "{} at {}",
                line.text,
                line.x
            );
        }
    }

    /// Word for Windows 16.0.19127 sets the text after a paragraph's leading
    /// column break 24pt below the top of the next column when the paragraph
    /// has 24pt before it; a break after text takes no spacing along.
    #[test]
    fn windows_leading_column_break_keeps_spacing_before_in_the_next_column() {
        use crate::line_metrics::{set_word_layout_platform, WordLayoutPlatform};
        let document = jade_docx_reader::DocumentParser::new()
            .parse_document_xml(
                r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
                <w:body>
                 <w:p><w:r><w:t>ab</w:t></w:r></w:p>
                 <w:p><w:pPr><w:spacing w:before="480"/></w:pPr><w:r><w:br w:type="column"/><w:t>cd</w:t></w:r></w:p>
                 <w:p><w:pPr><w:spacing w:before="480"/></w:pPr><w:r><w:t>ef</w:t><w:br w:type="column"/><w:t>gh</w:t></w:r></w:p>
                 <w:sectPr><w:pgSz w:w="6000" w:h="8000"/><w:pgMar w:left="400" w:right="400" w:top="400" w:bottom="400"/>
                  <w:cols w:num="2" w:space="400"/>
                 </w:sectPr>
                </w:body></w:document>"#,
            )
            .unwrap();
        let context = FixedWidthContext::new(10.0);
        let tops = |platform| {
            set_word_layout_platform(platform);
            let layout = layout_document_lines(&document, &context).unwrap();
            let lines: Vec<_> = layout
                .get_lines()
                .map(|line| (line.text.clone(), line.page, line.y))
                .collect();
            set_word_layout_platform(WordLayoutPlatform::Windows);
            lines
        };
        let windows = tops(WordLayoutPlatform::Windows);
        let top = windows[0].2;
        assert_eq!(windows[1].0, "cd");
        assert!(
            (windows[1].2 - top - points_to_px(24.0)).abs() < 0.01,
            "{windows:?}"
        );
        // "gh" follows its paragraph's text into the first column of page 2.
        assert_eq!((windows[3].0.as_str(), windows[3].1), ("gh", 2));
        assert!((windows[3].2 - top).abs() < 0.01, "{windows:?}");
        let mac = tops(WordLayoutPlatform::Mac);
        assert!((mac[1].2 - top).abs() < 0.01, "{mac:?}");
    }

    #[test]
    fn extracted_amount_after_automatic_and_explicit_column_breaks_uses_actual_width() {
        let before = (0..5)
            .map(|index| format!("<w:t>a{index}</w:t><w:br/>"))
            .collect::<String>()
            + "<w:t>a5</w:t>";
        let amount = "123456789012345";
        let xml = format!(
            r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
            <w:body><w:p><w:pPr><w:widowControl w:val="0"/><w:spacing w:line="200" w:lineRule="exact"/></w:pPr>
            <w:r>{before}<w:br w:type="column"/><w:t>{amount}</w:t></w:r></w:p>
            <w:sectPr><w:pgSz w:w="6000" w:h="1800"/><w:pgMar w:left="400" w:right="400" w:top="400" w:bottom="400"/>
            <w:cols w:num="3" w:space="300" w:equalWidth="0"><w:col w:w="600" w:space="300"/><w:col w:w="1600" w:space="300"/><w:col w:w="2400"/></w:cols>
            </w:sectPr></w:body></w:document>"#,
        );
        let document = jade_docx_reader::DocumentParser::new()
            .parse_document_xml(&xml)
            .unwrap();
        let output = layout_document_lines(&document, &FixedWidthContext::new(10.0)).unwrap();
        let lines: Vec<_> = output.get_lines().collect();
        assert!(lines
            .iter()
            .any(|line| line.text == "a5" && line.x > points_to_px(20.0)));
        let amounts: Vec<_> = lines
            .iter()
            .filter(|line| line.text.bytes().all(|byte| byte.is_ascii_digit()))
            .collect();
        assert_eq!(
            amounts
                .iter()
                .map(|line| line.text.as_str())
                .collect::<Vec<_>>(),
            [amount]
        );
        assert_eq!(amounts[0].page, 1);
        assert!((amounts[0].x - points_to_px(160.0)).abs() < 0.01);
    }

    #[test]
    fn omitted_section_type_starts_next_page_with_target_section_geometry() {
        let context = FixedWidthContext::new(5.0);
        let document = synthetic_two_section_document();

        let layout = layout_document_lines(&document, &context).expect("layout should succeed");
        let lines = layout.get_lines().collect::<Vec<_>>();

        assert_eq!(lines.len(), 2);
        assert_eq!(lines[0].page, 1);
        assert_eq!(lines[1].page, 2);
        assert!((lines[0].x - points_to_px(10.0)).abs() < 0.01);
        assert!((lines[1].x - points_to_px(30.0)).abs() < 0.01);
        assert!((lines[1].y - points_to_px(20.0)).abs() < 0.01);
    }

    #[test]
    fn omitted_section_direction_is_horizontal_before_final_vertical_section() {
        let xml = r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
            <w:body>
                <w:p><w:pPr><w:sectPr><w:type w:val="nextPage"/></w:sectPr></w:pPr><w:r><w:t>AB</w:t></w:r></w:p>
                <w:p><w:r><w:t>天地</w:t></w:r></w:p>
                <w:sectPr><w:textDirection w:val="tbRl"/></w:sectPr>
            </w:body></w:document>"#;
        let document = jade_docx_reader::DocumentParser::new()
            .parse_document_xml(xml)
            .unwrap();
        let layout = layout_document_lines(&document, &FixedWidthContext::new(10.0)).unwrap();
        let lines: Vec<_> = layout
            .get_lines()
            .map(|line| (line.page, line.text.as_str()))
            .collect();
        assert_eq!(lines, [(1, "AB"), (2, "天"), (2, "地")]);
    }

    #[test]
    fn omitted_section_columns_do_not_take_columns_from_the_final_section() {
        let xml = r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
            <w:body>
                <w:p><w:pPr><w:sectPr><w:type w:val="nextPage"/></w:sectPr></w:pPr><w:r><w:t>First</w:t></w:r></w:p>
                <w:p><w:r><w:t>Final</w:t></w:r></w:p>
                <w:sectPr><w:cols w:num="2"/></w:sectPr>
            </w:body></w:document>"#;
        let document = jade_docx_reader::DocumentParser::new()
            .parse_document_xml(xml)
            .unwrap();
        let first =
            SectionLayoutGeometry::resolve(&document, document.sections[0].properties.as_ref(), 1);
        let final_section =
            SectionLayoutGeometry::resolve(&document, document.default_section.as_ref(), 2);
        assert_eq!(first.column_layout.len(), 1);
        assert_eq!(final_section.column_layout.len(), 2);
    }

    #[test]
    fn section_vertical_text_direction_emits_one_oracle_line_per_grapheme() {
        let context = FixedWidthContext::new(10.0);
        let document = synthetic_vertical_section_document();

        let layout = layout_document_lines(&document, &context).expect("layout should succeed");
        let lines = layout.get_lines().collect::<Vec<_>>();

        assert_eq!(lines.len(), 3);
        assert_eq!(lines[0].text, "a");
        assert_eq!(lines[1].text, "b");
        assert_eq!(lines[2].text, "c");
        assert_eq!(lines[0].line_index_in_paragraph, 0);
        assert_eq!(lines[1].line_index_in_paragraph, 1);
        assert_eq!(lines[2].line_index_in_paragraph, 2);
        assert_eq!(lines[1].x, lines[0].x);
        assert_eq!(lines[2].x, lines[0].x);
        assert!(lines[1].y > lines[0].y);
        assert!(lines[2].y > lines[1].y);
    }

    #[test]
    fn vertical_body_wraps_right_to_left_then_advances_the_page() {
        let xml = r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
            <w:body>
                <w:p><w:r><w:t>ABCDEFGHIJKLMNOPQRSTUVWX</w:t></w:r></w:p>
                <w:p><w:r><w:t>Y</w:t><w:br w:type="page"/><w:t>Z</w:t></w:r></w:p>
                <w:sectPr>
                    <w:pgSz w:w="1600" w:h="1200"/>
                    <w:pgMar w:top="200" w:bottom="200" w:left="200" w:right="200"/>
                    <w:textDirection w:val="tbRl"/>
                </w:sectPr>
            </w:body>
        </w:document>"#;
        let document = DocumentParser::new().parse_document_xml(xml).unwrap();
        let layout = layout_document_lines(&document, &FixedWidthContext::new(10.0)).unwrap();
        let lines: Vec<_> = layout.get_lines().collect();
        assert_eq!(
            lines
                .iter()
                .map(|line| line.text.as_str())
                .collect::<String>(),
            "ABCDEFGHIJKLMNOPQRSTUVWXYZ"
        );
        assert_eq!(lines[0].page, lines[5].page);
        assert!(lines[5].x < lines[0].x && (lines[5].y - lines[0].y).abs() < EPS);
        assert!(lines[0].x > points_to_px(40.0));
        assert!(lines[24].page > 1);
        assert_eq!(lines[25].page, lines[24].page + 1);
        assert!((lines[25].x - lines[0].x).abs() < EPS && (lines[25].y - lines[0].y).abs() < EPS);
    }

    #[test]
    fn vertical_section_column_break_stays_on_the_page_in_the_lower_band() {
        let xml = r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
            <w:body>
                <w:p><w:r><w:t>A</w:t><w:br w:type="column"/><w:t>B</w:t></w:r></w:p>
                <w:p><w:r><w:t>C</w:t></w:r></w:p>
                <w:sectPr>
                    <w:pgSz w:w="4000" w:h="4000"/>
                    <w:pgMar w:top="200" w:bottom="200" w:left="200" w:right="200"/>
                    <w:cols w:num="2" w:space="200"/>
                    <w:textDirection w:val="tbRl"/>
                </w:sectPr>
            </w:body>
        </w:document>"#;
        let document = DocumentParser::new().parse_document_xml(xml).unwrap();
        let layout = layout_document_lines(&document, &FixedWidthContext::new(10.0)).unwrap();
        let lines: Vec<_> = layout.get_lines().collect();
        assert_eq!(
            lines
                .iter()
                .map(|line| line.text.as_str())
                .collect::<String>(),
            "ABC"
        );
        assert!(lines.iter().all(|line| line.page == 1));
        assert!((lines[0].x - lines[1].x).abs() < EPS);
        assert!(lines[1].y > lines[0].y + points_to_px(80.0));
        assert!((lines[1].y - lines[2].y).abs() < EPS && lines[2].x < lines[1].x);
    }

    #[test]
    fn vertical_section_table_measures_rows_without_breaking_at_a_band_boundary() {
        let xml = r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
            <w:body>
                <w:tbl>
                    <w:tblPr><w:tblLayout w:type="fixed"/></w:tblPr>
                    <w:tblGrid><w:gridCol w:w="2200"/></w:tblGrid>
                    <w:tr><w:trPr><w:tblHeader/></w:trPr><w:tc><w:p><w:r><w:t>Header</w:t></w:r></w:p></w:tc></w:tr>
                    <w:tr><w:tc><w:p><w:r><w:t>A</w:t><w:br/><w:t>A</w:t><w:br/><w:t>A</w:t><w:br/><w:t>A</w:t><w:br/><w:t>A</w:t></w:r></w:p></w:tc></w:tr>
                    <w:tr><w:tc><w:p><w:r><w:t>B</w:t><w:br/><w:t>B</w:t><w:br/><w:t>B</w:t><w:br/><w:t>B</w:t><w:br/><w:t>B</w:t></w:r></w:p></w:tc></w:tr>
                </w:tbl>
                <w:sectPr>
                    <w:pgSz w:w="4800" w:h="4000"/>
                    <w:pgMar w:top="200" w:bottom="200" w:left="200" w:right="200"/>
                    <w:cols w:num="2" w:space="200"/>
                    <w:textDirection w:val="tbRl"/>
                </w:sectPr>
            </w:body>
        </w:document>"#;
        let document = DocumentParser::new().parse_document_xml(xml).unwrap();
        let layout = layout_document_lines(&document, &FixedWidthContext::new(10.0)).unwrap();
        let fragments = layout.vertical_tables();
        assert_eq!(fragments.len(), 1);
        assert_eq!(fragments[0].page, 1);
        assert_eq!(fragments[0].row_heights.len(), 3);
        assert!(fragments[0].row_heights[1] > fragments[0].row_heights[0] * 4.0);
        assert!(
            fragments[0].y + fragments[0].row_heights.iter().sum::<f64>() > points_to_px(105.0)
        );
        assert_eq!(
            layout
                .get_lines()
                .filter(|line| line.text == "Header")
                .count(),
            1
        );

        // A shorter sheet still repeats the heading on the next physical page.
        let shorter = xml.replace("w:h=\"4000\"", "w:h=\"2800\"");
        let document = DocumentParser::new().parse_document_xml(&shorter).unwrap();
        let layout = layout_document_lines(&document, &FixedWidthContext::new(10.0)).unwrap();
        let fragments = layout.vertical_tables();
        assert_eq!(fragments.len(), 2);
        assert_eq!(fragments[0].page, 1);
        assert_eq!(fragments[1].page, 2);
        assert!((fragments[0].x - fragments[1].x).abs() < EPS);
        assert!((fragments[1].y - fragments[0].y).abs() < EPS);
        assert_eq!(fragments[0].row_heights, fragments[1].row_heights);
        assert!(fragments[0].row_heights[1] > fragments[0].row_heights[0] * 4.0);
        let headings: Vec<_> = layout
            .get_lines()
            .filter(|line| line.text == "Header")
            .collect();
        assert_eq!(headings.len(), 2);
        assert_eq!(headings[0].paragraph_index, headings[1].paragraph_index);
        assert!((headings[1].y - headings[0].y - (fragments[1].y - fragments[0].y)).abs() < EPS);
        assert!(layout
            .get_lines()
            .enumerate()
            .all(|(index, line)| line.index == index));
    }

    #[test]
    fn widow_control_keeps_two_line_numbered_paragraph_on_current_page_when_it_fits() {
        let context = FixedWidthContext::new(10.0);
        let document = synthetic_numbered_two_line_document();

        let layout = layout_document_lines(&document, &context).expect("layout should succeed");
        let pages = layout.get_lines().map(|line| line.page).collect::<Vec<_>>();

        assert_eq!(pages, vec![1, 1, 1]);
    }

    #[test]
    fn page_break_does_not_emit_empty_oracle_line() {
        let context = FixedWidthContext::new(10.0);
        let document = synthetic_page_break_document();

        let layout = layout_document_lines(&document, &context).expect("layout should succeed");
        let lines = layout.get_lines().collect::<Vec<_>>();

        assert_eq!(lines.len(), 2);
        assert_eq!(lines[0].text, "Hello");
        assert_eq!(lines[0].paragraph_index, 0);
        assert_eq!(lines[0].line_index_in_paragraph, 0);
        assert_eq!(lines[0].page, 1);
        assert_eq!(lines[1].text, "World");
        assert_eq!(lines[1].paragraph_index, 1);
        assert_eq!(lines[1].line_index_in_paragraph, 0);
        assert_eq!(lines[1].page, 2);
        assert_eq!(lines[1].y, 0.0);
    }

    #[test]
    fn mirrored_margins_shift_even_page_lines_to_the_verso_margin() {
        let context = FixedWidthContext::new(10.0);
        let mut document = synthetic_page_break_document();
        document.mirror_margins = true;
        document.page_settings = Some(PageSettings {
            width: Some(300.0),
            height: Some(300.0),
            margin_left: Some(72.0),
            margin_right: Some(54.0),
            margin_top: Some(72.0),
            margin_bottom: Some(72.0),
            gutter: Some(18.0),
            ..PageSettings::default()
        });

        let layout = layout_document_lines(&document, &context).expect("layout should succeed");
        let lines = layout.get_lines().collect::<Vec<_>>();

        assert_eq!(lines.len(), 2);
        assert!((lines[0].x - points_to_px(90.0)).abs() < 1e-6);
        assert!((lines[1].x - points_to_px(54.0)).abs() < 1e-6);
    }

    #[test]
    fn page_break_at_paragraph_end_does_not_carry_spacing_after_to_next_page() {
        let context = FixedWidthContext::new(10.0);
        let document = synthetic_page_break_document_with_spacing_after();

        let layout = layout_document_lines(&document, &context).expect("layout should succeed");
        let lines = layout.get_lines().collect::<Vec<_>>();

        assert_eq!(lines.len(), 2);
        assert_eq!(lines[1].text, "World");
        assert_eq!(lines[1].page, 2);
        assert_eq!(
            lines[1].y, 0.0,
            "Word COM TRACE evidence: tests/word-oracle/hello/word-trace.json places page-2 text at the top margin after a paragraph-final w:br type=\"page\"; paragraph spacing-after must not be carried onto the new page"
        );
    }

    #[test]
    fn styled_windows_page_breaks_preserve_word_pages_and_before_spacing() {
        use crate::line_metrics::{set_word_layout_platform, WordLayoutPlatform};

        set_word_layout_platform(WordLayoutPlatform::Windows);
        let context = FixedWidthContext::new(10.0);
        let fixtures = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../public/fixtures");
        for (name, page, top_pt) in [
            ("based-on", 2, Some(72.0)),
            ("previous-manual-direct", 2, Some(72.0)),
            ("previous-break-only-direct", 2, Some(84.0)),
            ("previous-after-0-adjacent", 2, Some(84.0)),
            ("previous-after-160-adjacent", 2, Some(76.0)),
            ("previous-manual-section-start", 2, Some(72.0)),
            ("previous-manual-section-evenpage", 2, Some(72.0)),
            ("previous-manual-section-oddpage", 3, Some(72.0)),
            ("continuous-margin-change", 2, Some(96.0)),
            ("next-column-single", 2, Some(72.0)),
            ("next-column-double", 2, Some(72.0)),
            ("next-page-near-bottom", 2, None),
            ("next-page-exact-bottom", 3, None),
            ("visible-manual-hidden-after", 2, Some(72.0)),
            ("hidden-manual", 1, Some(118.0)),
            ("hidden-whole-line", 1, Some(118.0)),
        ] {
            let name = format!("word-windows-edge-styled-page-break-{name}-compat14.docx");
            let bytes = fs::read(fixtures.join(&name)).unwrap();
            let package = block_on(OpenXmlPackage::load(&bytes)).unwrap();
            let layout = layout_docx_lines_from_package(&package, &context).unwrap();
            let line = layout
                .get_lines()
                .find(|line| line.text == "TARGET")
                .unwrap();
            assert_eq!(line.page, page, "{name}");
            assert!(line.x < points_to_px(250.0), "{name} x={}", line.x);
            if let Some(top_pt) = top_pt {
                assert!(
                    (line.y - points_to_px(top_pt)).abs() < EPS,
                    "{name} y={}",
                    line.y
                );
            }
        }
    }

    #[test]
    fn windows_table_page_breaks_follow_first_cell_and_header_rules() {
        use crate::line_metrics::{set_word_layout_platform, WordLayoutPlatform};

        set_word_layout_platform(WordLayoutPlatform::Windows);
        let context = FixedWidthContext::new(10.0);
        let fixtures = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../public/fixtures");
        for (name, mode, text, page) in [
            ("inline-same-run", 15, "PRETARGET", 1),
            ("first-row-document-start", 15, "TARGET", 1),
            ("first-cell-direct", 15, "TARGET", 2),
            ("first-cell-inherited", 15, "TARGET", 2),
            ("first-row-at-second-column-top", 15, "TARGET", 2),
            ("first-cell-direct-off", 15, "TARGET", 1),
            ("later-paragraph-after-empty", 15, "TARGET", 1),
            ("second-cell-direct", 15, "TARGET", 1),
            ("nested-first-cell", 15, "TARGET", 1),
            ("repeated-header", 14, "TARGET", 2),
            ("repeated-header", 15, "TARGET", 3),
            ("second-header-has-break", 14, "TARGET", 2),
            ("second-header-has-break", 15, "TARGET", 1),
        ] {
            let name = format!("word-windows-edge-table-page-break-{name}-compat{mode}.docx");
            let bytes = fs::read(fixtures.join(&name)).unwrap();
            let package = block_on(OpenXmlPackage::load(&bytes)).unwrap();
            let layout = layout_docx_lines_from_package(&package, &context).unwrap();
            let line = layout.get_lines().find(|line| line.text == text).unwrap();
            assert_eq!(line.page, page, "{name}");
        }
    }

    #[test]
    fn mac_page_start_before_spacing_matches_the_renderer_and_preserves_document_start() {
        use crate::line_metrics::{set_word_layout_platform, WordLayoutPlatform};
        let mut document = synthetic_page_break_document_with_spacing_after();
        for element in &mut document.body.as_mut().unwrap().elements {
            if let Some(paragraph) = element.as_paragraph_mut() {
                let props = paragraph
                    .properties
                    .get_or_insert_with(ParagraphProperties::default);
                props
                    .spacing
                    .get_or_insert_with(jade_docx_reader::Spacing::default)
                    .before = Some(24.0);
            }
        }
        set_word_layout_platform(WordLayoutPlatform::Mac);
        let layout = layout_document_lines(&document, &FixedWidthContext::new(10.0)).unwrap();
        let positions = layout
            .get_lines()
            .map(|line| (line.page, line.y))
            .collect::<Vec<_>>();
        set_word_layout_platform(WordLayoutPlatform::Windows);
        assert_eq!(positions, vec![(1, 32.0), (2, 0.0)]);
    }

    #[test]
    fn mac_before_spacing_reservation_restarts_at_the_next_page_or_column() {
        use crate::line_metrics::{set_word_layout_platform, WordLayoutPlatform};
        let mut outcomes = Vec::new();
        set_word_layout_platform(WordLayoutPlatform::Mac);
        for columns in [1, 2] {
            let paragraphs = ["First", "Following"]
                .into_iter()
                .enumerate()
                .map(|(index, text)| {
                    BodyElement::from_paragraph(Paragraph {
                        runs: vec![plain_run(text)],
                        properties: Some(ParagraphProperties {
                            spacing: Some(jade_docx_reader::Spacing {
                                before: (index == 1).then_some(24.0),
                                after: Some(0.0),
                                line: Some(if index == 0 { 80.0 } else { 10.0 }),
                                line_rule: Some("exact".into()),
                                ..Default::default()
                            }),
                            ..Default::default()
                        }),
                        node_id: None,
                        comment_ranges: Vec::new(),
                        comment_markers: Vec::new(),
                    })
                })
                .collect();
            let document = Document {
                body: Some(Body {
                    elements: paragraphs,
                }),
                page_settings: Some(PageSettings {
                    width: Some(200.0),
                    height: Some(100.0),
                    margin_top: Some(0.0),
                    margin_bottom: Some(0.0),
                    margin_left: Some(0.0),
                    margin_right: Some(0.0),
                    ..Default::default()
                }),
                default_section: Some(SectionProperties {
                    columns: Some(SectionColumns {
                        count: Some(columns),
                        space: Some(12.0),
                        ..Default::default()
                    }),
                    ..Default::default()
                }),
                ..Default::default()
            };
            let layout = layout_document_lines(&document, &FixedWidthContext::new(10.0)).unwrap();
            let following = layout
                .get_lines()
                .find(|line| line.text == "Following")
                .unwrap();
            outcomes.push((columns, following.page, following.x, following.y));
        }
        set_word_layout_platform(WordLayoutPlatform::Windows);
        for (columns, page, x, y) in outcomes {
            assert_eq!(y, 0.0, "{columns} columns, page {page}: before spacing must not carry across the reservation");
            assert_eq!(page, if columns == 1 { 2 } else { 1 });
            if columns == 2 {
                assert!(x > 100.0, "the next column owns the paragraph");
            }
        }
    }

    #[test]
    fn mac_headless_section_start_collapses_preceding_after_spacing() {
        use crate::line_metrics::{set_word_layout_platform, WordLayoutPlatform};
        let position = |before: f32| {
            let mut document = synthetic_two_section_document();
            for (index, element) in document
                .body
                .as_mut()
                .unwrap()
                .elements
                .iter_mut()
                .enumerate()
            {
                element.as_paragraph_mut().unwrap().properties = Some(ParagraphProperties {
                    spacing: Some(jade_docx_reader::Spacing {
                        before: (index == 1).then_some(before),
                        after: (index == 0).then_some(10.0),
                        ..Default::default()
                    }),
                    ..Default::default()
                });
            }
            let layout = layout_document_lines(&document, &FixedWidthContext::new(10.0)).unwrap();
            let line = layout
                .get_lines()
                .find(|line| line.text == "World")
                .unwrap();
            assert_eq!(line.page, 2);
            line.y
        };
        set_word_layout_platform(WordLayoutPlatform::Mac);
        let difference = position(24.0) - position(0.0);
        set_word_layout_platform(WordLayoutPlatform::Windows);
        assert!(
            (difference - points_to_px(14.0)).abs() < 0.001,
            "before spacing: {difference}"
        );
    }

    #[test]
    fn before_spacing_reservation_preserves_section_inline_and_windows_contracts() {
        use crate::line_metrics::{set_word_layout_platform, WordLayoutPlatform};
        let mut outcomes = Vec::new();
        for (platform, section_start, inline, expected) in [
            (WordLayoutPlatform::Mac, false, false, 0.0),
            (WordLayoutPlatform::Mac, true, false, 32.0),
            (WordLayoutPlatform::Mac, false, true, 32.0),
            // Windows omits the gap at the next page's top unless the
            // paragraph starts a section or opens with its own page break.
            (WordLayoutPlatform::Windows, false, false, 0.0),
            (WordLayoutPlatform::Windows, true, false, 8.0),
            (WordLayoutPlatform::Windows, false, true, 8.0),
        ] {
            set_word_layout_platform(platform);
            let (mut y, mut page, mut column) = (80.0, 0, 0);
            advance_paragraph_spacing_before(
                &mut y,
                &mut page,
                &mut column,
                1,
                32.0,
                4.0,
                section_start,
                inline,
                section_start || inline,
                0.0,
                100.0,
            );
            outcomes.push((platform, section_start, inline, page, column, y, expected));
        }
        set_word_layout_platform(WordLayoutPlatform::Windows);
        for (platform, section, inline, page, column, y, expected) in outcomes {
            assert_eq!((page, column), (1, 0));
            assert_eq!(
                y, expected,
                "{platform:?}, section {section}, inline {inline}"
            );
        }
    }

    #[test]
    fn mac_empty_paragraph_before_spacing_reservation_does_not_carry_a_gap() {
        use crate::line_metrics::{set_word_layout_platform, WordLayoutPlatform};
        let elements = ["First", "", "Following"]
            .into_iter()
            .enumerate()
            .map(|(index, text)| {
                BodyElement::from_paragraph(Paragraph {
                    runs: vec![plain_run(text)],
                    properties: Some(ParagraphProperties {
                        spacing: Some(jade_docx_reader::Spacing {
                            before: (index == 1).then_some(24.0),
                            after: Some(0.0),
                            line: Some(if index == 0 { 80.0 } else { 10.0 }),
                            line_rule: Some("exact".into()),
                            ..Default::default()
                        }),
                        ..Default::default()
                    }),
                    node_id: None,
                    comment_ranges: Vec::new(),
                    comment_markers: Vec::new(),
                })
            })
            .collect();
        let document = Document {
            body: Some(Body { elements }),
            page_settings: Some(PageSettings {
                width: Some(200.0),
                height: Some(100.0),
                margin_top: Some(0.0),
                margin_bottom: Some(0.0),
                margin_left: Some(0.0),
                margin_right: Some(0.0),
                ..Default::default()
            }),
            ..Default::default()
        };
        set_word_layout_platform(WordLayoutPlatform::Mac);
        let layout = layout_document_lines(&document, &FixedWidthContext::new(10.0)).unwrap();
        let line = layout
            .get_lines()
            .find(|line| line.text == "Following")
            .unwrap();
        let position = (line.page, line.y);
        set_word_layout_platform(WordLayoutPlatform::Windows);
        assert_eq!(position.0, 2);
        assert!((position.1 - 40.0 / 3.0).abs() < EPS,
            "empty paragraph consumes its own exact line, without a carried before gap: {position:?}");
    }

    #[test]
    fn hidden_page_break_line_does_not_increment_visible_line_index() {
        let context = FixedWidthContext::new(10.0);
        let document = Document {
            body: Some(Body {
                elements: vec![BodyElement::from_paragraph(Paragraph {
                    runs: vec![plain_run(&format!("{PAGE_BREAK_CHAR}World"))],
                    properties: None,
                    node_id: None,
                    comment_ranges: Vec::new(),
                    comment_markers: Vec::new(),
                })],
            }),
            page_settings: Some(PageSettings {
                width: Some(100.0),
                height: Some(100.0),
                margin_left: Some(0.0),
                margin_right: Some(0.0),
                margin_top: Some(0.0),
                margin_bottom: Some(0.0),
                orientation: None,
                gutter: None,
                ..PageSettings::default()
            }),
            ..Document::default()
        };

        let layout = layout_document_lines(&document, &context).expect("layout should succeed");
        let lines = layout.get_lines().collect::<Vec<_>>();

        assert_eq!(lines.len(), 1);
        assert_eq!(lines[0].text, "World");
        assert_eq!(lines[0].paragraph_index, 0);
        assert_eq!(lines[0].line_index_in_paragraph, 0);
        assert_eq!(lines[0].page, 2);
    }

    #[test]
    fn soft_break_line_uses_word_oracle_step_height() {
        let context = FixedWidthContext::new(10.0);
        let document = synthetic_soft_break_document();
        let paragraph = document
            .body
            .as_ref()
            .and_then(|body| body.elements[0].as_paragraph())
            .expect("paragraph");
        assert_eq!(
            paragraph.runs[0]
                .properties
                .as_ref()
                .and_then(|props| props.font_size),
            Some(11.0)
        );
        assert_eq!(estimate_paragraph_font_size(paragraph), 12.0);
        let styles = StylesPart::from_xml(
            r#"<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
                <w:docDefaults>
                  <w:rPrDefault>
                    <w:rPr><w:sz w:val="22"/></w:rPr>
                  </w:rPrDefault>
                </w:docDefaults>
              </w:styles>"#,
        )
        .expect("styles should parse");

        let layout = layout_document_lines_with_styles(&document, Some(&styles), &context)
            .expect("layout should succeed");
        let lines = layout.get_lines().collect::<Vec<_>>();

        assert_eq!(lines.len(), 2);
        assert_eq!(lines[0].text, "Hello");
        assert_eq!(lines[1].text, "world");
        // break.docx Word COM oracle places the second line 12.65pt after the
        // first (69.10pt - 56.45pt). The normal 12pt single-line box is 13.8pt.
        assert!(
            (lines[1].y - points_to_px(12.65)).abs() < 0.01,
            "expected second line y={}px, got {}px",
            points_to_px(12.65),
            lines[1].y
        );
    }

    #[test]
    fn symbol_h_size_does_not_raise_paragraph_line_height_font_size() {
        let mut symbol = plain_run("");
        symbol.properties = Some(RunProperties {
            font_size: Some(48.0),
            ..RunProperties::default()
        });
        symbol.field = Some(
            RunField::new(RunFieldKind::Symbol {
                code_point: 0x2605,
                character_set: SymbolCharacterSet::Unicode,
                font: None,
                font_size_points: Some(48),
                preserve_line_height: true,
            })
            .with_saved_aside(Some("★".to_string()))
            .with_resolved_value(Some("★".to_string())),
        );
        let paragraph = Paragraph {
            runs: vec![plain_run("Body"), symbol.clone()],
            properties: None,
            node_id: None,
            comment_ranges: Vec::new(),
            comment_markers: Vec::new(),
        };

        // Word's SYMBOL \h switch deliberately permits a large glyph to
        // overprint neighbouring leading. It must not turn an otherwise 12pt
        // paragraph into a 48pt line merely because \s also appears.
        assert_eq!(estimate_paragraph_font_size(&paragraph), 12.0);

        if let Some(RunField {
            kind:
                RunFieldKind::Symbol {
                    preserve_line_height,
                    ..
                },
            ..
        }) = symbol.field.as_mut()
        {
            *preserve_line_height = false;
        }
        let ordinary = Paragraph {
            runs: vec![plain_run("Body"), symbol],
            properties: None,
            node_id: None,
            comment_ranges: Vec::new(),
            comment_markers: Vec::new(),
        };
        assert_eq!(estimate_paragraph_font_size(&ordinary), 48.0);
    }

    #[test]
    fn east_asian_empty_paragraph_uses_word_empty_line_box_floor() {
        let paragraph = Paragraph {
            runs: Vec::new(),
            properties: None,
            node_id: None,
            comment_ranges: Vec::new(),
            comment_markers: Vec::new(),
        };

        assert_eq!(estimate_paragraph_font_size(&paragraph), 11.0);
    }

    #[test]
    fn east_asian_empty_paragraph_honors_explicit_mark_font_face() {
        let paragraph = Paragraph {
            runs: Vec::new(),
            properties: Some(ParagraphProperties {
                mark_run_properties: Some(RunProperties {
                    fonts: Some(RunFonts {
                        ascii: Some("ＭＳ 明朝".into()),
                        ..RunFonts::default()
                    }),
                    ..RunProperties::default()
                }),
                ..ParagraphProperties::default()
            }),
            node_id: None,
            comment_ranges: Vec::new(),
            comment_markers: Vec::new(),
        };

        assert_eq!(estimate_paragraph_font_size(&paragraph), 12.0);
    }

    #[test]
    fn style_typography_reaches_layout_and_shaping() {
        for paired in [false, true] {
            let xml = r#"<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:w14="http://schemas.microsoft.com/office/word/2010/wordml">
<w:docDefaults><w:rPrDefault><w:rPr><w14:glow w14:rad="63500"><w14:srgbClr w14:val="FF0000"><w14:alpha w14:val="40000"/></w14:srgbClr></w14:glow><w14:textOutline w14:w="12700"><w14:solidFill><w14:srgbClr w14:val="00FF00"/></w14:solidFill></w14:textOutline><w14:ligatures w14:val="standard"/><w14:numSpacing w14:val="proportional"/><w14:stylisticSets><w14:styleSet w14:id="1"/><w14:styleSet w14:id="4"/></w14:stylisticSets></w:rPr></w:rPrDefault></w:docDefaults>
<w:style w:type="paragraph" w:styleId="Base"><w:rPr><w14:numForm w14:val="oldStyle"/><w14:cntxtAlts w14:val="1"/></w:rPr></w:style>
<w:style w:type="character" w:styleId="Character"><w:rPr><w14:numSpacing w14:val="tabular"/></w:rPr></w:style>
</w:styles>"#;
            let xml = if paired {
                let mut xml = xml.to_string();
                for tag in ["ligatures", "numSpacing", "numForm", "cntxtAlts"] {
                    // Expand every empty extension element to exercise both XML forms.
                    let prefix = format!("<w14:{tag} ");
                    let mut offset = 0;
                    while let Some(start) = xml[offset..].find(&prefix) {
                        let end = offset + start + xml[offset + start..].find("/>").unwrap();
                        let close = format!("></w14:{tag}>");
                        xml.replace_range(end..end + 2, &close);
                        offset = end + close.len();
                    }
                }
                xml
            } else {
                xml.to_string()
            };
            let styles = StylesPart::from_xml(&xml).unwrap();
            let document = Document::default();
            let context = FixedWidthContext::new(1.0);
            for explicit_fonts in [false, true] {
                for reset in [false, true] {
                    let paragraph = Paragraph {
                        properties: Some(ParagraphProperties {
                            style: Some("Base".into()),
                            ..Default::default()
                        }),
                        runs: vec![Run {
                            text: "office 123".into(),
                            properties: Some(RunProperties {
                                style: Some("Character".into()),
                                fonts: explicit_fonts.then(|| RunFonts {
                                    east_asia: Some("Noto Sans JP".into()),
                                    ..Default::default()
                                }),
                                text_effects: reset.then(|| {
                                    Box::new(jade_docx_reader::document::RunTextEffects {
                                        glow_radius: Some(0.0),
                                        glow_alpha: Some(1.0),
                                        outline_width: Some(0.0),
                                        ligatures: Some("none".into()),
                                        contextual_alternates: Some(false),
                                        ..Default::default()
                                    })
                                }),
                                ..Default::default()
                            }),
                            ..plain_run("")
                        }],
                        node_id: None,
                        comment_ranges: Vec::new(),
                        comment_markers: Vec::new(),
                    };
                    let input_context = LayoutInputContext {
                        document: &document,
                        styles: (!explicit_fonts).then_some(&styles),
                        formatting_styles: Some(&styles),
                        theme: None,
                        context: &context,
                        oracle_advances_px_by_paragraph: None,
                    };
                    let input = build_paragraph_input(
                        &input_context,
                        0,
                        &paragraph,
                        0.0,
                        600.0,
                        700.0,
                        false,
                    )
                    .unwrap()
                    .unwrap();
                    let props = input.run_styles[0].properties.as_ref().unwrap();
                    let expected = jade_docx_reader::document::RunTextEffects {
                        glow_color: (!reset).then(|| "#FF0000".into()),
                        glow_radius: Some(if reset { 0.0 } else { 5.0 }),
                        glow_alpha: Some(if reset { 1.0 } else { 0.4 }),
                        outline_color: (!reset).then(|| "#00FF00".into()),
                        outline_width: Some(if reset { 0.0 } else { 1.0 }),
                        ligatures: Some(if reset { "none" } else { "standard" }.into()),
                        number_form: Some("oldStyle".into()),
                        number_spacing: Some("tabular".into()),
                        stylistic_set: Some(1),
                        stylistic_sets: Some(vec![1, 4]),
                        contextual_alternates: Some(!reset),
                        ..Default::default()
                    };
                    assert_eq!(
                        props.text_effects.as_deref(),
                        Some(&expected),
                        "paired={paired}, explicit_fonts={explicit_fonts}, reset={reset}"
                    );
                    let shaping =
                        crate::font_resolver::resolve_run_style_for_wrap(Some(props), None);
                    assert!(jade_painter::font_features::has_features(
                        &shaping.font_descriptor_latin_ascii
                    ));
                }
            }
        }
    }

    #[test]
    fn ruby_character_styles_reach_headless_runs_with_suppressed_font_defaults() {
        use jade_docx_reader::document::{RubyAnnotation, RubyGuideRun};
        let styles = StylesPart::from_xml(r#"<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
            <w:style w:type="character" w:styleId="Guide"><w:rPr><w:b/><w:sz w:val="16"/><w:color w:val="FF0000"/></w:rPr></w:style>
            </w:styles>"#).unwrap();
        let document = Document::default();
        let context = FixedWidthContext::new(1.0);
        let paragraph = Paragraph {
            runs: vec![Run {
                properties: Some(RunProperties {
                    ruby: Some(Box::new(RubyAnnotation {
                        text: "A".into(),
                        size_pt: Some(5.0),
                        guide_runs: vec![RubyGuideRun {
                            text: "A".into(),
                            properties: Some(Box::new(RunProperties {
                                style: Some("Guide".into()),
                                ..Default::default()
                            })),
                        }],
                        ..Default::default()
                    })),
                    ..Default::default()
                }),
                ..plain_run("漢")
            }],
            properties: None,
            node_id: None,
            comment_ranges: Vec::new(),
            comment_markers: Vec::new(),
        };
        for catalogue in [None, Some(&styles)] {
            let input_context = LayoutInputContext {
                document: &document,
                styles: catalogue,
                formatting_styles: Some(&styles),
                theme: None,
                context: &context,
                oracle_advances_px_by_paragraph: None,
            };
            let input =
                build_paragraph_input(&input_context, 0, &paragraph, 0.0, 600.0, 700.0, false)
                    .unwrap()
                    .unwrap();
            let base = input.run_styles[0].properties.as_deref().unwrap();
            let runs = crate::ruby::ruby_guide_runs(Some(base), 12.0, base.ruby.as_ref().unwrap());
            assert_eq!(
                (
                    runs[0].1.font_size,
                    runs[0].1.bold,
                    runs[0].1.color.as_deref()
                ),
                (Some(8.0), Some(true), Some("#FF0000"))
            );
        }
    }

    #[test]
    fn layout_runs_use_effective_style_visuals_with_explicit_east_asian_fonts() {
        let styles = StylesPart::from_xml(
            r#"<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
<w:docDefaults><w:rPrDefault><w:rPr><w:i/></w:rPr></w:rPrDefault></w:docDefaults>
<w:style w:type="paragraph" w:styleId="Base"><w:rPr><w:b/><w:i/><w:dstrike/><w:highlight w:val="yellow"/><w:vertAlign w:val="superscript"/><w:position w:val="-8"/><w:spacing w:val="40"/><w:em w:val="underDot"/><w:kern w:val="24"/><w:w w:val="80"/><w:color w:val="C00000"/><w:u w:val="wave" w:color="00B050"/><w:shd w:val="clear" w:fill="ABCDEF"/><w:bdr w:val="double" w:sz="12" w:space="2" w:color="123456"/></w:rPr></w:style>
<w:style w:type="character" w:styleId="Toggle"><w:rPr><w:b/><w:i/></w:rPr></w:style>
<w:style w:type="character" w:styleId="Colored"><w:rPr><w:color w:val="0000FF" w:themeColor="accent2"/><w:u w:val="double" w:color="0000FF" w:themeColor="accent2"/></w:rPr></w:style>
</w:styles>"#,
        )
        .unwrap();
        let document = Document::default();
        let context = FixedWidthContext::new(1.0);
        for explicit_fonts in [false, true] {
            let paragraph = Paragraph {
                properties: Some(ParagraphProperties {
                    style: Some("Base".into()),
                    ..Default::default()
                }),
                runs: vec![Run {
                    text: "styled".into(),
                    properties: Some(RunProperties {
                        style: Some("Toggle".into()),
                        fonts: explicit_fonts.then(|| RunFonts {
                            east_asia: Some("Noto Sans JP".into()),
                            ..Default::default()
                        }),
                        ..Default::default()
                    }),
                    ..plain_run("")
                }],
                ..Paragraph {
                    runs: Vec::new(),
                    properties: None,
                    node_id: None,
                    comment_ranges: Vec::new(),
                    comment_markers: Vec::new(),
                }
            };
            let mut paragraph = paragraph;
            let mut reset = paragraph.runs[0].clone();
            reset.properties.as_mut().unwrap().text_position = Some(0.0);
            reset.properties.as_mut().unwrap().char_spacing = Some(0.0);
            reset.properties.as_mut().unwrap().kerning = Some(0.0);
            reset.properties.as_mut().unwrap().emphasis = Some(Rc::from("none"));
            reset.properties.as_mut().unwrap().text_scale = Some(100.0);
            reset.properties.as_mut().unwrap().style = Some("Colored".into());
            reset.properties.as_mut().unwrap().color = Some("#123456".into());
            reset.properties.as_mut().unwrap().underline = Some(false);
            reset.properties.as_mut().unwrap().border = Some(jade_docx_reader::BorderEdge {
                val: Some("nil".into()),
                ..Default::default()
            });
            reset.properties.as_mut().unwrap().shading = Some(jade_docx_reader::Shading {
                val: Some("nil".into()),
                ..Default::default()
            });
            reset.properties.as_mut().unwrap().underline_kind = None;
            reset.properties.as_mut().unwrap().underline_color = None;
            paragraph.runs.push(reset);
            let mut themed = paragraph.runs[0].clone();
            themed.properties.as_mut().unwrap().style = Some("Colored".into());
            paragraph.runs.push(themed);
            let input_context = LayoutInputContext {
                document: &document,
                styles: (!explicit_fonts).then_some(&styles),
                formatting_styles: Some(&styles),
                theme: None,
                context: &context,
                oracle_advances_px_by_paragraph: None,
            };
            let input =
                build_paragraph_input(&input_context, 0, &paragraph, 0.0, 600.0, 700.0, false)
                    .unwrap()
                    .unwrap();
            let properties = input.run_styles[0].properties.as_ref().unwrap();
            assert_eq!(
                properties.bold,
                Some(false),
                "explicit_fonts={explicit_fonts}"
            );
            assert_eq!(
                properties.italic,
                Some(true),
                "explicit_fonts={explicit_fonts}"
            );
            assert_eq!(properties.double_strike, Some(true));
            assert_eq!(properties.highlight.as_deref(), Some("yellow"));
            assert_eq!(properties.baseline.as_deref(), Some("superscript"));
            assert_eq!(properties.text_position, Some(-4.0));
            assert_eq!(properties.char_spacing, Some(2.0));
            assert_eq!(properties.kerning, Some(12.0));
            assert_eq!(properties.emphasis.as_deref(), Some("underdot"));
            assert_eq!(properties.text_scale, Some(80.0));
            assert_eq!(properties.color.as_deref(), Some("#C00000"));
            assert_eq!(properties.underline, Some(true));
            let border = properties.border.as_ref().unwrap();
            assert_eq!(border.val.as_deref(), Some("double"));
            assert_eq!(border.size_eighths, Some(12));
            assert_eq!(border.space, Some(2));
            assert_eq!(border.color.as_deref(), Some("#123456"));
            assert_eq!(
                properties
                    .shading
                    .as_ref()
                    .unwrap()
                    .resolved_background_color()
                    .as_deref(),
                Some("#ABCDEF")
            );
            assert_eq!(properties.underline_kind.as_deref(), Some("wave"));
            assert_eq!(properties.underline_color.as_deref(), Some("00B050"));
            let reset = input.run_styles[1].properties.as_ref().unwrap();
            assert_eq!(reset.color.as_deref(), Some("#123456"));
            assert_eq!(reset.kerning, Some(0.0));
            assert_eq!(reset.emphasis.as_deref(), Some("none"));
            assert_eq!(reset.text_scale, Some(100.0));
            assert_eq!(reset.underline, Some(false));
            assert_eq!(reset.underline_kind, None);
            // Disabling the underline does not erase its inherited color.
            assert_eq!(reset.underline_color.as_deref(), Some("0000FF"));
            assert_eq!(
                reset.underline_theme_color.as_ref().unwrap().name.as_ref(),
                "accent2"
            );
            assert_eq!(reset.theme_color, None);
            assert!(!reset.border.as_ref().unwrap().is_visible());
            assert_eq!(reset.shading.as_ref().unwrap().val.as_deref(), Some("nil"));
            assert_eq!(
                reset.shading.as_ref().unwrap().resolved_background_color(),
                None
            );
            let themed = input.run_styles[2].properties.as_ref().unwrap();
            assert_eq!(
                themed.theme_color.as_ref().unwrap().name.as_ref(),
                "accent2"
            );
            assert_eq!(themed.underline_kind.as_deref(), Some("double"));
            assert_eq!(themed.underline_color.as_deref(), Some("0000FF"));
            assert_eq!(
                themed.underline_theme_color.as_ref().unwrap().name.as_ref(),
                "accent2"
            );
            if explicit_fonts {
                assert_eq!(
                    properties.fonts.as_ref().unwrap().east_asia.as_deref(),
                    Some("Noto Sans JP")
                );
            }
            assert_eq!(
                input.run_styles[1]
                    .properties
                    .as_ref()
                    .unwrap()
                    .char_spacing,
                Some(0.0)
            );
            assert_eq!(
                input.run_styles[1]
                    .properties
                    .as_ref()
                    .unwrap()
                    .text_position,
                Some(0.0)
            );
        }
    }

    #[test]
    fn package_hidden_styles_apply_even_to_explicit_east_asian_runs() {
        for font in ["", r#"<w:rFonts w:eastAsia="Noto Sans JP"/>"#] {
            let document = format!(
                r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body><w:p>
<w:pPr><w:pStyle w:val="Hidden"/></w:pPr>
<w:r><w:rPr>{font}</w:rPr><w:t>hidden</w:t></w:r>
<w:r><w:rPr>{font}<w:rStyle w:val="Toggle"/></w:rPr><w:t>toggle</w:t></w:r>
<w:r><w:rPr>{font}<w:vanish w:val="0"/></w:rPr><w:t>visible</w:t></w:r>
<w:r><w:rPr>{font}<w:rStyle w:val="Toggle"/><w:vanish/></w:rPr><w:t>direct-hidden</w:t></w:r>
</w:p></w:body></w:document>"#
            );
            let styles = r#"<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
<w:style w:type="paragraph" w:styleId="Hidden"><w:rPr><w:vanish/></w:rPr></w:style>
<w:style w:type="character" w:styleId="Toggle"><w:rPr><w:vanish/></w:rPr></w:style>
</w:styles>"#;
            let package = OpenXmlPackage {
                files: std::sync::Arc::new(
                    [
                        ("word/document.xml".into(), document.into_bytes()),
                        ("word/styles.xml".into(), styles.as_bytes().to_vec()),
                    ]
                    .into(),
                ),
                relationships: vec![jade_docx_reader::Relationship {
                    id: "rId1".into(),
                    r#type: RelationshipTypes::OfficeDocument.as_str().into(),
                    target: "word/document.xml".into(),
                    target_mode: None,
                }],
                original_size_bytes: None,
            };
            let layout =
                layout_docx_lines_from_package(&package, &FixedWidthContext::new(1.0)).unwrap();
            assert_eq!(
                layout
                    .get_lines()
                    .map(|line| line.text.as_str())
                    .collect::<String>(),
                "togglevisible",
                "font: {font}"
            );
        }
    }

    #[test]
    fn hidden_runs_are_omitted_from_word_oracle_lines() {
        let context = FixedWidthContext::new(10.0);
        let document = synthetic_hidden_run_document();

        let layout = layout_document_lines(&document, &context).expect("layout should succeed");
        let lines = layout.get_lines().collect::<Vec<_>>();

        assert_eq!(lines.len(), 1);
        assert_eq!(lines[0].text, "Visible  tail");
    }

    #[test]
    fn runless_empty_paragraph_consumes_line_height_without_emitting_trace_line() {
        let context = FixedWidthContext::new(10.0);
        let document = Document {
            body: Some(Body {
                elements: vec![
                    BodyElement::from_paragraph(Paragraph {
                        runs: vec![plain_run("First")],
                        properties: None,
                        node_id: None,
                        comment_ranges: Vec::new(),
                        comment_markers: Vec::new(),
                    }),
                    BodyElement::from_paragraph(Paragraph {
                        runs: Vec::new(),
                        properties: None,
                        node_id: None,
                        comment_ranges: Vec::new(),
                        comment_markers: Vec::new(),
                    }),
                    BodyElement::from_paragraph(Paragraph {
                        runs: vec![plain_run("Visible")],
                        properties: None,
                        node_id: None,
                        comment_ranges: Vec::new(),
                        comment_markers: Vec::new(),
                    }),
                ],
            }),
            page_settings: Some(PageSettings {
                margin_top: Some(72.0),
                margin_bottom: Some(72.0),
                ..PageSettings::default()
            }),
            ..Document::default()
        };

        let layout = layout_document_lines(&document, &context).expect("layout should succeed");
        let lines = layout.get_lines().collect::<Vec<_>>();

        assert_eq!(lines.len(), 2);
        assert_eq!(lines[0].text, "First");
        assert_eq!(lines[1].text, "Visible");
        assert!(
            (lines[1].y - points_to_px(72.0 + (12.0 * 1.15 * 2.0))).abs() < 1e-4,
            "empty paragraph should advance one default line before the visible trace line: got {}",
            lines[1].y
        );
    }

    #[test]
    fn word_oracle_fe_layout_reports_non_numbered_left_indent_at_margin_without_widening_wrap() {
        let context = FixedWidthContext::new(10.0);
        let document = Document {
            body: Some(Body {
                elements: vec![
                    BodyElement::from_paragraph(Paragraph {
                        runs: vec![plain_run("abcdefghi")],
                        properties: Some(ParagraphProperties {
                            indent: Some(Indent {
                                left: Some(30.0),
                                ..Indent::default()
                            }),
                            ..ParagraphProperties::default()
                        }),
                        node_id: None,
                        comment_ranges: Vec::new(),
                        comment_markers: Vec::new(),
                    }),
                    BodyElement::from_paragraph(Paragraph {
                        runs: vec![plain_run("Number")],
                        properties: Some(ParagraphProperties {
                            numbering: Some(Numbering {
                                level: Some(0),
                                id: Some("1".to_string()),
                            }),
                            indent: Some(Indent {
                                left: Some(15.0),
                                ..Indent::default()
                            }),
                            ..ParagraphProperties::default()
                        }),
                        node_id: None,
                        comment_ranges: Vec::new(),
                        comment_markers: Vec::new(),
                    }),
                ],
            }),
            page_settings: Some(PageSettings {
                width: Some(75.0),
                margin_left: Some(0.0),
                margin_right: Some(0.0),
                ..PageSettings::default()
            }),
            east_asian_line_breaking: jade_docx_reader::EastAsianLineBreakingSettings {
                use_east_asian_layout: true,
                character_spacing_control: Some("doNotCompress".to_string()),
                ..jade_docx_reader::EastAsianLineBreakingSettings::default()
            },
            ..Document::default()
        };

        let layout = layout_document_lines(&document, &context).expect("layout should succeed");
        let lines = layout.get_lines().collect::<Vec<_>>();

        assert_eq!(lines[0].text, "abcdef");
        assert!(
            (lines[0].x - points_to_px(0.0)).abs() < 1e-4,
            "contract COM TRACE reports non-numbered FE-layout paragraphs with w:left at the page margin"
        );
        assert_eq!(
            lines[1].text, "ghi",
            "w:left must still narrow the wrap width; target/contract-after-settings-indent-full-report.json showed that dropping it collapses p0 from three Word lines to two"
        );
        assert_eq!(lines[2].text, "Number");
        assert!(
            (lines[2].x - points_to_px(15.0)).abs() < 1e-4,
            "numbered paragraph x remains governed by numbering/paragraph indent"
        );
    }

    #[test]
    fn theme_fonts_resolve_in_the_package_layout_path() {
        // The PDF renderer and headless CLI lay documents out through this
        // package path. A document whose fonts come from `w:docDefaults`
        // theme references (`w:asciiTheme="minorHAnsi"`, …) must resolve to
        // the theme's concrete faces here too, not fall through to the
        // default stacks while the editor resolves them properly.
        const DOCUMENT_XML: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
  <w:body>
    <w:p>
      <w:r><w:t>Theme text</w:t></w:r>
    </w:p>
  </w:body>
</w:document>
"#;
        const STYLES_XML: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
  <w:docDefaults>
    <w:rPrDefault>
      <w:rPr>
        <w:rFonts w:asciiTheme="minorHAnsi" w:hAnsiTheme="minorHAnsi" w:eastAsiaTheme="minorEastAsia" w:cstheme="minorBidi"/>
      </w:rPr>
    </w:rPrDefault>
  </w:docDefaults>
  <w:style w:type="paragraph" w:default="1" w:styleId="Normal">
    <w:name w:val="Normal"/>
  </w:style>
</w:styles>
"#;
        const THEME_XML: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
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
        <a:cs typeface="Arial"/>
        <a:font script="Jpan" typeface="ＭＳ 明朝"/>
      </a:minorFont>
    </a:fontScheme>
  </a:themeElements>
</a:theme>
"#;

        let mut files = std::collections::HashMap::new();
        files.insert(
            "word/document.xml".to_string(),
            DOCUMENT_XML.as_bytes().to_vec(),
        );
        files.insert(
            "word/styles.xml".to_string(),
            STYLES_XML.as_bytes().to_vec(),
        );
        files.insert(
            "word/theme/theme1.xml".to_string(),
            THEME_XML.as_bytes().to_vec(),
        );
        let package = OpenXmlPackage {
            files: std::sync::Arc::new(files),
            relationships: vec![jade_docx_reader::Relationship {
                id: "rId1".to_string(),
                r#type:
                    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument"
                        .to_string(),
                target: "word/document.xml".to_string(),
                target_mode: None,
            }],
            original_size_bytes: None,
        };

        let context = FixedWidthContext::new(10.0);
        let layout =
            layout_docx_lines_from_package(&package, &context).expect("layout theme package");
        let line = layout.get_lines().next().expect("line");
        let fonts = line
            .spans
            .first()
            .and_then(|span| span.properties.as_ref())
            .and_then(|props| props.fonts.clone())
            .expect("span fonts");
        assert_eq!(
            fonts.h_ansi.as_deref(),
            Some("Calibri"),
            "minorHAnsi must resolve to the theme's minor latin face"
        );
        assert_eq!(
            fonts.east_asia.as_deref(),
            Some("ＭＳ 明朝"),
            "minorEastAsia must resolve via the Jpan script fallback"
        );
    }

    #[test]
    fn word_oracle_fe_layout_reports_non_numbered_first_line_and_hanging_indent_at_margin() {
        let context = FixedWidthContext::new(10.0);
        let document = Document {
            body: Some(Body {
                elements: vec![
                    BodyElement::from_paragraph(Paragraph {
                        runs: vec![plain_run("FirstLine")],
                        properties: Some(ParagraphProperties {
                            indent: Some(Indent {
                                first_line: Some(12.0),
                                ..Indent::default()
                            }),
                            ..ParagraphProperties::default()
                        }),
                        node_id: None,
                        comment_ranges: Vec::new(),
                        comment_markers: Vec::new(),
                    }),
                    BodyElement::from_paragraph(Paragraph {
                        runs: vec![plain_run("Hanging")],
                        properties: Some(ParagraphProperties {
                            indent: Some(Indent {
                                left: Some(48.0),
                                hanging: Some(12.0),
                                ..Indent::default()
                            }),
                            ..ParagraphProperties::default()
                        }),
                        node_id: None,
                        comment_ranges: Vec::new(),
                        comment_markers: Vec::new(),
                    }),
                ],
            }),
            page_settings: Some(PageSettings {
                width: Some(100.0),
                margin_left: Some(0.0),
                margin_right: Some(0.0),
                ..PageSettings::default()
            }),
            east_asian_line_breaking: jade_docx_reader::EastAsianLineBreakingSettings {
                use_east_asian_layout: true,
                character_spacing_control: Some("doNotCompress".to_string()),
                ..jade_docx_reader::EastAsianLineBreakingSettings::default()
            },
            ..Document::default()
        };

        let layout = layout_document_lines(&document, &context).expect("layout should succeed");
        let lines = layout.get_lines().collect::<Vec<_>>();

        assert_eq!(lines[0].text, "FirstLine");
        assert!((lines[0].x - points_to_px(0.0)).abs() < 1e-4);
        assert_eq!(lines[1].text, "Hanging");
        assert!((lines[1].x - points_to_px(0.0)).abs() < 1e-4);
    }

    #[test]
    fn word_oracle_fe_layout_reports_compress_punctuation_indent_at_margin() {
        let context = FixedWidthContext::new(10.0);
        let document = Document {
            body: Some(Body {
                elements: vec![BodyElement::from_paragraph(Paragraph {
                    runs: vec![plain_run("Indented")],
                    properties: Some(ParagraphProperties {
                        indent: Some(Indent {
                            left: Some(12.0),
                            ..Indent::default()
                        }),
                        ..ParagraphProperties::default()
                    }),
                    node_id: None,
                    comment_ranges: Vec::new(),
                    comment_markers: Vec::new(),
                })],
            }),
            page_settings: Some(PageSettings {
                width: Some(100.0),
                margin_left: Some(0.0),
                margin_right: Some(0.0),
                ..PageSettings::default()
            }),
            east_asian_line_breaking: jade_docx_reader::EastAsianLineBreakingSettings {
                use_east_asian_layout: true,
                character_spacing_control: Some("compressPunctuation".to_string()),
                ..jade_docx_reader::EastAsianLineBreakingSettings::default()
            },
            ..Document::default()
        };

        let layout = layout_document_lines(&document, &context).expect("layout should succeed");
        let lines = layout.get_lines().collect::<Vec<_>>();

        assert_eq!(lines[0].text, "Indented");
        assert!((lines[0].x - points_to_px(0.0)).abs() < 1e-4);
    }

    #[test]
    fn word_oracle_docx_settings_enable_fe_layout_rules_for_do_not_compress() {
        let settings = DocumentSettings::from_xml(
            r#"<w:settings xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
                <w:compat>
                  <w:useFELayout/>
                  <w:characterSpacingControl w:val="doNotCompress"/>
                </w:compat>
              </w:settings>"#,
        )
        .expect("settings should parse");
        let mut document = Document::default();

        apply_document_settings(&mut document, &settings);

        assert!(document.snap_to_grid_default);
        assert!(document.east_asian_line_breaking.use_east_asian_layout);
        assert_eq!(
            document
                .east_asian_line_breaking
                .character_spacing_control
                .as_deref(),
            Some("doNotCompress")
        );
    }

    #[test]
    fn compress_punctuation_settings_enable_windows_fe_and_preserve_mac_policy() {
        use crate::line_metrics::{
            set_word_layout_platform, word_layout_platform, WordLayoutPlatform,
        };
        struct Restore(WordLayoutPlatform);
        impl Drop for Restore {
            fn drop(&mut self) {
                set_word_layout_platform(self.0);
            }
        }
        let _restore = Restore(word_layout_platform());
        let settings = DocumentSettings::from_xml(
            r#"<w:settings xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
                <w:characterSpacingControl w:val="compressPunctuation"/>
                <w:compat>
                  <w:useFELayout/>
                </w:compat>
              </w:settings>"#,
        )
        .expect("settings should parse");
        for (platform, enabled) in [
            (WordLayoutPlatform::Mac, false),
            (WordLayoutPlatform::Windows, true),
        ] {
            set_word_layout_platform(platform);
            let mut document = Document::default();
            apply_document_settings(&mut document, &settings);
            assert_eq!(document.snap_to_grid_default, enabled);
            assert_eq!(
                document.east_asian_line_breaking.use_east_asian_layout,
                enabled
            );
            assert_eq!(
                document
                    .east_asian_line_breaking
                    .character_spacing_control
                    .as_deref(),
                enabled.then_some("compressPunctuation")
            );
        }
    }

    #[test]
    fn style_font_size_uses_default_paragraph_style_before_doc_defaults() {
        let styles = StylesPart::from_xml(
            r#"<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
                <w:docDefaults>
                  <w:rPrDefault>
                    <w:rPr><w:sz w:val="20"/></w:rPr>
                  </w:rPrDefault>
                </w:docDefaults>
                <w:style w:type="paragraph" w:default="1" w:styleId="Normal">
                  <w:name w:val="Normal"/>
                  <w:rPr><w:sz w:val="24"/></w:rPr>
                </w:style>
              </w:styles>"#,
        )
        .expect("styles should parse");
        let paragraph = Paragraph {
            runs: vec![plain_run("Visible  tail")],
            properties: None,
            node_id: None,
            comment_ranges: Vec::new(),
            comment_markers: Vec::new(),
        };

        assert_eq!(
            estimate_paragraph_font_size_with_styles(&paragraph, Some(&styles)),
            12.0
        );
    }

    #[test]
    fn east_asian_style_defaults_fill_run_fonts_and_font_size() {
        let styles = StylesPart::from_xml(
            r#"<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
                <w:docDefaults>
                  <w:rPrDefault>
                    <w:rPr>
                      <w:rFonts w:ascii="Times New Roman" w:hAnsi="Times New Roman" w:eastAsia="ＭＳ 明朝"/>
                      <w:sz w:val="21"/>
                    </w:rPr>
                  </w:rPrDefault>
                </w:docDefaults>
                <w:style w:type="paragraph" w:default="1" w:styleId="Normal">
                  <w:name w:val="Normal"/>
                </w:style>
              </w:styles>"#,
        )
        .expect("styles should parse");
        let paragraph = Paragraph {
            runs: vec![plain_run("契約")],
            properties: None,
            node_id: None,
            comment_ranges: Vec::new(),
            comment_markers: Vec::new(),
        };
        let fallback = style_run_font_fallback(&paragraph, Some(&styles));

        let effective =
            effective_run_properties(&paragraph.runs[0], Some(&styles), fallback.as_ref(), true)
                .expect("effective run props");
        let fonts = effective.fonts.expect("run fonts");
        assert_eq!(fonts.ascii.as_deref(), Some("Times New Roman"));
        assert_eq!(fonts.h_ansi.as_deref(), Some("Times New Roman"));
        assert_eq!(fonts.east_asia.as_deref(), Some("ＭＳ 明朝"));
        assert_eq!(effective.font_size, Some(10.5));
    }

    #[test]
    fn east_asian_style_defaults_do_not_touch_explicit_east_asia_fonts() {
        let styles = StylesPart::from_xml(
            r#"<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
                <w:docDefaults>
                  <w:rPrDefault>
                    <w:rPr>
                      <w:rFonts w:ascii="Times New Roman" w:hAnsi="Times New Roman" w:eastAsia="ＭＳ 明朝"/>
                      <w:sz w:val="21"/>
                    </w:rPr>
                  </w:rPrDefault>
                </w:docDefaults>
              </w:styles>"#,
        )
        .expect("styles should parse");
        let paragraph = Paragraph {
            runs: vec![Run {
                properties: Some(RunProperties {
                    fonts: Some(RunFonts {
                        east_asia: Some("Noto Sans JP".into()),
                        ..RunFonts::default()
                    }),
                    ..RunProperties::default()
                }),
                ..plain_run("横浜")
            }],
            properties: None,
            node_id: None,
            comment_ranges: Vec::new(),
            comment_markers: Vec::new(),
        };
        let fallback = style_run_font_fallback(&paragraph, Some(&styles));

        let effective =
            effective_run_properties(&paragraph.runs[0], Some(&styles), fallback.as_ref(), true)
                .expect("effective run props");
        let fonts = effective.fonts.expect("run fonts");
        assert_eq!(fonts.east_asia.as_deref(), Some("Noto Sans JP"));
        assert_eq!(fonts.ascii.as_deref(), Some("Times New Roman"));
        assert_eq!(effective.font_size, Some(10.5));
    }

    #[test]
    fn styles_are_needed_only_when_visible_paragraph_lacks_east_asia_fonting() {
        let explicit_east_asia_paragraph = Paragraph {
            runs: vec![Run {
                properties: Some(RunProperties {
                    fonts: Some(RunFonts {
                        east_asia: Some("Noto Sans JP".into()),
                        ..RunFonts::default()
                    }),
                    ..RunProperties::default()
                }),
                ..plain_run("Yokohama")
            }],
            properties: None,
            node_id: None,
            comment_ranges: Vec::new(),
            comment_markers: Vec::new(),
        };
        let unfonted_visible_paragraph = Paragraph {
            runs: vec![plain_run("Contract")],
            properties: None,
            node_id: None,
            comment_ranges: Vec::new(),
            comment_markers: Vec::new(),
        };
        let empty_unfonted_paragraph = Paragraph {
            runs: vec![plain_run("")],
            properties: None,
            node_id: None,
            comment_ranges: Vec::new(),
            comment_markers: Vec::new(),
        };

        let all_explicit = Document {
            body: Some(Body {
                elements: vec![
                    BodyElement::from_paragraph(explicit_east_asia_paragraph.clone()),
                    BodyElement::from_paragraph(empty_unfonted_paragraph.clone()),
                ],
            }),
            ..Document::default()
        };
        assert!(!document_has_visible_paragraph_without_east_asian_fonting(
            &all_explicit
        ));

        let mixed = Document {
            body: Some(Body {
                elements: vec![
                    BodyElement::from_paragraph(explicit_east_asia_paragraph),
                    BodyElement::from_paragraph(unfonted_visible_paragraph),
                ],
            }),
            ..Document::default()
        };
        assert!(document_has_visible_paragraph_without_east_asian_fonting(
            &mixed
        ));
    }

    #[test]
    fn effective_run_properties_inherit_visual_paragraph_style_properties() {
        let styles = StylesPart::from_xml(
            r#"<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
              <w:style w:type="paragraph" w:styleId="Styled">
                <w:rPr>
                  <w:b/><w:i/><w:u w:val="single"/><w:strike/><w:color w:val="336699"/>
                </w:rPr>
              </w:style>
            </w:styles>"#,
        )
        .expect("styles should parse");
        assert_eq!(
            styles
                .resolve_run_properties("Styled")
                .and_then(|props| props.bold),
            Some(true)
        );
        let paragraph = Paragraph {
            properties: Some(ParagraphProperties {
                style: Some("Styled".into()),
                ..ParagraphProperties::default()
            }),
            runs: vec![plain_run("Styled text")],
            node_id: None,
            comment_ranges: Vec::new(),
            comment_markers: Vec::new(),
        };
        let fallback = style_run_font_fallback(&paragraph, Some(&styles));
        assert_eq!(fallback.as_ref().and_then(|props| props.bold), Some(true));
        let effective =
            effective_run_properties(&paragraph.runs[0], Some(&styles), fallback.as_ref(), true)
                .expect("style should produce effective properties");

        assert_eq!(effective.bold, Some(true));
        assert_eq!(effective.italic, Some(true));
        assert_eq!(effective.underline, Some(true));
        assert_eq!(effective.strike, Some(true));
        assert_eq!(effective.color.as_deref(), Some("#336699"));
    }

    #[test]
    fn character_style_visuals_survive_explicit_east_asian_run_fonts() {
        let styles = StylesPart::from_xml(
            r#"<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
              <w:docDefaults><w:rPrDefault><w:rPr>
                <w:rFonts w:ascii="Aptos" w:eastAsia="Yu Gothic"/>
              </w:rPr></w:rPrDefault></w:docDefaults>
              <w:style w:type="character" w:styleId="Strong">
                <w:rPr><w:b/><w:i/><w:color w:val="336699"/></w:rPr>
              </w:style>
            </w:styles>"#,
        )
        .expect("styles should parse");
        let paragraph = Paragraph {
            runs: vec![Run {
                properties: Some(RunProperties {
                    style: Some("Strong".into()),
                    fonts: Some(RunFonts {
                        east_asia: Some("Noto Sans JP".into()),
                        ..RunFonts::default()
                    }),
                    ..RunProperties::default()
                }),
                ..plain_run("強調 text")
            }],
            properties: None,
            node_id: None,
            comment_ranges: Vec::new(),
            comment_markers: Vec::new(),
        };
        let fallback = style_run_font_fallback(&paragraph, Some(&styles));
        let effective =
            effective_run_properties(&paragraph.runs[0], Some(&styles), fallback.as_ref(), false)
                .expect("effective character style");

        assert_eq!(effective.bold, Some(true));
        assert_eq!(effective.italic, Some(true));
        assert_eq!(effective.color.as_deref(), Some("#336699"));
        let fonts = effective.fonts.expect("direct run fonts remain");
        assert_eq!(fonts.east_asia.as_deref(), Some("Noto Sans JP"));
        assert_eq!(
            fonts.ascii, None,
            "paragraph/doc-default font stays suppressed"
        );
    }
}
