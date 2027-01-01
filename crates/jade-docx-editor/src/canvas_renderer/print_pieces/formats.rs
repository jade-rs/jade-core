//! Formatting pages used for Windows printing.
//!
//! Only direct properties occupy space in the records. A character
//! page holds a 4-byte offset and a 1-byte index for each span. Paragraph
//! descriptors need 13 bytes in addition to the offset. The payload is shared
//! by all records of the same format on a page.
use super::{Document, PrintPieces, RunProperties, TextPage, TEXT_PAGE};
use crate::document::{BorderEdge, Shading, TableCellMargins};
use crate::document::{
    FontHint, Indent, Numbering, ParagraphProperties, Run, RunFitText, SectionProperties, Spacing,
    TabStop, Table, TableLayoutMode, TableRow,
};
use crate::docx_xml::XmlNode;
use crate::numbering::NumberingPart;
use crate::styles::StylesPart;

// Measured by moving the second run one UTF-16 unit at a time and by
// repeating/distinctly formatting paragraphs on either side of an overflow.
// Even an empty w:hdrShapeDefaults causes Word to initialize the stories.
const HEADER_TEXT: usize = 16;
const HEADER_MARKS: usize = 12;
const PARAGRAPH_ENTRY: usize = 17;
const CHARACTER_ENTRY: usize = 5;
const HEADER_PARAGRAPHS: usize = HEADER_MARKS * PARAGRAPH_ENTRY;
const HEADER_CHARACTERS: usize = 57;

// Varying the number of distinct line spacings in a cell separates the
// shared row payload from the extra bytes per distinct cell format.
const CELL_PROPERTIES: usize = 18;
const PLAIN_CELL: usize = CELL_PROPERTIES + 4;

// Identical row ends on a formatting page share a paragraph payload.
// Compare their formatting, independently of the text inside the cells.
// The text and the cell marks get their own records.
struct RowFormat<'a> {
    table: &'a Table,
    row: &'a TableRow,
}

fn cell_styles_match(a: &crate::document::StyleMap, b: &crate::document::StyleMap) -> bool {
    // The reader represents an explicit clear fill as a transparent
    // background. It shares the row record of an unshaded cell.
    let printed = |&(key, value): &(&String, &String)| {
        key != "background-color" || !matches!(value.as_str(), "auto" | "transparent")
    };
    a == b || a.iter().filter(printed).eq(b.iter().filter(printed))
}

impl PartialEq for RowFormat<'_> {
    fn eq(&self, other: &Self) -> bool {
        let (a, b) = (self.table, other.table);
        let (left, right) = (self.row, other.row);
        (std::ptr::eq(a, b)
            || a.style_name == b.style_name
                && a.style == b.style
                && a.borders == b.borders
                && a.look == b.look
                && a.cell_margins == b.cell_margins
                && a.table_layout == b.table_layout)
            && left.height == right.height
            && left.height_rule == right.height_rule
            && left.style == right.style
            && left.is_header == right.is_header
            && left.cant_split == right.cant_split
            && left.cells.len() == right.cells.len()
            && left.cells.iter().zip(&right.cells).all(|(a, b)| {
                a.span.unwrap_or(1) == b.span.unwrap_or(1)
                    && a.vertical_merge == b.vertical_merge
                    && a.vertical_align == b.vertical_align
                    && cell_styles_match(&a.style, &b.style)
                    && a.margins == b.margins
                    && a.text_direction == b.text_direction
            })
    }
}
// Word stores one modifier per distinct cell margin which differs from
// the table style. A zero is significant when it clears a style margin.
fn styled_padding(m: &TableCellMargins, bidi: bool, base: Option<&TableCellMargins>) -> usize {
    let edges = |m: &TableCellMargins| {
        [
            m.top,
            m.physical_left(bidi),
            m.bottom,
            m.physical_right(bidi),
        ]
    };
    let sides = edges(m);
    if sides.contains(&None) {
        return 10;
    }
    let inherited = base.map(edges).unwrap_or_default();
    let mut changed = [None; 4];
    let mut count = 0;
    for (value, prev) in sides.into_iter().zip(inherited) {
        if value != prev && !changed[..count].contains(&value) {
            changed[count] = value;
            count += 1;
        }
    }
    let horizontal = sides[1] != Some(0.) || sides[3] != Some(0.);
    9 * count + 4 * usize::from(horizontal)
}

// The default table style stores an override of its horizontal pair
// once. Repeating the style's own margins is equivalent to omitting them.
fn default_padding(m: &TableCellMargins, bidi: bool, base: Option<&TableCellMargins>) -> usize {
    if let (Some(left), Some(right)) = (m.physical_left(bidi), m.physical_right(bidi)) {
        if (m.top.is_none() || m.top == base.and_then(|b| b.top))
            && (m.bottom.is_none() || m.bottom == base.and_then(|b| b.bottom))
        {
            if base.is_some_and(|b| {
                b.physical_left(bidi) == Some(left) && b.physical_right(bidi) == Some(right)
            }) {
                return 1;
            }
            return if left == 0.0 && right == 0.0 { 6 } else { 10 };
        }
    }
    styled_padding(m, bidi, base)
}

// Table defaults apply to every row. Resolve them once even for large grids.
struct RowDefaults<'a> {
    table: &'a Table,
    styled: bool,
    default_style: bool,
    base: usize,
    edge_bytes: usize,
}
impl<'a> RowDefaults<'a> {
    fn new(table: &'a Table, implicit_style: bool, styles: Option<&StylesPart>) -> Self {
        let styled = implicit_style || table.style_name.is_some();
        let default_style = implicit_style
            || table
                .style_name
                .as_deref()
                .is_some_and(|id| styles.and_then(StylesPart::default_table_style_id) == Some(id));
        // Directly formatted tables also carry the default border and
        // margin fields. A named style supplies those defaults instead.
        let mut bytes: usize = match table.style_name.as_deref() {
            // The default table style has the same record whether it is
            // implicit or named. An all-clear look omits its style switches.
            _ if default_style => 52 + 6 * usize::from(table.look.effective_mask() != 0),
            None => 86,
            Some("TableNormal") => 58,
            Some(_) => 50,
        };
        // A sweep over 17 prefix sizes separates the preferred width
        // from the layout flag. An explicit auto width shares the record
        // size of a percentage or absolute width.
        let preferred =
            table.style.contains_key("width") || table.style.contains_key("table-width-type");
        if !preferred {
            bytes -= 4;
        }
        let rules = table.borders.is_some();
        let fixed = matches!(table.table_layout, Some(TableLayoutMode::Fixed));
        if !fixed {
            bytes += if preferred && (!default_style || !rules) {
                4
            } else {
                2
            };
        }
        let left = table.style.get("margin-left");
        let zero_indent = matches!(left.map(String::as_str), Some("0.00pt" | "0pt"));
        let indent = left.is_some() && !(default_style && zero_indent);
        if styled && indent {
            // The default style stores only the direct indent. Its fixed,
            // borderless width descriptor has an extra flag before padding.
            bytes += if default_style {
                4 + usize::from(preferred && fixed && !rules)
            } else {
                9
            };
        } else if !styled && zero_indent {
            // An explicit zero cancels the default direct indent.
            bytes -= 4;
        }
        if rules {
            bytes += if styled && !default_style { 56 } else { 52 };
        }
        if let Some(m) = &table.cell_margins {
            if styled {
                let base = table
                    .style_name
                    .as_deref()
                    .or_else(|| styles?.default_table_style_id())
                    .and_then(|s| styles?.resolve_table_cell_margins(s));
                // Replace the empty margin flag in the row defaults.
                bytes = bytes - 1
                    + if default_style {
                        default_padding(m, table.bidi_visual, base.as_ref())
                    } else {
                        styled_padding(m, table.bidi_visual, base.as_ref())
                    };
            } else {
                let nonzero = [m.left, m.right, m.start, m.end, m.top, m.bottom]
                    .into_iter()
                    .flatten()
                    .any(|v| v != 0.0);
                bytes -= if nonzero {
                    10
                } else if indent {
                    14
                } else {
                    16
                };
            }
        }
        let edge_bytes = if !styled && table.cell_margins.is_some() && !rules {
            18
        } else if !styled {
            14
        } else if rules {
            12
        } else if indent {
            14
        } else {
            18
        };
        Self {
            table,
            styled,
            default_style,
            base: bytes,
            edge_bytes,
        }
    }
    fn bytes(&self, row: &TableRow) -> usize {
        let mut bytes = self.base;
        let styled = self.styled;
        if row.height.is_some() {
            bytes += 4;
        }

        // Adjacent cells using the same edge settings share one range.
        let mut has_edges = false;
        let mut shaded = 0;
        // The row record already includes one preferred-width range.
        // Every transition to another width starts a new range, even
        // when a non-adjacent cell had that same width.
        let mut previous_width = None;
        let mut previous_alignment = "top";
        let mut has_merge = false;
        for cell in &row.cells {
            let width = cell.style.get("width");
            if previous_width.is_some_and(|previous| previous != width) {
                bytes += 14;
            }
            previous_width = Some(width);
            if cell.vertical_merge.is_some() {
                // In a styled row the merge data has a single prefix followed
                // by one entry per cell. Padding is applied to the whole row.
                bytes += if styled && has_merge { 5 } else { 8 };
                has_merge = true;
            }
            // Word describes vertical alignment as a contiguous column range.
            // A top-aligned cell ends a range without starting a new record.
            let alignment = cell.vertical_align.as_deref().unwrap_or("top");
            if alignment != "top" && alignment != previous_alignment {
                bytes += 6;
            }
            previous_alignment = alignment;
            if !has_edges {
                has_edges = [
                    "border-top-style",
                    "border-left-style",
                    "border-right-style",
                    "border-bottom-style",
                ]
                .iter()
                .any(|k| cell.style.contains_key(*k));
            }
            if cell
                .style
                .get("background-color")
                .is_some_and(|v| v != "transparent" && v != "auto")
            {
                shaded += 1;
            }
        }
        if has_edges {
            bytes += self.edge_bytes;
        }
        if shaded > 0 {
            bytes += shaded * 24 + if self.default_style { 4 } else { 6 };
        }
        bytes.next_multiple_of(2)
    }
}

// Special records are interned alongside the corresponding text formats.
// A second drawing has its own descriptor but reuses the payload.
#[derive(PartialEq)]
enum Record<'a, T> {
    Properties(T),
    Drawing(T),
    NoteReference(T),
    Counter(T),
    AnchorField,
    ExternalField,
    HeaderDefaults,
    EmptyCell,
    Cell(T),
    EndRow(RowFormat<'a>),
}

struct Formats<'a, T, const STRIDE: usize, const CAPACITY: usize> {
    left: usize,
    entries: Vec<Record<'a, T>>,
    has_payload: bool,
}

type Paragraphs<'a> = Formats<'a, ParagraphFormat<'a>, PARAGRAPH_ENTRY, 506>;
type Characters<'a> = Formats<'a, CharacterFormat<'a>, CHARACTER_ENTRY, 508>;

impl<'a, T: PartialEq, const STRIDE: usize, const CAPACITY: usize>
    Formats<'a, T, STRIDE, CAPACITY>
{
    fn new(used: usize) -> Self {
        Self {
            left: CAPACITY - used,
            entries: Vec::new(),
            has_payload: used != 0,
        }
    }

    // True on the record that allocates a new formatting page. The first
    // nonempty character payload also aligns the end of its page.
    fn push(&mut self, value: T, bytes: usize, align: bool) -> bool {
        self.push_record(Record::Properties(value), bytes, align)
    }

    fn push_record(&mut self, value: Record<'a, T>, bytes: usize, align: bool) -> bool {
        let new = bytes > 0 && !self.entries.contains(&value);
        let full = self.left < STRIDE + if new { bytes } else { 0 };
        if full {
            self.entries.clear();
            self.left = CAPACITY;
            self.has_payload = false;
        }
        self.left -= STRIDE;
        if (full || new) && bytes > 0 {
            let padding = usize::from(align && !self.has_payload) * 2;
            self.left = self.left.saturating_sub(bytes + padding);
            self.entries.push(value);
            self.has_payload = true;
        }
        full
    }
}

/// Paragraph identities, editing sessions and the mark's run properties
/// are not part of the paragraph payload.
/// Paragraph-format records only store spacing that differs from the
/// style. In particular a zero may reset a nonzero before/after value.
fn spacing_modifiers(direct: &Spacing, inherited: Option<&Spacing>) -> usize {
    let line = direct.line.is_some_and(|line| {
        let rule = direct.line_rule.as_deref().unwrap_or("auto");
        if let Some(base) = inherited.filter(|s| s.line.is_some()) {
            base.line != Some(line) || base.line_rule.as_deref().unwrap_or("auto") != rule
        } else {
            // The reader represents 240 twips of automatic spacing as 1.
            // An explicit automatic 240 is also a no-op after the header
            // stories. Only a different inherited value needs a reset.
            line != 1.0 || rule != "auto"
        }
    });
    let delta = |value: Option<f32>, base: Option<f32>| {
        usize::from(value.is_some_and(|v| v != base.unwrap_or_default()))
    };
    usize::from(line) * 6
        + 4 * (delta(direct.before, inherited.and_then(|v| v.before))
            + delta(direct.after, inherited.and_then(|v| v.after))
            + delta(direct.before_lines, inherited.and_then(|v| v.before_lines))
            + delta(direct.after_lines, inherited.and_then(|v| v.after_lines)))
}

fn inherited_spacing(
    style: Option<&ParagraphProperties>,
    fallback: Option<&Spacing>,
) -> Option<Spacing> {
    let Some(mut space) = style.and_then(|p| p.spacing.clone()) else {
        return fallback.cloned();
    };
    if let Some(base) = fallback {
        space.inherit_spacing_sides_from(base);
        if space.line.is_none() {
            space.line = base.line;
            space.line_rule.clone_from(&base.line_rule);
        }
    }
    Some(space)
}

#[derive(PartialEq)]
struct ParagraphFormat<'a> {
    style: Option<&'a str>,
    alignment: Option<&'a str>,
    spacing: Option<&'a Spacing>,
    indent: Option<&'a Indent>,
    numbering: Option<&'a Numbering>,
    tabs: &'a [TabStop],
    adjust_right_indent: bool,
    text_alignment: Option<&'a str>,
    snap_to_grid: bool,
    widow_control: bool,
    contextual_spacing: bool,
    outline_level: Option<u8>,
    switches: [bool; 8],
}

impl<'a> ParagraphFormat<'a> {
    fn new(p: &'a ParagraphProperties) -> Self {
        let east = p.east_asian_settings.as_ref();
        Self {
            style: p.style.as_deref(),
            alignment: p.alignment.as_deref(),
            spacing: p.spacing.as_ref(),
            indent: p.indent.as_ref(),
            numbering: p.numbering.as_ref(),
            tabs: &p.tabs,
            adjust_right_indent: p.adjust_right_indent.unwrap_or(true),
            text_alignment: p.text_alignment.as_deref().filter(|&v| v != "auto"),
            snap_to_grid: p.snap_to_grid.unwrap_or(true),
            widow_control: p.widow_control.unwrap_or(true),
            contextual_spacing: p.contextual_spacing.unwrap_or(false),
            outline_level: p.outline_level.filter(|&v| v < 9),
            switches: [
                east.and_then(|e| e.auto_space_de) == Some(false),
                east.and_then(|e| e.auto_space_dn) == Some(false),
                east.and_then(|e| e.kinsoku) == Some(false),
                east.and_then(|e| e.word_wrap) == Some(false),
                east.and_then(|e| e.overflow_punctuation) == Some(false),
                p.keep_next == Some(true),
                p.keep_lines == Some(true),
                p.page_break_before == Some(true),
            ],
        }
    }

    // Word compares direct indents with the active list level. In the
    // 5-level probe, omitting the indent and restating it (left or start)
    // give identical boundaries. Each changed twip value costs eight bytes.
    fn list_indent(
        &self,
        part: Option<&NumberingPart>,
        inherited: Option<&Indent>,
    ) -> Option<Indent> {
        self.indent?;
        let list = self.numbering?;
        let level = part?.get_level_info(list.list_id()?, list.level.unwrap_or(0))?;
        let numbering = level.indent.as_ref()?;
        let props = level
            .paragraph_props
            .as_ref()
            .and_then(|p| p.indent.as_ref());
        let right = props
            .and_then(|v| v.right.or(v.end))
            .or_else(|| inherited.and_then(|v| v.right.or(v.end)));
        Some(Indent {
            left: numbering.left,
            start: numbering.left,
            hanging: numbering.hanging,
            first_line: numbering.first_line,
            right,
            end: right,
            ..Default::default()
        })
    }

    fn bytes(&self, alignment: &str, header: bool) -> usize {
        self.bytes_against(alignment, header, None, None)
    }

    fn bytes_against(
        &self,
        alignment: &str,
        header: bool,
        inherited: Option<&Spacing>,
        base_indent: Option<&Indent>,
    ) -> usize {
        let mut size = 3; // style and length
        if self.alignment.is_some_and(|v| {
            // Style definitions keep the XML names. A direct
            // paragraph alignment is normalized by the reader.
            let inherited = match alignment {
                "both" => "justify",
                "start" => "left",
                "end" => "right",
                other => other,
            };
            v != inherited && (header || v != "start")
        }) {
            size += 6;
        }
        if let Some(spacing) = self.spacing {
            size += spacing_modifiers(spacing, inherited);
        }
        if let Some(i) = self.indent {
            // When an indent source cannot be resolved, keep direct zeros.
            let unknown =
                (self.numbering.is_some() || self.style.is_some()) && base_indent.is_none();
            let zero = Indent::default();
            let b = base_indent.unwrap_or(&zero);
            let twips = |value: Option<f32>, base: Option<f32>| {
                usize::from(value.is_some_and(|v| unknown || v != base.unwrap_or_default()))
            };
            let chars = |value: Option<i32>, base: Option<i32>| {
                usize::from(value.is_some_and(|v| unknown || v != base.unwrap_or_default()))
            };
            // A hanging indent and a first-line indent are opposite
            // directions of the same offset. An explicit zero can cancel
            // a nonzero offset inherited from a list level or style.
            size += 8
                * (twips(i.left, b.left)
                    + twips(i.right, b.right)
                    + twips(i.start, b.start)
                    + twips(i.end, b.end)
                    + twips(i.first_line, b.first_line.or_else(|| b.hanging.map(|v| -v)))
                    + twips(i.hanging, b.hanging.or_else(|| b.first_line.map(|v| -v))));
            size += 4
                * (chars(i.left_chars, b.left_chars)
                    + chars(i.right_chars, b.right_chars)
                    + chars(i.start_chars, b.start_chars)
                    + chars(i.end_chars, b.end_chars)
                    + chars(
                        i.first_line_chars,
                        b.first_line_chars
                            .or_else(|| b.hanging_chars.map(i32::saturating_neg)),
                    )
                    + chars(
                        i.hanging_chars,
                        b.hanging_chars
                            .or_else(|| b.first_line_chars.map(i32::saturating_neg)),
                    ));
        }
        if !self.tabs.is_empty() {
            size += 5 + self
                .tabs
                .iter()
                .map(|t| {
                    if t.kind.as_deref() == Some("clear") {
                        2
                    } else {
                        3
                    }
                })
                .sum::<usize>();
        }
        size += usize::from(self.numbering.is_some()) * 7;
        size += usize::from(self.text_alignment.is_some()) * 4;
        size += [
            !self.adjust_right_indent,
            !self.snap_to_grid,
            !self.widow_control,
            self.contextual_spacing,
            self.outline_level.is_some(),
        ]
        .into_iter()
        .filter(|&set| set)
        .count()
            * 3;
        if !header {
            size += self.switches.iter().filter(|&&v| v).count() * 3;
        }
        // The default paragraph has no property payload. The descriptor
        // still takes one slot, even after the header stories have used
        // their own spacing record.
        if size == 3 && self.style.is_none() {
            return 0;
        }
        size.next_multiple_of(2)
    }
}

#[derive(Clone, Copy, PartialEq)]
struct CharacterFormat<'a> {
    mark: bool,
    style: Option<&'a str>,
    fonts: [Option<&'a str>; 4],
    hint: Option<&'a FontHint>,
    sizes: [Option<f32>; 6],
    toggles: [Option<bool>; 14],
    underline: Option<&'a str>,
    underline_color: Option<&'a str>,
    no_proof: Option<bool>,
    shading: Option<&'a Shading>,
    baseline: Option<&'a str>,
    emphasis: Option<&'a str>,
    language: [Option<&'a str>; 2],
    color: Option<&'a str>,
    highlight: Option<&'a str>,
    border: Option<&'a BorderEdge>,
    fit: Option<&'a RunFitText>,
}

fn fonts(p: &RunProperties) -> [Option<&str>; 4] {
    let direct = &p.direct_font_properties;
    let slots = if direct.known {
        &direct.fonts
    } else {
        &p.fonts
    };
    // A theme reference overrides the literal face in the same slot.
    slots.as_ref().map_or([None; 4], |f| {
        [
            f.ascii_theme.as_deref().or(f.ascii.as_deref()),
            f.h_ansi_theme.as_deref().or(f.h_ansi.as_deref()),
            f.east_asia_theme.as_deref().or(f.east_asia.as_deref()),
            f.complex_theme.as_deref().or(f.complex.as_deref()),
        ]
    })
}

impl<'a> CharacterFormat<'a> {
    fn text(r: &'a RunProperties) -> Self {
        let direct = &r.direct_font_properties;
        // These flags do not change print visibility. The editor preserves
        // them in the original rPr and updates that copy on format changes.
        let (mut no_proof, mut web_hidden) = (None, None);
        for node in &r.preserved_rpr.0 {
            let XmlNode::Element(e) = node else { continue };
            let flag = match e.name.as_str() {
                "w:noProof" => &mut no_proof,
                "w:webHidden" => &mut web_hidden,
                _ => continue,
            };
            *flag =
                Some(!e.attributes.iter().any(|a| {
                    a.name == "w:val" && matches!(a.value.as_str(), "0" | "false" | "off")
                }));
        }
        let (slots, size, complex, kerning, scale) = if direct.known {
            (
                &direct.fonts,
                direct.font_size,
                direct.font_size_complex,
                direct.kerning,
                direct.text_scale,
            )
        } else {
            (
                &r.fonts,
                r.font_size,
                r.font_size_complex,
                r.kerning,
                r.text_scale,
            )
        };
        Self {
            mark: false,
            style: r.style.as_deref(),
            fonts: fonts(r),
            hint: slots.as_ref().and_then(|f| f.hint.as_ref()),
            sizes: [
                size,
                complex,
                kerning,
                r.char_spacing,
                scale,
                r.text_position,
            ],
            toggles: [
                r.bold,
                r.italic,
                r.strike,
                r.caps,
                r.small_caps,
                r.rtl,
                r.bold_complex,
                r.italic_complex,
                r.vanish,
                r.outline,
                r.shadow,
                r.double_strike,
                // Grid snapping defaults to on. Store its negation to
                // compare it with the other off-by-default properties.
                r.snap_to_grid.map(|snap| !snap),
                web_hidden,
            ],
            underline: r.underline.map(|on| {
                if on {
                    r.underline_kind.as_deref().unwrap_or("single")
                } else {
                    "none"
                }
            }),
            underline_color: r.underline_color.as_deref(),
            no_proof,
            shading: r.shading.as_ref(),
            baseline: r.baseline.as_deref(),
            emphasis: r.emphasis.as_deref(),
            language: [
                if !direct.known || direct.language {
                    r.language.as_deref()
                } else {
                    None
                },
                if !direct.known || direct.east_asia_language {
                    r.east_asia_language.as_deref()
                } else {
                    None
                },
            ],
            color: r.color.as_deref(),
            highlight: r.highlight.as_deref(),
            border: r.border.as_ref(),
            fit: r.fit_text.as_ref(),
        }
    }

    // Word stores a direct text run as written. The paragraph mark instead
    // records differences from the style in force at the paragraph break.
    fn mark(r: &'a RunProperties, base: &RunProperties) -> Self {
        let mut m = Self::text(r);
        m.mark = true;
        m.hint = None;
        m.fit = None;
        // A direct w:bdr separates adjacent text records even for "none".
        // A mark with a zero-width automatic "none" border matches the default.
        if m.border == base.border.as_ref()
            || base.border.is_none()
                && m.border.is_some_and(|edge| {
                    edge.val.as_deref() == Some("none")
                        && edge.size_eighths.unwrap_or(0) == 0
                        && edge.space.unwrap_or(0) == 0
                        && matches!(edge.color.as_deref(), None | Some("auto" | "#auto"))
                        && edge.theme_color.is_none()
                })
        {
            m.border = None;
        }
        for (slot, inherited) in m.fonts.iter_mut().zip(fonts(base)) {
            if *slot == inherited {
                *slot = None;
            }
        }
        m.omit_default_languages(base);
        let mut defaults = CharacterFormat::text(base);
        if m.no_proof == Some(defaults.no_proof.unwrap_or(false)) {
            m.no_proof = None;
        }
        if m.shading == defaults.shading
            || defaults.shading.is_none()
                && m.shading.is_some_and(|s| {
                    matches!(s.val.as_deref(), None | Some("clear"))
                        && s.fill.is_none()
                        && s.color.is_none()
                        && s.theme_fill.is_none()
                        && s.theme_color.is_none()
                })
        {
            m.shading = None;
        }
        defaults.sizes[1].get_or_insert(12.0);
        // w:w is stored as an integer percentage of normal character width.
        defaults.sizes[4].get_or_insert(100.0);
        // A text run can explicitly reset a property. A paragraph mark
        // only needs a modifier if its value differs from the style.
        if m.baseline == defaults.baseline.or(Some("baseline")) {
            m.baseline = None;
        }
        if m.emphasis == defaults.emphasis.or(Some("none")) {
            m.emphasis = None;
        }
        for (size, inherited) in m.sizes.iter_mut().zip(defaults.sizes) {
            if *size == Some(inherited.unwrap_or(0.0)) {
                *size = None;
            }
        }
        for (value, inherited) in m.toggles.iter_mut().zip(defaults.toggles) {
            if *value == Some(inherited.unwrap_or(false)) {
                *value = None;
            }
        }
        let automatic = |color: Option<&str>| matches!(color, None | Some("auto" | "#auto"));
        if m.underline == defaults.underline.or(Some("none")) {
            m.underline = None;
        }
        if m.underline_color == defaults.underline_color
            || automatic(m.underline_color) && automatic(defaults.underline_color)
        {
            m.underline_color = None;
        }
        if m.style.is_none()
            && (m.color == defaults.color || automatic(m.color) && automatic(defaults.color))
        {
            m.color = None;
        }
        m
    }

    // Word omits a language entry when the paragraph mark repeats the
    // default for that script. Text runs still encode both explicit entries.
    fn omit_default_languages(&mut self, base: &RunProperties) {
        for (value, inherited) in self
            .language
            .iter_mut()
            .zip([base.language.as_deref(), base.east_asia_language.as_deref()])
        {
            if *value == inherited {
                *value = None;
            }
        }
    }

    fn raw_bytes(&self) -> usize {
        let mut size = usize::from(self.mark) * 6;
        size += self.fonts.iter().flatten().count() * 4;
        size += usize::from(self.hint.is_some()) * 3;
        size += self.sizes.iter().flatten().count() * 4;
        size += self.toggles.iter().flatten().count() * 3;
        size += usize::from(self.underline.is_some()) * 3;
        size += usize::from(self.underline_color.is_some()) * 6;
        let languages = self.language.iter().flatten().count();
        if self.no_proof.is_some() {
            // Proofing on a paragraph mark also records each language
            // that is not already represented by an explicit override.
            size += 3;
            if self.mark {
                size += 4 * (self.language.len() - languages);
            }
        }
        size += usize::from(self.shading.is_some()) * if self.mark { 16 } else { 13 };
        size += usize::from(self.baseline.is_some()) * 3;
        size += usize::from(self.emphasis.is_some()) * 3;
        size += languages * if self.mark { 8 } else { 4 };
        size += usize::from(self.style.is_some()) * 4;
        size += usize::from(self.color.is_some()) * 9;
        size += usize::from(self.highlight.is_some()) * 3;
        // In Windows Word's paired-run probes a border adds eleven bytes
        // for text and another six on a non-default paragraph mark.
        size += usize::from(self.border.is_some()) * if self.mark { 17 } else { 11 };
        size + usize::from(self.fit.is_some()) * 11
    }
}

struct TableDefaults {
    runs: RunProperties,
    alignment: Option<String>,
}

struct StoryPages<'a> {
    styles: Option<&'a StylesPart>,
    table_defaults: &'a std::cell::OnceCell<Option<Box<TableDefaults>>>,
    text: TextPage,
    paragraphs: Paragraphs<'a>,
    characters: Characters<'a>,
    empty: &'a ParagraphProperties,
    plain: &'a RunProperties,
    defaults: Option<&'a RunProperties>,
}

impl<'a> StoryPages<'a> {
    // Word uses the default paragraph format in cells of implicitly
    // styled tables. Resolve it only when this story encounters one.
    fn implicit_table_defaults(&self, table: &Table) -> Option<&'a TableDefaults> {
        if table.style_name.is_some() {
            return None;
        }
        self.table_defaults
            .get_or_init(|| {
                let s = self.styles?;
                s.default_table_style_id()?;
                let paragraph = s.default_paragraph_style_id();
                Some(Box::new(TableDefaults {
                    runs: s
                        .resolve_effective_run_properties(paragraph, None)
                        .unwrap_or_default(),
                    alignment: paragraph
                        .and_then(|id| s.resolve_paragraph_properties(id))
                        .and_then(|p| p.alignment)
                        .map(|v| v.to_string()),
                }))
            })
            .as_deref()
    }

    fn append_group(&mut self, group: &'a crate::document::RunShapeGroup) -> Option<()> {
        // A grouped drawing reserves its object character first. Both
        // boundary marks for a child precede the child's text. Only the
        // ordinary paragraph marks follow the runs within the child.
        let bare = CharacterFormat::mark(self.plain, self.plain);
        let mut previous = None;
        for child in &group.children {
            let blocks = &child.blocks.0;
            let Some(last) = blocks.last() else {
                if !child.text.is_empty() {
                    return None;
                }
                continue;
            };
            self.story_mark();
            self.text.pending |= self.characters.record(bare);
            self.story_mark();
            self.append_story_content(blocks, previous, None)?;
            previous = ends_with_plain_text(last).then_some(bare);
        }
        for nested in &group.groups {
            self.append_group(nested)?;
        }
        Some(())
    }

    // A text box contributes a story to the same stream as the drawing
    // anchor. There are two extra paragraph marks, with a single plain
    // character record. The paragraphs inside use ordinary run records.
    fn append_story(&mut self, blocks: &'a [crate::document::BodyElement]) -> Option<()> {
        if blocks.is_empty() {
            return Some(());
        }
        self.story_mark();
        self.text.pending |= self
            .characters
            .record(CharacterFormat::mark(self.plain, self.plain));
        self.append_story_content(blocks, None, None)?;
        self.story_mark();
        Some(())
    }

    fn story_mark(&mut self) {
        self.text.pending |= self
            .paragraphs
            .push(ParagraphFormat::new(self.empty), 0, false);
        self.text.append(1);
    }

    fn append_story_content(
        &mut self,
        blocks: &'a [crate::document::BodyElement],
        mut previous: Option<CharacterFormat<'a>>,
        spacing: Option<&Spacing>,
    ) -> Option<()> {
        let plain = self.plain;
        for block in blocks {
            if let Some(table) = block.as_table() {
                self.cell_grid(table, &mut previous, spacing)?;
                continue;
            }
            let p = block.as_paragraph()?;
            let pr = p.properties.as_ref().unwrap_or(self.empty);
            if pr.section.is_some() || pr.frame.is_some() || pr.mark_revision.is_some() {
                return None;
            }
            let para = ParagraphFormat::new(pr);
            let size = para.bytes_against("left", false, spacing, None);
            self.text.pending |= self.paragraphs.push(para, size, false);
            let mark =
                CharacterFormat::mark(pr.mark_run_properties.as_ref().unwrap_or(plain), plain);
            let mark_page = previous != Some(mark) && self.characters.record(mark);
            let blank = self.append_runs(&p.runs, mark_page, Some(0), |_| {})?;
            previous = blank.then_some(mark);
        }
        Some(())
    }

    // A document without hdrShapeDefaults opens the reserved stories
    // when the first section references a header or footer. A reference in
    // the final body-level sectPr cannot affect earlier paragraphs.
    fn start_header_stories(&mut self) {
        for _ in 0..HEADER_MARKS {
            self.text.pending |= self
                .paragraphs
                .push(ParagraphFormat::new(self.empty), 0, false);
        }
        self.text.pending |= self.characters.push_record(
            Record::HeaderDefaults,
            HEADER_CHARACTERS - CHARACTER_ENTRY,
            false,
        );
        self.text.append(HEADER_TEXT);
    }

    fn section_stories<'b: 'a>(
        &mut self,
        section: &SectionProperties,
        started: &mut bool,
        previous: &mut Option<CharacterFormat<'a>>,
        spacing: Option<&Spacing>,
        lookup: &impl Fn(&str) -> Option<&'b crate::document::Body>,
    ) -> Option<()> {
        let mut before = *previous;
        for id in section.print_story_references() {
            let body = lookup(id)?;
            if !*started {
                self.start_header_stories();
                *started = true;
            }
            // A shared part still occupies a story at each reference.
            self.append_story_content(&body.elements, before.take(), spacing)?;
            self.story_mark();
            let mark = CharacterFormat::mark(self.plain, self.plain);
            self.text.pending |= self.characters.record(mark);
            // Plain text shares the closing mark with the next story.
            if body.elements.last().is_some_and(ends_with_plain_text) {
                before = Some(mark);
            }
            *previous = Some(mark);
        }
        Some(())
    }

    // An external link is imported as a HYPERLINK field. The display runs
    // share one instruction and one end marker for their relationship.
    fn external_link(&mut self, runs: &'a [Run]) -> Option<usize> {
        let link = runs.first()?.hyperlink.as_ref()?;
        let target = link.target.as_deref()?;
        if link.relationship_id.is_none()
            || !link
                .target_mode
                .as_deref()
                .is_some_and(|s| s.eq_ignore_ascii_case("External"))
            || target.is_empty()
            || link.anchor.is_some()
        {
            return None;
        }
        let mut last = None;
        let mut label = 0;
        let mut count = 0;
        let mut full = false;
        for run in runs
            .iter()
            .take_while(|r| r.hyperlink.as_ref() == Some(link))
        {
            if run.math.is_some()
                || run.revision.is_some()
                || run.field.is_some()
                || run.image.is_some()
                || run.text_box.is_some()
            {
                return None;
            }
            count += 1;
            if run.text.is_empty() {
                continue;
            }
            label += run.text.encode_utf16().count();
            let mut format = CharacterFormat::text(run.properties.as_ref().unwrap_or(self.plain));
            if format.style == Some("Hyperlink") {
                format.style = None;
            }
            if last != Some(format) {
                if last.is_none() {
                    // The wrapper occupies four extra spans. The ten-byte
                    // payload is shared across different targets on this page.
                    for _ in 0..4 {
                        full |= self
                            .characters
                            .push_record(Record::ExternalField, 10, false);
                    }
                }
                full |= self.characters.record(format);
                last = Some(format);
            }
        }
        if label == 0 {
            return None;
        }
        let units = external_field_units(
            target,
            link.target_frame.as_deref(),
            link.tooltip.as_deref(),
        );
        self.text.external_field(units, label);
        self.text.pending = full;
        Some(count)
    }

    // Returns whether the paragraph was empty. Header stories flush
    // their formatting records with the mark. A body paragraph carries
    // any section data in the same piece as the mark.
    fn append_runs(
        &mut self,
        runs: &'a [Run],
        mut mark_page: bool,
        section: Option<usize>,
        mut on_split: impl FnMut(usize),
    ) -> Option<bool> {
        let plain = self.plain;
        let header = section.is_none();
        let extra = section.unwrap_or_default();
        let mut last = None;
        let mut after = false;
        let mut follows_object = false;
        let mut link_end = 0;
        for (run_index, run) in runs.iter().enumerate() {
            if run.hyperlink.is_some() {
                if run_index < link_end {
                    continue;
                }
                self.text.pending |= std::mem::take(&mut after);
                self.text.pending |= std::mem::take(&mut mark_page);
                link_end = run_index + self.external_link(&runs[run_index..])?;
                last = None;
                follows_object = true;
                continue;
            }
            if run.math.is_some() || run.revision.is_some() {
                return None;
            }
            if let Some(field) = run.field.as_ref() {
                let controls = run.text_controls.as_ref()?;
                if !field.kind.is_page_counter()
                    || controls.print_counter_units == 0
                    || run.image.is_some()
                    || run.text_box.is_some()
                {
                    return None;
                }
                let format = CharacterFormat::text(run.properties.as_ref().unwrap_or(plain));
                self.text.pending |= after;
                self.text.pending |= std::mem::take(&mut mark_page);
                // Simple fields have a wrapper and three separate records.
                after = if controls.print_counter_simple {
                    let mut full = false;
                    for _ in 0..4 {
                        full |= self.characters.record(format);
                    }
                    full
                } else {
                    let back = usize::from(controls.print_counter_instruction_back);
                    let source =
                        |r: &'a Run| CharacterFormat::text(r.properties.as_ref().unwrap_or(plain));
                    let instruction = if back > 0 && back <= run_index {
                        source(&runs[run_index - back])
                    } else {
                        format
                    };
                    let bare = CharacterFormat::text(plain);
                    let result = if controls.print_counter_plain_result {
                        bare
                    } else {
                        format
                    };
                    let end = if controls.print_counter_has_end {
                        runs.get(run_index + 1).map_or(bare, source)
                    } else {
                        bare
                    };
                    self.characters
                        .complex_counter(instruction, result, end, last)
                };
                self.text.append(controls.print_counter_units as usize);
                last = controls.print_counter_simple.then_some(format);
                follows_object = last.is_none();
                continue;
            }
            if run.image.is_some() || run.text_box.is_some() {
                if !run.text.is_empty() {
                    return None;
                }
                if let Some(shape) = &run.text_box {
                    if shape.blocks.is_empty() && !shape.text.is_empty() {
                        return None;
                    }
                    let placeholder = shape.editing_placeholder
                        && matches!(shape.blocks.as_slice(),[only] if only.as_paragraph().is_some_and(|p|p.runs.is_empty() && p.node_id.is_none()));
                    if !placeholder {
                        self.append_story(&shape.blocks)?;
                    }
                }
                let mut format = CharacterFormat::text(run.properties.as_ref().unwrap_or(plain));
                // Word supplies the proofing status for an object character,
                // whether or not its original run has a w:noProof node.
                format.no_proof = None;
                // Drawing controls omit language slots that match the
                // corresponding document default.
                if let Some(base) = self.defaults {
                    for (slot, inherited) in format
                        .language
                        .iter_mut()
                        .zip([base.language.as_deref(), base.east_asia_language.as_deref()])
                    {
                        if *slot == inherited {
                            *slot = None;
                        }
                    }
                }
                let bytes = (21 + format.raw_bytes()).next_multiple_of(2);
                self.text.pending |= after;
                after = self
                    .characters
                    .push_record(Record::Drawing(format), bytes, false);
                self.text.append(1);
                self.text.pending |= std::mem::take(&mut mark_page);
                if let Some(group) = run
                    .image
                    .as_ref()
                    .filter(|_| run.text_box.is_none())
                    .and_then(|image| image.shape_group.as_ref())
                {
                    self.text.pending |= std::mem::take(&mut after);
                    self.append_group(group)?;
                }
                last = None;
                follows_object = true;
                continue;
            }
            if run.text.is_empty() {
                let references = run.footnote_reference_ids.len() + run.endnote_reference_ids.len();
                if references > 0 {
                    // A reference closes the current text span. Each new note
                    // also creates a plain paragraph mark in the note story.
                    // Both positions precede the next body run in print order.
                    let format = CharacterFormat::text(run.properties.as_ref().unwrap_or(plain));
                    let bytes = format.raw_bytes() + 3;
                    self.text.pending |=
                        std::mem::take(&mut after) | std::mem::take(&mut mark_page);
                    for _ in 0..references {
                        let full = self.characters.push_record(
                            Record::NoteReference(format),
                            (bytes + 1).next_multiple_of(2),
                            !bytes.is_multiple_of(2),
                        );
                        self.text.append(1);
                        self.text.pending |=
                            self.paragraphs
                                .push(ParagraphFormat::new(self.empty), 0, false);
                        self.text.pending |= self.characters.record(CharacterFormat::text(plain));
                        self.text.append(1);
                        self.text.pending |= full;
                    }
                    last = None;
                    follows_object = true;
                }
                continue;
            }
            let format = CharacterFormat::text(run.properties.as_ref().unwrap_or(plain));
            if last != Some(format) {
                // Consecutive runs with the same properties close one
                // character span. A drawing always ends the preceding span.
                if follows_object {
                    self.text.pending |= std::mem::take(&mut after);
                    follows_object = false;
                } else if !header {
                    mark_page |= std::mem::take(&mut after);
                }
                after |= self.characters.record(format);
                last = Some(format);
            }
            let len = run.text.encode_utf16().count();
            // A new format for the preceding span normally separates
            // text after this run. If the run needs a fresh text page,
            // the format allocation precedes the run instead.
            if len >= self.text.free || self.text.free == 1 {
                self.text.pending |= std::mem::take(&mut mark_page);
            }
            if self.text.append(len) && run_index != 0 {
                on_split(run_index);
            }
            self.text.pending |= std::mem::take(&mut mark_page);
        }
        // Like a run following a format change, the mark consumes the
        // new page only when it reaches the boundary. With two units
        // left the mark still fits, even though the next run may not.
        if extra == 0 && self.text.free == 1 {
            self.text.pending |= std::mem::take(&mut after);
        }
        self.text.append(1 + extra);
        self.text.pending |= after || mark_page;
        Some(last.is_none() && !follows_object)
    }
}

impl<'a> Characters<'a> {
    fn record(&mut self, value: CharacterFormat<'a>) -> bool {
        let raw = value.raw_bytes();
        let bytes = if raw == 0 {
            0
        } else {
            (raw + 1).next_multiple_of(2)
        };
        self.push(value, bytes, !raw.is_multiple_of(2))
    }

    fn complex_counter(
        &mut self,
        instruction: CharacterFormat<'a>,
        result: CharacterFormat<'a>,
        end: CharacterFormat<'a>,
        previous: Option<CharacterFormat<'a>>,
    ) -> bool {
        // Word packs the source formatting before refreshing the visible
        // field. The instruction can join the preceding text and its result.
        let mut full = previous != Some(instruction) && self.record(instruction);
        if result != instruction {
            full |= self.record(result);
        }
        // The field end has its own payload even when it looks like the
        // result. Repeated end markers share that payload within a page.
        let raw = end.raw_bytes();
        let bytes = if raw == 0 {
            0
        } else {
            (raw + 10).next_multiple_of(2)
        };
        full |= self.push_record(Record::Counter(end), bytes, false);
        full
    }
}

/// Word stores the paragraph section descriptor after the section mark.
/// Its nonempty payload has a two-byte length prefix and is padded to a
/// whole UTF-16 position. Even a section with the same settings as the
/// following one has its own descriptor.
fn ends_with_plain_text(block: &crate::document::BodyElement) -> bool {
    block
        .as_paragraph()
        .and_then(|p| p.runs.last())
        .is_some_and(|r| {
            !r.text.is_empty()
                && r.properties
                    .as_ref()
                    .is_none_or(|props| CharacterFormat::text(props).raw_bytes() == 0)
        })
}

fn section_positions(section: &SectionProperties) -> Option<usize> {
    if section.page_borders.is_some()
        || section.line_numbering.is_some()
        || section.footnote_properties.is_some()
        || section.endnote_properties.is_some()
        || section.endnote_position.is_some()
        || section.footnote_beneath_text.is_some()
        || section.no_endnote
    {
        return None;
    }
    let mut bytes: usize = match section.section_type.as_deref() {
        None | Some("nextPage") => 0,
        Some("continuous" | "evenPage" | "oddPage" | "nextColumn") => 3,
        _ => return None,
    };
    if let Some(number) = &section.page_number_type {
        if number.chapter_style.is_some() || number.chapter_separator.is_some() {
            return None;
        }
        // Restart flag, followed by both start-value records when nonzero.
        bytes += match number.start {
            None => 0,
            Some(0) => 3,
            Some(_) => 13,
        };
        bytes += 3 * usize::from(number.format.as_deref().is_some_and(|fmt| fmt != "decimal"));
    }
    bytes += 3 * usize::from(section.title_page);
    bytes += 3 * usize::from(section.rtl_gutter);
    bytes += 3 * usize::from(section.bidi);
    bytes += 3 * usize::from(
        section
            .vertical_alignment
            .as_deref()
            .is_some_and(|v| v != "top"),
    );
    bytes += 4 * usize::from(!matches!(
        section.text_direction,
        None | Some(crate::document::TextDirection::LrTb)
    ));
    if let Some(page) = &section.page_settings {
        // Word retains every explicit margin, even one inch. For the
        // other measurements it omits default values, listed in points.
        bytes += 4 * [
            page.margin_left,
            page.margin_right,
            page.margin_top,
            page.margin_bottom,
        ]
        .iter()
        .flatten()
        .count();
        for (value, default) in [
            (page.width, 612.0),
            (page.height, 792.0),
            (page.header_distance, 36.0),
            (page.footer_distance, 36.0),
            (page.gutter, 0.0),
        ] {
            if value.is_some_and(|v| v != default) {
                bytes += 4;
            }
        }
        if page.orientation.as_deref() == Some("landscape") {
            bytes += 3;
        }
    }
    if let Some(cols) = &section.columns {
        if !cols.columns.is_empty()
            || cols.separator == Some(true)
            || cols.equal_width == Some(false)
        {
            return None;
        }
        bytes += 4 * usize::from(cols.count.unwrap_or(1) != 1);
        bytes += 4 * usize::from(cols.space.unwrap_or(36.0) != 36.0);
    }
    if let Some(grid) = &section.doc_grid {
        bytes += 6 * usize::from(grid.char_space.is_some_and(|space| space != 0.0));
        bytes += 4 * usize::from(grid.line_pitch.is_some());
        bytes += 4 * usize::from(grid.grid_type.as_deref().unwrap_or("default") != "default");
    }
    Some(if bytes == 0 { 0 } else { 1 + bytes.div_ceil(2) })
}

fn empty_grid(t: &Table) -> bool {
    !t.rows.is_empty()
        && t.style_name.is_none()
        && t.rows.iter().all(|row| {
            !row.cells.is_empty()
                && row.cells.iter().all(|cell| {
                    cell.span.unwrap_or(1) == 1
                        && cell.vertical_merge.is_none()
                        && cell.blocks.len() == 1
                        && cell.blocks[0].as_paragraph().is_some_and(|p| {
                            p.runs.is_empty()
                                && p.properties.as_ref().is_none_or(|pr| {
                                    pr.style.is_none()
                                        && pr.section.is_none()
                                        && ParagraphFormat::new(pr).bytes("left", false) == 0
                                })
                        })
                })
        })
}

impl<'a> Paragraphs<'a> {
    fn row_end(&mut self, defaults: &RowDefaults<'a>, row: &'a TableRow) -> bool {
        let key = RowFormat {
            table: defaults.table,
            row,
        };
        self.push_record(Record::EndRow(key), defaults.bytes(row), false)
    }
    fn empty_table(&mut self, defaults: &RowDefaults<'a>, text: &mut TextPage) {
        let table = defaults.table;
        // A cell end and a row end are both paragraph descriptors and
        // each consumes a single text position. Identical empty cells and
        // rows share the table properties on the current formatting page.
        for row in &table.rows {
            for _ in &row.cells {
                text.pending |= self.push_record(Record::EmptyCell, PLAIN_CELL, false);
                text.append(1);
            }
            text.pending |= self.row_end(defaults, row);
            text.append(1);
        }
    }
}

impl<'a> StoryPages<'a> {
    fn cell_grid(
        &mut self,
        table: &'a Table,
        previous_empty: &mut Option<CharacterFormat<'a>>,
        inherited: Option<&Spacing>,
    ) -> Option<super::CellPieces> {
        let mut pieces = super::CellPieces::new();
        self.append_cells(table, previous_empty, inherited, &mut pieces)?;
        Some(pieces)
    }

    fn append_cells(
        &mut self,
        table: &'a Table,
        previous_empty: &mut Option<CharacterFormat<'a>>,
        inherited: Option<&Spacing>,
        pieces: &mut super::CellPieces,
    ) -> Option<()> {
        if table.rows.is_empty() {
            return None;
        }
        let plain = self.plain;
        let end_mark = CharacterFormat::mark(plain, plain);
        let implicit = self.implicit_table_defaults(table);
        let defaults = RowDefaults::new(table, implicit.is_some(), self.styles);
        let alignment = implicit
            .and_then(|v| v.alignment.as_deref())
            .unwrap_or("left");
        let mark_base = implicit.map(|v| &v.runs).or(self.defaults).unwrap_or(plain);
        for (row_index, row) in table.rows.iter().enumerate() {
            if row.cells.is_empty() {
                return None;
            }
            for (cell_index, cell) in row.cells.iter().enumerate() {
                for (block_index, block) in cell.blocks.iter().enumerate() {
                    if let Some(nested) = block.as_table() {
                        self.append_cells(nested, previous_empty, inherited, pieces)?;
                        continue;
                    }
                    let p = block.as_paragraph()?;
                    let pr = p.properties.as_ref().unwrap_or(self.empty);
                    if pr.section.is_some() || pr.mark_revision.is_some() || pr.frame.is_some() {
                        return None;
                    }
                    let para = ParagraphFormat::new(pr);
                    // A cell may explicitly cancel the space after a paragraph
                    // inherited from Normal, even when the cell has no text.
                    let size = para.bytes_against(alignment, false, inherited, None);
                    self.text.pending |= if size == 0 {
                        self.paragraphs
                            .push_record(Record::EmptyCell, PLAIN_CELL, false)
                    } else {
                        self.paragraphs.push_record(
                            Record::Cell(para),
                            size + CELL_PROPERTIES,
                            false,
                        )
                    };
                    let mark = CharacterFormat::mark(
                        pr.mark_run_properties.as_ref().unwrap_or(plain),
                        mark_base,
                    );
                    let mark_page = *previous_empty != Some(mark) && self.characters.record(mark);
                    let mut splits = Vec::new();
                    let (mut bytes, mut from) = (0usize, 0usize);
                    let blank = self.append_runs(&p.runs, mark_page, Some(0), |i| {
                        // Styled cell ranges use UTF-8 byte offsets.
                        bytes += p.runs[from..i].iter().map(|r| r.text.len()).sum::<usize>();
                        from = i;
                        splits.push(bytes);
                    })?;
                    *previous_empty = blank.then_some(mark);
                    if p.runs.len() > 1
                        && p.runs.iter().all(|r| {
                            r.text_controls.is_none()
                                && r.image.is_none()
                                && r.text_box.is_none()
                                && !r.has_footnote_ref
                                && !r.has_endnote_ref
                                && r.footnote_reference_ids.is_empty()
                                && r.endnote_reference_ids.is_empty()
                        })
                    {
                        pieces.insert(
                            (
                                std::ptr::from_ref(table),
                                [row_index, cell_index, block_index],
                            ),
                            splits,
                        );
                    }
                }
            }
            // The row terminator takes one text slot, like a paragraph
            // mark. Its plain character format can be shared with the
            // next cell's mark, even when the text itself is styled.
            self.text.pending |= self.paragraphs.row_end(&defaults, row);
            self.text.pending |=
                *previous_empty != Some(end_mark) && self.characters.record(end_mark);
            self.text.append(1);
            *previous_empty = Some(end_mark);
        }
        Some(())
    }
}

// Each optional HYPERLINK switch adds a space, the two-character
// switch, another space and a quoted UTF-16 argument.
fn external_field_units(target: &str, frame: Option<&str>, tooltip: Option<&str>) -> usize {
    let switch = |s: &str| 6 + s.encode_utf16().count();
    target.encode_utf16().count() + frame.map_or(0, switch) + tooltip.map_or(0, switch)
}

impl TextPage {
    fn external_field(&mut self, target: usize, label: usize) {
        // Field data is written in pairs of UTF-16 units. The measured
        // boundary includes the following paragraph mark, which append_runs
        // consumes separately. Adjacent fields share the intervening boundary.
        // The instruction can exhaust the piece before Word appends the
        // display text. In that case both share the fresh, aligned field.
        let end = if self.pending && 2 * (target + 16) >= self.free {
            52 + (target + label).next_multiple_of(2)
        } else if self.pending {
            // The target contributes once, the displayed text twice, as
            // Word needs a second copy of that text while appending it.
            if 2 * label + target + 18 >= self.free {
                34 + (label / 2 + 1) * 2
            } else {
                34
            }
        } else {
            let used = TEXT_PAGE - self.free;
            54 + (used + 1 + target + label) / 2 * 2
        };
        self.free = TEXT_PAGE - (end - 1) % TEXT_PAGE;
    }
}

// Plain internal hyperlinks in their own paragraph become fields. The
// first field starts a new text page. Later fields resume the same field
// data even if plain paragraphs were written between them. Positions are
// UTF-16 units. The field payload ends on a two-unit boundary.
fn anchor_field(
    run: &Run,
    text: &mut TextPage,
    characters: &mut Characters<'_>,
    seen_field: &mut bool,
) -> bool {
    let Some(link) = &run.hyperlink else {
        return false;
    };
    let Some(anchor) = link.anchor.as_deref() else {
        return false;
    };
    if anchor.is_empty()
        || run.text.is_empty()
        || link.relationship_id.is_some()
        || link.target.is_some()
        // WordDocument resolves a bare bookmark to Internal during load.
        || !matches!(link.target_mode.as_deref(), None | Some("Internal"))
        || link.tooltip.is_some()
        || link.target_frame.is_some()
        || run.revision.is_some()
        || run.field.is_some()
        || run.math.is_some()
        || run.image.is_some()
        || run.text_box.is_some()
        // The Windows parser also marks the visible text of hyperlinks
        // as a field result. This marker carries no extra text or controls.
        || run.text_controls.as_ref().is_some_and(|c| !c.only_mark_field_result())
    {
        return false;
    }

    const FIRST_FIELD: usize = 34;
    const FIELD_OVERHEAD: usize = 58;
    const RESULT_START: usize = 26;
    let label = run.text.encode_utf16().count();
    let name = anchor.encode_utf16().count();
    if label + name + FIELD_OVERHEAD > TEXT_PAGE {
        return false;
    }
    // Only the first field starts a new piece. Subsequent field records
    // include intervening text and paragraph marks up to the last complete
    // pair of UTF-16 units. Styling the label does not move that boundary.
    let end = if *seen_field {
        (TEXT_PAGE - text.free) / 2 * 2 + FIELD_OVERHEAD + (name + label) / 2 * 2
    } else if 2 * label + RESULT_START >= text.free {
        FIRST_FIELD + (label / 2 + 1) * 2
    } else {
        FIRST_FIELD
    } % TEXT_PAGE;
    // The six field spans reuse the same formatting payload on the
    // character format page, independent of the bookmark name.
    for _ in 0..6 {
        if characters.push_record(Record::AnchorField, 18, false) {
            return false;
        }
    }
    *seen_field = true;
    text.free = TEXT_PAGE - end;
    text.pending = false;
    true
}

impl PrintPieces {
    /// The header stories already occupy part of each of the three pages.
    /// Read the text once and retain only breaks between runs of a paragraph.
    #[cfg(test)]
    pub(crate) fn with_header_stories(
        document: &Document,
        styles: Option<&StylesPart>,
    ) -> Option<Self> {
        Self::body_pieces(document, styles, true)
    }

    #[cfg(test)]
    pub(super) fn body_pieces(
        document: &Document,
        styles: Option<&StylesPart>,
        header: bool,
    ) -> Option<Self> {
        Self::with_stories(document, styles, None, header, |_| None)
    }

    pub(crate) fn with_stories<'a>(
        document: &Document,
        styles: Option<&StylesPart>,
        numbering: Option<&NumberingPart>,
        header: bool,
        lookup: impl Fn(&str) -> Option<&'a crate::document::Body>,
    ) -> Option<Self> {
        let mut started = header;
        let body = document.body.as_ref()?;
        let mut pieces = Self::default();
        let mut text = TextPage::default();
        if header {
            text.free = TEXT_PAGE - HEADER_TEXT;
        }
        let mut previous_empty = None;
        let mut seen_field = false;
        let empty = ParagraphProperties::default();
        let plain = RunProperties::default();
        let table_defaults = std::cell::OnceCell::new();
        let mut pages = StoryPages {
            styles,
            table_defaults: &table_defaults,
            text,
            empty: &empty,
            paragraphs: Paragraphs::new(if header { HEADER_PARAGRAPHS } else { 0 }),
            characters: Characters::new(if header { HEADER_CHARACTERS } else { 0 }),
            plain: &plain,
            defaults: styles.and_then(StylesPart::doc_default_run_properties),
        };
        // Without header stories the ordinary reader has already applied
        // paragraph style defaults by the time this scan runs.
        // Character formatting on paragraph marks inherits the effective
        // run defaults even before Word has initialized any header stories.
        let mark_styles = styles;
        let styles = styles.filter(|_| header);
        let normal =
            styles.and_then(|s| s.resolve_paragraph_properties(s.default_paragraph_style_id()?));
        let alignment = normal
            .as_ref()
            .and_then(|p| p.alignment.as_deref())
            .unwrap_or("left");
        let doc_defaults = styles.and_then(StylesPart::doc_default_paragraph_properties);
        let doc_spacing = doc_defaults.and_then(|p| p.spacing.as_ref());
        let doc_indent = doc_defaults.and_then(|p| p.indent.as_ref());
        let normal_indent = normal
            .as_ref()
            .and_then(|p| p.indent.as_ref())
            .or(doc_indent);
        let normal_spacing = inherited_spacing(normal.as_ref(), doc_spacing);
        // The initial header marks share the Normal spacing record on
        // the first formatting page. Each later page starts empty.
        if let Some(space) = normal_spacing.as_ref() {
            let bytes = spacing_modifiers(space, None);
            if bytes > 0 {
                pages.paragraphs.left -= 4 + bytes;
            }
        }
        let mut defaults = std::collections::HashMap::new();
        for (index, block) in body.elements.iter().enumerate() {
            let Some(p) = block.as_paragraph() else {
                let Some(table) = block.as_table() else {
                    break;
                };
                if empty_grid(table) {
                    let mark = CharacterFormat::mark(&plain, &plain);
                    pages.text.pending |=
                        previous_empty != Some(mark) && pages.characters.record(mark);
                    let implicit_style = pages.implicit_table_defaults(table).is_some();
                    let defaults = RowDefaults::new(table, implicit_style, pages.styles);
                    pages.paragraphs.empty_table(&defaults, &mut pages.text);
                    previous_empty = Some(mark);
                } else if let Some(cells) =
                    pages.cell_grid(table, &mut previous_empty, normal_spacing.as_ref())
                {
                    if !cells.is_empty() {
                        pieces.tables.insert(index, std::rc::Rc::new(cells));
                    }
                } else {
                    break;
                }
                continue;
            };
            let pr = p.properties.as_ref().unwrap_or(&empty);
            if pr.mark_revision.is_some() || pr.frame.is_some() {
                break;
            }
            let extra = match &pr.section {
                Some(section) => {
                    let Some(count) = section_positions(section) else {
                        break;
                    };
                    count
                }
                None => 0,
            };
            let para = ParagraphFormat::new(pr);
            let (base, spacing, indent, style_alignment) =
                defaults.entry(pr.style.as_deref()).or_insert_with(|| {
                    let runs = mark_styles
                        .and_then(|s| s.resolve_effective_run_properties(pr.style.as_deref(), None))
                        .unwrap_or_default();
                    let (inherited, indent, style_alignment) = if let Some((s, style)) =
                        styles.zip(pr.style.as_deref())
                    {
                        let p = s.resolve_paragraph_properties(style);
                        let spacing = inherited_spacing(p.as_ref(), doc_spacing);
                        let (indent, style_alignment) = p
                            .map(|p| {
                                (
                                    p.indent.or_else(|| doc_indent.cloned()).unwrap_or_default(),
                                    p.alignment,
                                )
                            })
                            .unzip();
                        let style_alignment = style_alignment.flatten();
                        (spacing, indent, style_alignment)
                    } else {
                        (normal_spacing.clone(), normal_indent.cloned(), None)
                    };
                    (runs, inherited, indent, style_alignment)
                });
            let list_indent = para.list_indent(numbering, indent.as_ref());
            let base_indent = if para.numbering.is_some() {
                list_indent.as_ref()
            } else {
                indent.as_ref()
            };
            let bytes = para.bytes_against(
                style_alignment.as_deref().unwrap_or(alignment),
                header,
                spacing.as_ref(),
                base_indent,
            );
            pages.text.pending |= pages.paragraphs.push(para, bytes, false);
            let mark =
                CharacterFormat::mark(pr.mark_run_properties.as_ref().unwrap_or(&plain), base);
            // A blank paragraph and the mark that follows it form a
            // single character span if the two mark formats agree.
            let with_stories = pr
                .section
                .as_ref()
                .filter(|s| s.print_story_references().next().is_some());
            let mut mark_page = if index > 0 && with_stories.is_some() {
                // A section with its own stories closes the preceding body span.
                // The reserved stories, if present, have a separate terminator.
                let bare = CharacterFormat::mark(&plain, &plain);
                let mut full = started && pages.characters.record(bare);
                let joins_text = mark == bare && ends_with_plain_text(&body.elements[index - 1]);
                if !joins_text {
                    full |= pages.characters.record(mark);
                }
                full
            } else {
                previous_empty != Some(mark) && pages.characters.record(mark)
            };
            if header {
                pages.text.pending |= std::mem::take(&mut mark_page);
            }
            if !header
                && extra == 0
                && matches!(p.runs.as_slice(), [run] if anchor_field(run, &mut pages.text, &mut pages.characters, &mut seen_field))
            {
                previous_empty = Some(mark);
                continue;
            }
            let Some(blank) = pages.append_runs(
                &p.runs,
                mark_page,
                (!header || extra > 0).then_some(if with_stories.is_some() { 0 } else { extra }),
                |run_index| pieces.following.push((index, run_index)),
            ) else {
                break;
            };
            previous_empty = blank.then_some(mark);
            if let Some(section) = with_stories {
                if pages
                    .section_stories(
                        section,
                        &mut started,
                        &mut previous_empty,
                        normal_spacing.as_ref(),
                        &lookup,
                    )
                    .is_none()
                {
                    break;
                }
                // Word stores the paragraph mark, its referenced stories,
                // then the section properties as a contiguous record.
                pages.text.append_section_properties(extra);
            }
        }
        (!pieces.following.is_empty() || !pieces.tables.is_empty()).then_some(pieces)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn print_pieces_preserve_underline_kind_and_separate_color() {
        let plain = RunProperties::default();
        let underline = RunProperties {
            underline: Some(true),
            ..Default::default()
        };
        let double = RunProperties {
            underline_kind: Some("double".into()),
            ..underline.clone()
        };
        let black = RunProperties {
            underline_color: Some("000000".into()),
            ..underline.clone()
        };
        let auto = RunProperties {
            underline_color: Some("auto".into()),
            ..underline.clone()
        };
        assert!(CharacterFormat::text(&underline) != CharacterFormat::text(&double));
        for r in [&underline, &double] {
            assert_eq!(CharacterFormat::text(r).raw_bytes(), 3);
        }
        for r in [&black, &auto] {
            assert_eq!(CharacterFormat::text(r).raw_bytes(), 9);
        }
        assert_eq!(CharacterFormat::mark(&black, &plain).raw_bytes(), 15);
        assert_eq!(CharacterFormat::mark(&auto, &plain).raw_bytes(), 9);
        assert_eq!(CharacterFormat::mark(&black, &black).raw_bytes(), 6);
        assert_eq!(CharacterFormat::mark(&black, &underline).raw_bytes(), 12);
    }

    #[test]
    fn print_pieces_distinguish_direct_flags_and_mark_defaults() {
        use crate::docx_xml::{XmlAttribute, XmlElement, XmlNodeId};
        let plain = RunProperties::default();
        let cost = |name: &str, value: Option<&str>| {
            let mut r = RunProperties::default();
            r.preserved_rpr.0.push(XmlNode::Element(XmlElement {
                id: XmlNodeId::new(1),
                name: name.to_owned(),
                attributes: value
                    .into_iter()
                    .map(|v| XmlAttribute {
                        name: "w:val".into(),
                        value: v.into(),
                    })
                    .collect(),
                children: vec![],
            }));
            (
                CharacterFormat::text(&r).raw_bytes(),
                CharacterFormat::mark(&r, &plain).raw_bytes(),
            )
        };
        assert_eq!(cost("w:noProof", None), (3, 17));
        assert_eq!(cost("w:webHidden", Some("true")), (3, 9));
        assert_eq!(cost("w:noProof", Some("off")), (3, 6));
        assert_eq!(cost("w:webHidden", Some("0")), (3, 6));
        assert_eq!(cost("w:unrelated", None), (0, 6));
        let mut proof = CharacterFormat::mark(&plain, &plain);
        proof.no_proof = Some(true);
        proof.language = [Some("ja-JP"), None];
        assert_eq!(proof.raw_bytes(), 6 + 8 + 7);
        proof.language[1] = Some("zh-CN");
        assert_eq!(proof.raw_bytes(), 6 + 16 + 3);
        let mut r = RunProperties {
            shading: Some(Shading {
                val: Some("clear".into()),
                ..Default::default()
            }),
            ..Default::default()
        };
        assert_eq!(CharacterFormat::text(&r).raw_bytes(), 13);
        assert_eq!(CharacterFormat::mark(&r, &plain).raw_bytes(), 6);
        r.shading.as_mut().unwrap().fill = Some("#EEEEEE".into());
        assert_eq!(CharacterFormat::mark(&r, &plain).raw_bytes(), 22);
        assert_eq!(CharacterFormat::mark(&r, &r).raw_bytes(), 6);
    }

    #[test]
    fn print_row_shading_respects_a_visible_fill_but_omits_clear() {
        let mut a = crate::document::StyleMap::new();
        a.insert("width".into(), "124pt".into());
        let mut b = a.clone();
        for value in ["auto", "transparent"] {
            b.insert("background-color".into(), value.into());
            assert!(cell_styles_match(&a, &b));
            assert!(cell_styles_match(&b, &a));
        }
        b.insert("background-color".into(), "#EEFFFF".into());
        assert!(!cell_styles_match(&a, &b));
        b.remove("background-color");
        b.insert("width".into(), "122pt".into());
        assert!(!cell_styles_match(&a, &b));
    }

    #[test]
    fn default_table_style_respects_cleared_look_and_zero_indent() {
        let mut t = Table {
            table_layout: Some(TableLayoutMode::Fixed),
            ..Default::default()
        };
        t.style.insert("width".into(), "450pt".into());
        let mut row = TableRow::default();
        row.cells.resize_with(2, Default::default);
        row.cells[0].style.insert("width".into(), "160pt".into());
        row.cells[1].style.insert("width".into(), "290pt".into());
        let cost = |t: &Table| RowDefaults::new(t, true, None).bytes(&row);
        assert_eq!(cost(&t), 72);
        t.style.insert("margin-left".into(), "0.00pt".into());
        assert_eq!(cost(&t), 72);
        t.look = crate::document::TableLook::from_mask(0);
        assert_eq!(cost(&t), 66);
        t.borders = Some(Default::default());
        assert_eq!(cost(&t), 118);
        t.table_layout = None;
        assert_eq!(cost(&t), 120);
    }

    #[test]
    fn default_table_indent_and_horizontal_padding_share_a_descriptor() {
        let mut t = Table {
            table_layout: Some(TableLayoutMode::Fixed),
            look: crate::document::TableLook::from_mask(0),
            ..Default::default()
        };
        t.style.insert("table-width-type".into(), "auto".into());
        t.style.insert("margin-left".into(), "30.05pt".into());
        let row = TableRow::default();
        let cost = |t: &Table| RowDefaults::new(t, true, None).bytes(&row);
        assert_eq!(cost(&t), 58);
        let pair = |v| TableCellMargins {
            left: Some(v),
            right: Some(v),
            ..Default::default()
        };
        t.cell_margins = Some(pair(4.95));
        assert_eq!(cost(&t), 66);
        t.table_layout = None;
        assert_eq!(cost(&t), 70);
        let base = pair(5.4);
        assert_eq!(default_padding(&base, false, Some(&base)), 1);
        assert_eq!(default_padding(&pair(0.), false, Some(&base)), 6);
        assert_eq!(default_padding(&pair(4.95), false, Some(&base)), 10);
    }

    #[test]
    fn styled_padding_reuses_equal_edges() {
        let margins = |top, left, bottom, right| TableCellMargins {
            top: Some(top),
            left: Some(left),
            bottom: Some(bottom),
            right: Some(right),
            ..Default::default()
        };
        let zero = margins(0., 0., 0., 0.);
        let cost = |m| styled_padding(&m, false, None);
        assert_eq!(cost(zero.clone()), 9);
        assert_eq!(cost(margins(4., 0., 0., 0.)), 18);
        assert_eq!(cost(margins(0., 4., 0., 4.)), 22);
        assert_eq!(cost(margins(0., 4., 0., 3.)), 31);
        assert_eq!(cost(margins(2., 4., 0., 3.)), 40);
        assert_eq!(cost(margins(2., 4., 1., 3.)), 40);
        assert_eq!(cost(margins(3., 3., 3., 3.)), 13);
        assert_eq!(styled_padding(&zero, false, Some(&zero)), 0);
        assert_eq!(
            styled_padding(&margins(2., 4., 0., 3.), false, Some(&zero)),
            31
        );
        let from_style = margins(0., 5.4, 0., 5.4);
        let bytes = |m| styled_padding(&m, false, Some(&from_style));
        assert_eq!(bytes(zero), 9);
        assert_eq!(bytes(margins(2., 0., 3., 0.)), 27);
        assert_eq!(bytes(margins(2., 4., 0., 3.)), 31);
    }

    #[test]
    fn row_alignment_ranges_and_merged_cells_are_independent() {
        let table = Table {
            style_name: Some("Grid".into()),
            ..Default::default()
        };
        let mut row = TableRow::default();
        row.cells.resize_with(3, Default::default);
        let cost = |row: &TableRow| RowDefaults::new(&table, false, None).bytes(row);
        let empty = cost(&row);
        row.cells[0].vertical_align = Some("center".into());
        assert_eq!(cost(&row), empty + 6);
        row.cells[1].vertical_align = Some("center".into());
        assert_eq!(cost(&row), empty + 6);
        row.cells[2].vertical_align = Some("bottom".into());
        assert_eq!(cost(&row), empty + 12);
        row.cells[1].vertical_align = None;
        row.cells[2].vertical_align = Some("center".into());
        assert_eq!(cost(&row), empty + 12);
        row.cells[0].vertical_merge = Some("restart".into());
        assert_eq!(cost(&row), empty + 12 + 8);
        row.cells[1].vertical_merge = Some("restart".into());
        assert_eq!(cost(&row), empty + 12 + 14);
        row.cells[2].vertical_merge = Some("restart".into());
        assert_eq!(cost(&row), empty + 12 + 18);
    }

    #[test]
    fn direct_table_rows_share_the_zero_indent_and_count_a_vertical_merge() {
        let mut table = Table {
            table_layout: Some(TableLayoutMode::Fixed),
            ..Default::default()
        };
        table.style.insert("table-width-type".into(), "auto".into());
        let mut row = TableRow::default();
        row.cells.resize_with(2, Default::default);
        let cost = |table: &Table, row: &TableRow| RowDefaults::new(table, false, None).bytes(row);
        let before = cost(&table, &row);
        table.style.insert("margin-left".into(), "0.00pt".into());
        assert_eq!(cost(&table, &row), before - 4);
        row.cells[0].vertical_merge = Some("restart".into());
        assert_eq!(cost(&table, &row), before + 4);
    }

    #[test]
    fn print_pieces_count_adjacent_cell_width_ranges() {
        let table = Table::default();
        let cost = |widths: &[Option<&str>]| {
            let mut row = TableRow::default();
            row.cells.resize_with(widths.len(), Default::default);
            for (cell, width) in row.cells.iter_mut().zip(widths) {
                if let Some(w) = width {
                    cell.style.insert("width".into(), (*w).to_owned());
                }
            }
            RowDefaults::new(&table, false, None).bytes(&row)
        };
        let a = Some("75.00pt");
        let b = Some("90.00pt");
        let c = Some("105.00pt");
        let one = cost(&[a, a, a]);
        assert_eq!(cost(&[a; 6]), one);
        assert_eq!(cost(&[a, a, b]), one + 14);
        assert_eq!(cost(&[a, a, b, b, c, c]), one + 28);
        assert_eq!(cost(&[a, b, a]), one + 28);
        assert_eq!(cost(&[a, b, c, a, b, c]), one + 70);
    }

    #[test]
    fn print_pieces_external_fields_count_frame_and_tooltip_switches() {
        let target = "https://f.invalid/ab";
        assert_eq!(external_field_units(target, None, None), 20);
        assert_eq!(external_field_units(target, Some("view"), None), 30);
        assert_eq!(external_field_units(target, None, Some("🔗の先")), 30);
        assert_eq!(external_field_units(target, Some("view"), Some("open")), 40);
    }

    #[test]
    fn print_pieces_check_the_link_instruction_before_the_display_text() {
        let remaining = |free, target, label| {
            let mut page = TextPage {
                free,
                ..TextPage::default()
            };
            page.external_field(target, label);
            page.pending = false;
            page.append(1);
            page.free
        };
        assert_eq!(remaining(73, 20, 10), 222);
        assert_eq!(remaining(72, 20, 10), 174);
        assert_eq!(remaining(68, 20, 11), 172);
        assert_eq!(remaining(92, 30, 10), 164);
        assert_eq!(remaining(112, 40, 10), 154);
    }

    #[test]
    fn print_pieces_external_links_keep_the_prefix_and_align_each_field() {
        let remaining = |prefix, label, target, pair| {
            let mut page = TextPage::default();
            if prefix > 0 {
                page.append(prefix);
            }
            page.external_field(target, label);
            page.pending = false;
            if pair {
                page.external_field(20, 1);
            }
            page.append(1);
            page.free
        };
        assert_eq!(remaining(0, 22, 20, false), 222);
        assert_eq!(remaining(106, 55, 20, false), 222);
        assert_eq!(remaining(106, 56, 20, false), 164);
        assert_eq!(remaining(106, 55, 22, false), 166);
        assert_eq!(remaining(112, 22, 20, true), 148);
        assert_eq!(remaining(356, 22, 20, false), 60);
        assert_eq!(remaining(356, 22, 20, true), 242);
        assert_eq!(remaining(356, 1, 20, true), 8);
        assert_eq!(remaining(356, 1, 21, true), 6);
    }

    #[test]
    fn print_pieces_keep_direct_text_borders_and_omit_default_mark_borders() {
        let plain = RunProperties::default();
        let mut props = RunProperties {
            border: Some(BorderEdge {
                val: Some("none".into()),
                size_eighths: Some(0),
                space: Some(0),
                color: Some("auto".into()),
                ..Default::default()
            }),
            ..Default::default()
        };
        assert!(CharacterFormat::text(&plain) != CharacterFormat::text(&props));
        assert_eq!(CharacterFormat::text(&props).raw_bytes(), 11);
        assert_eq!(CharacterFormat::mark(&props, &plain).raw_bytes(), 6);
        props.border.as_mut().unwrap().val = Some("nil".into());
        assert_eq!(CharacterFormat::mark(&props, &plain).raw_bytes(), 23);
        props.border.as_mut().unwrap().val = Some("single".into());
        props.border.as_mut().unwrap().size_eighths = Some(4);
        assert_eq!(CharacterFormat::text(&props).raw_bytes(), 11);
        assert_eq!(CharacterFormat::mark(&props, &plain).raw_bytes(), 23);
        assert_eq!(CharacterFormat::mark(&props, &props).raw_bytes(), 6);
    }

    #[test]
    fn print_pieces_compare_vertical_and_script_settings_at_paragraph_marks() {
        let normal = RunProperties::default();
        let reset = RunProperties {
            rtl: Some(false),
            bold_complex: Some(false),
            snap_to_grid: Some(true),
            baseline: Some("baseline".into()),
            text_position: Some(0.),
            ..Default::default()
        };
        assert_eq!(CharacterFormat::text(&reset).raw_bytes(), 16);
        assert_eq!(CharacterFormat::mark(&reset, &normal).raw_bytes(), 6);
        let raised = RunProperties {
            snap_to_grid: Some(false),
            baseline: Some("superscript".into()),
            text_position: Some(2.5),
            emphasis: Some("dot".into()),
            ..Default::default()
        };
        let lowered = RunProperties {
            baseline: Some("subscript".into()),
            ..raised.clone()
        };
        assert!(CharacterFormat::text(&raised) != CharacterFormat::text(&lowered));
        assert_eq!(CharacterFormat::mark(&raised, &normal).raw_bytes(), 19);
        assert_eq!(CharacterFormat::mark(&raised, &raised).raw_bytes(), 6);
    }

    #[test]
    fn print_pieces_distinguish_text_scale_from_both_font_sizes() {
        let normal = RunProperties::default();
        let compressed = RunProperties {
            text_scale: Some(50.0),
            ..Default::default()
        };
        let wide = RunProperties {
            text_scale: Some(150.0),
            ..Default::default()
        };
        let a = CharacterFormat::mark(&compressed, &normal);
        let b = CharacterFormat::mark(&wide, &normal);
        assert!(a != b);
        assert_eq!(CharacterFormat::text(&compressed).raw_bytes(), 4);
        assert_eq!(a.raw_bytes(), 10);
        assert_eq!(
            CharacterFormat::mark(&compressed, &compressed).raw_bytes(),
            6
        );
    }

    #[test]
    fn print_pieces_count_one_direct_face_per_slot_including_theme_fonts() {
        let mut properties = RunProperties {
            fonts: Some(crate::document::RunFonts {
                ascii: Some("Arial".into()),
                ascii_theme: Some("minorHAnsi".into()),
                h_ansi_theme: Some("minorHAnsi".into()),
                east_asia_theme: Some("minorEastAsia".into()),
                ..Default::default()
            }),
            ..Default::default()
        };
        assert_eq!(CharacterFormat::text(&properties).raw_bytes(), 12);
        properties.capture_direct_font_properties();
        properties.fonts = None;
        assert_eq!(CharacterFormat::text(&properties).raw_bytes(), 12);
        let plain = RunProperties::default();
        assert_eq!(CharacterFormat::mark(&properties, &plain).raw_bytes(), 18);
        assert_eq!(
            CharacterFormat::mark(&properties, &properties).raw_bytes(),
            6
        );
    }

    #[test]
    fn print_piece_page_field_keeps_instruction_result_and_end_formats_separate() {
        let plain = RunProperties::default();
        let styled = RunProperties {
            font_size: Some(10.5),
            font_size_complex: Some(10.5),
            char_spacing: Some(0.1),
            ..Default::default()
        };
        let a = CharacterFormat::text(&plain);
        let b = CharacterFormat::text(&styled);
        for (instruction, result, end, bytes) in [
            (a, a, a, 10),
            (a, b, a, 29),
            (b, a, a, 29),
            (b, b, a, 24),
            (a, a, b, 32),
            (a, b, b, 51),
            (b, b, b, 46),
        ] {
            let mut page = Characters::new(0);
            assert!(!page.complex_counter(instruction, result, end, None));
            assert_eq!(page.left, 508 - bytes);
        }
    }

    #[test]
    fn print_piece_highlights_reuse_only_the_same_color() {
        let highlight = |color: &str| RunProperties {
            highlight: Some(color.into()),
            ..Default::default()
        };
        let yellow = highlight("yellow");
        let cyan = highlight("cyan");
        let mut characters = Characters::new(0);
        for (value, remaining) in [(&yellow, 497), (&yellow, 492), (&cyan, 483)] {
            assert!(!characters.record(CharacterFormat::text(value)));
            assert_eq!(characters.left, remaining);
        }
    }

    #[test]
    fn paragraph_mark_languages_are_relative_to_each_script_default() {
        let mut props = RunProperties {
            language: Some("en-US".into()),
            east_asia_language: Some("ja-JP".into()),
            ..Default::default()
        };
        props.capture_direct_font_properties();
        let mut defaults = RunProperties {
            language: Some("en-US".into()),
            east_asia_language: Some("en-US".into()),
            ..Default::default()
        };
        let bytes = |base: &RunProperties| CharacterFormat::mark(&props, base).raw_bytes();
        assert_eq!(bytes(&RunProperties::default()), 6 + 16);
        assert_eq!(bytes(&defaults), 6 + 8);
        defaults.east_asia_language = Some("ja-JP".into());
        assert_eq!(bytes(&defaults), 6);
        assert_eq!(CharacterFormat::text(&props).raw_bytes(), 8);
    }

    #[test]
    fn print_pieces_count_only_the_languages_present_before_inheritance() {
        let mut props = RunProperties {
            east_asia_language: Some("ja-JP".into()),
            ..Default::default()
        };
        let before = CharacterFormat::text(&props).raw_bytes();
        props.capture_direct_font_properties();
        props.language = Some("en-US".into());
        assert_eq!(CharacterFormat::text(&props).raw_bytes(), before);
        let mut plain = RunProperties::default();
        plain.capture_direct_font_properties();
        plain.language = props.language.clone();
        plain.east_asia_language = props.east_asia_language.clone();
        assert_eq!(CharacterFormat::text(&plain).raw_bytes(), 0);
        plain.clear_direct_font_properties();
        assert_eq!(CharacterFormat::text(&plain).raw_bytes(), 0);
        props.clear_direct_font_properties();
        assert_eq!(CharacterFormat::text(&props).raw_bytes(), before);
    }

    #[test]
    fn print_records_store_spacing_resets_relative_to_the_default_style() {
        let normal = Spacing {
            after: Some(8.0),
            line: Some(259.0 / 240.0),
            line_rule: Some("auto".into()),
            ..Default::default()
        };
        assert_eq!(spacing_modifiers(&normal, None), 10);
        let reset = ParagraphProperties {
            spacing: Some(Spacing {
                after: Some(0.0),
                ..Default::default()
            }),
            ..Default::default()
        };
        let cell = ParagraphFormat::new(&reset);
        assert_eq!(cell.bytes("left", false), 0);
        assert_eq!(
            CELL_PROPERTIES + cell.bytes_against("left", false, Some(&normal), None),
            PLAIN_CELL + 4
        );
        let bytes = |after| {
            let p = ParagraphProperties {
                spacing: Some(Spacing {
                    after,
                    line: Some(11.15),
                    line_rule: Some("exact".into()),
                    ..Default::default()
                }),
                ..Default::default()
            };
            ParagraphFormat::new(&p).bytes_against("left", true, Some(&normal), None)
        };
        assert_eq!(bytes(None), 10);
        assert_eq!(bytes(Some(8.0)), 10);
        assert_eq!(bytes(Some(0.0)), 14);
        assert_eq!(bytes(Some(2.0)), 14);
        let same = ParagraphProperties {
            spacing: Some(normal.clone()),
            ..Default::default()
        };
        assert_eq!(
            ParagraphFormat::new(&same).bytes_against("left", true, Some(&normal), None),
            0
        );
    }

    #[test]
    fn print_pieces_compare_justification_to_the_authored_style() {
        let properties = ParagraphProperties {
            alignment: Some("justify".into()),
            ..Default::default()
        };
        let format = ParagraphFormat::new(&properties);
        assert_eq!(format.bytes("both", true), 0);
        assert_eq!(format.bytes("left", true), 10);
    }

    #[test]
    fn print_pieces_store_only_changes_to_inherited_indents() {
        let properties = ParagraphProperties {
            indent: Some(Indent {
                left: Some(21.0),
                right: Some(0.0),
                first_line_chars: Some(0),
                ..Default::default()
            }),
            ..Default::default()
        };
        let format = ParagraphFormat::new(&properties);
        assert_eq!(format.bytes("left", false), 12);
        assert_eq!(format.bytes("left", true), 12);
        let styled = ParagraphProperties {
            style: Some("Inset".into()),
            ..properties
        };
        let styled = ParagraphFormat::new(&styled);
        assert_eq!(styled.bytes("left", false), 24);
        // Word 16.0.19127.20936 with header shape defaults and a style
        // supplying the same left indent stores only the style record.
        let mut base = Indent {
            left: Some(21.0),
            ..Default::default()
        };
        assert_eq!(styled.bytes_against("left", true, None, Some(&base)), 4);
        base.right = Some(8.0);
        assert_eq!(styled.bytes_against("left", true, None, Some(&base)), 12);
        base.first_line_chars = Some(100);
        assert_eq!(styled.bytes_against("left", true, None, Some(&base)), 16);
    }

    #[test]
    fn print_record_retains_a_zero_that_cancels_the_opposite_indent() {
        let direct = ParagraphProperties {
            indent: Some(Indent {
                first_line: Some(0.0),
                hanging_chars: Some(0),
                ..Default::default()
            }),
            ..Default::default()
        };
        let format = ParagraphFormat::new(&direct);
        let mut base = Indent::default();
        assert_eq!(format.bytes_against("left", true, None, Some(&base)), 0);
        base.hanging = Some(10.5);
        assert_eq!(format.bytes_against("left", true, None, Some(&base)), 12);
        base.first_line_chars = Some(100);
        assert_eq!(format.bytes_against("left", true, None, Some(&base)), 16);
    }

    #[test]
    fn print_pieces_store_only_overrides_of_a_numbering_level_indent() {
        let mut part = NumberingPart::new();
        part.parse(r#"<w:numbering xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
            <w:abstractNum w:abstractNumId="7"><w:lvl w:ilvl="1"><w:pPr><w:ind w:left="480" w:hanging="240"/></w:pPr></w:lvl></w:abstractNum>
            <w:num w:numId="11"><w:abstractNumId w:val="7"/></w:num>
        </w:numbering>"#).unwrap();
        let bytes = |left, start, hanging, right| {
            let properties = ParagraphProperties {
                numbering: Some(Numbering {
                    id: Some("11".into()),
                    level: Some(1),
                }),
                indent: Some(Indent {
                    left,
                    start,
                    hanging,
                    right,
                    ..Default::default()
                }),
                ..Default::default()
            };
            let format = ParagraphFormat::new(&properties);
            let base = format.list_indent(Some(&part), None);
            format.bytes_against("left", false, None, base.as_ref())
        };
        assert_eq!(bytes(Some(24.0), None, Some(12.0), Some(0.0)), 10);
        assert_eq!(bytes(None, Some(24.0), Some(12.0), None), 10);
        assert_eq!(bytes(Some(24.0), None, None, None), 10);
        assert_eq!(bytes(Some(24.0), None, Some(6.0), None), 18);
        assert_eq!(bytes(Some(24.0), None, Some(12.0), Some(2.5)), 18);
        assert_eq!(bytes(Some(0.0), None, Some(0.0), Some(0.0)), 26);
    }

    #[test]
    fn print_pieces_do_not_charge_inherited_single_spacing_for_a_plain_prefix() {
        let bytes = |rule: &str, line: f32, header| {
            let properties = ParagraphProperties {
                spacing: Some(Spacing {
                    line: Some(line),
                    line_rule: Some(rule.to_owned()),
                    before: Some(0.0),
                    after: Some(0.0),
                    ..Default::default()
                }),
                ..Default::default()
            };
            ParagraphFormat::new(&properties).bytes("left", header)
        };
        assert_eq!(bytes("auto", 1.0, false), 0);
        assert_eq!(bytes("auto", 1.5, false), 10);
        assert_eq!(bytes("exact", 1.0, false), 10);
        // Across 17 prefix sizes the 52-paragraph continuation has the
        // same splits with and without explicit zero before/after values.
        assert_eq!(bytes("auto", 1.0, true), 0);
        let bare = ParagraphProperties::default();
        assert_eq!(ParagraphFormat::new(&bare).bytes("left", true), 0);
        assert_eq!(ParagraphFormat::new(&bare).bytes("both", true), 0);
        assert_eq!(bytes("exact", 1.0, true), 10);
        let direct = Spacing {
            line: Some(1.0),
            line_rule: Some("auto".into()),
            before: Some(0.0),
            after: Some(0.0),
            ..Default::default()
        };
        let base = Spacing {
            line: Some(1.5),
            before: Some(4.0),
            after: Some(8.0),
            ..Default::default()
        };
        assert_eq!(spacing_modifiers(&direct, Some(&base)), 14);
    }
}
