//! Formatting pages used for Windows printing.
//!
//! Only direct properties occupy space in the records. A character
//! page holds a 4-byte offset and a 1-byte index for each span. Paragraph
//! descriptors need 13 bytes in addition to the offset. The payload is shared
//! by all records of the same format on a page.
use super::{Document, PrintPieces, RunProperties, TextPage, TEXT_PAGE};
use crate::document::{
    FontHint, Indent, Numbering, ParagraphProperties, Run, RunFitText, RunImageKind,
    SectionProperties, Spacing, TabStop, Table,
};
use crate::styles::StylesPart;

// Measured by moving the second run one UTF-16 unit at a time and by
// repeating/distinctly formatting paragraphs on either side of an overflow.
// Even an empty w:hdrShapeDefaults causes Word to initialize the stories.
const HEADER_TEXT: usize = 16;
const HEADER_PARAGRAPHS: usize = 12 * 17;
const HEADER_CHARACTERS: usize = 57;

// Special records are interned alongside the corresponding text formats.
// A second drawing has its own descriptor but reuses the payload.
#[derive(PartialEq)]
enum Record<T> {
    Properties(T),
    InlineDrawing,
    AnchorField,
    EmptyCell,
    EndRow(usize),
}

struct Formats<T, const STRIDE: usize, const CAPACITY: usize> {
    left: usize,
    entries: Vec<Record<T>>,
    has_payload: bool,
}

type Paragraphs<'a> = Formats<ParagraphFormat<'a>, 17, 506>;
type Characters<'a> = Formats<CharacterFormat<'a>, 5, 508>;

impl<T: PartialEq, const STRIDE: usize, const CAPACITY: usize> Formats<T, STRIDE, CAPACITY> {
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

    fn push_record(&mut self, value: Record<T>, bytes: usize, align: bool) -> bool {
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

    fn bytes(&self, alignment: &str, header: bool) -> usize {
        let mut size = 3; // style and length
        if self
            .alignment
            .is_some_and(|v| v != alignment && (header || v != "start"))
        {
            size += 6;
        }
        if let Some(s) = self.spacing {
            // The reader normalizes automatic w:line units to a multiple.
            // The default 240 takes no payload in a plain body story.
            size += usize::from(s.line.is_some_and(|line| {
                header || line != 1.0 || s.line_rule.as_deref().is_some_and(|r| r != "auto")
            })) * 6;
            size += [s.before, s.after, s.before_lines, s.after_lines]
                .iter()
                .flatten()
                .filter(|&&v| header || v != 0.0)
                .count()
                * 4;
        }
        if let Some(i) = self.indent {
            size += [i.left, i.right, i.start, i.end, i.first_line, i.hanging]
                .iter()
                .flatten()
                .count()
                * 8;
            size += [
                i.left_chars,
                i.right_chars,
                i.start_chars,
                i.end_chars,
                i.first_line_chars,
                i.hanging_chars,
            ]
            .iter()
            .flatten()
            .count()
                * 4;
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
            if size == 3 && self.style.is_none() {
                return 0;
            }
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
    sizes: [Option<f32>; 4],
    toggles: [Option<bool>; 6],
    language: [Option<&'a str>; 2],
    color: Option<&'a str>,
    highlight: Option<&'a str>,
    fit: Option<&'a RunFitText>,
}

fn fonts(p: &RunProperties) -> [Option<&str>; 4] {
    let direct = &p.direct_font_properties;
    let slots = if direct.known {
        &direct.fonts
    } else {
        &p.fonts
    };
    slots.as_ref().map_or([None; 4], |f| {
        [
            f.ascii.as_deref(),
            f.h_ansi.as_deref(),
            f.east_asia.as_deref(),
            f.complex.as_deref(),
        ]
    })
}

impl<'a> CharacterFormat<'a> {
    fn text(r: &'a RunProperties) -> Self {
        let direct = &r.direct_font_properties;
        let (slots, size, complex, kerning) = if direct.known {
            (
                &direct.fonts,
                direct.font_size,
                direct.font_size_complex,
                direct.kerning,
            )
        } else {
            (&r.fonts, r.font_size, r.font_size_complex, r.kerning)
        };
        Self {
            mark: false,
            style: r.style.as_deref(),
            fonts: fonts(r),
            hint: slots.as_ref().and_then(|f| f.hint.as_ref()),
            sizes: [size, complex, kerning, r.char_spacing],
            toggles: [
                r.bold,
                r.italic,
                r.underline,
                r.strike,
                r.caps,
                r.small_caps,
            ],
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
        for (slot, inherited) in m.fonts.iter_mut().zip(fonts(base)) {
            if *slot == inherited {
                *slot = None;
            }
        }
        let mut defaults = CharacterFormat::text(base);
        defaults.sizes[1].get_or_insert(12.0);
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
        size += self.language.iter().flatten().count() * if self.mark { 8 } else { 4 };
        size += usize::from(self.style.is_some()) * 4;
        size += usize::from(self.color.is_some()) * 9;
        size += usize::from(self.highlight.is_some()) * 3;
        size + usize::from(self.fit.is_some()) * 11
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
}

/// Word stores the paragraph section descriptor after the section mark.
/// Its nonempty payload has a two-byte length prefix and is padded to a
/// whole UTF-16 position. Even a section with the same settings as the
/// following one has its own descriptor.
fn section_positions(section: &SectionProperties) -> Option<usize> {
    if section.header_reference.is_some()
        || section.footer_reference.is_some()
        || section.header_reference_even.is_some()
        || section.footer_reference_even.is_some()
        || section.header_reference_first.is_some()
        || section.footer_reference_first.is_some()
        || section.page_borders.is_some()
        || section.line_numbering.is_some()
        || section.page_number_type.is_some()
        || section.footnote_properties.is_some()
        || section.endnote_properties.is_some()
        || section.text_direction.is_some()
        || section.endnote_position.is_some()
        || section.footnote_beneath_text.is_some()
        || section.vertical_alignment.is_some()
        || section.title_page
        || section.no_endnote
        || section.rtl_gutter
        || section.bidi
    {
        return None;
    }
    let mut bytes: usize = match section.section_type.as_deref() {
        None | Some("nextPage") => 0,
        Some("continuous" | "evenPage" | "oddPage" | "nextColumn") => 3,
        _ => return None,
    };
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
        if grid.char_space.is_some() {
            return None;
        }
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

impl Paragraphs<'_> {
    fn empty_table(&mut self, table: &Table, text: &mut TextPage) {
        // A cell end and a row end are both paragraph descriptors and
        // each consumes a single text position. Identical empty cells and
        // rows share the table properties on the current formatting page.
        for row in &table.rows {
            for _ in &row.cells {
                text.pending |= self.push_record(Record::EmptyCell, 12, false);
                text.append(1);
            }
            text.pending |= self.push_record(Record::EndRow(row.cells.len()), 90, false);
            text.append(1);
        }
    }
}

fn inline_drawing(run: &Run) -> bool {
    run.text.is_empty()
        && run.revision.is_none()
        && run.hyperlink.is_none()
        && run.field.is_none()
        && (run
            .image
            .as_ref()
            .is_some_and(|p| p.layout.kind == RunImageKind::Inline)
            || run
                .text_box
                .as_ref()
                .is_some_and(|p| p.layout.kind == RunImageKind::Inline && p.text.is_empty()))
}

// Plain internal hyperlinks in their own paragraph become fields. The
// first field starts a new text page. Later fields resume the same field
// data even if plain paragraphs were written between them. Positions are
// UTF-16 units. The field payload ends on a two-unit boundary.
fn anchor_field(
    run: &Run,
    text: &mut TextPage,
    characters: &mut Characters<'_>,
    field_end: &mut Option<usize>,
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
        || run
            .properties
            .as_ref()
            .is_some_and(|r| CharacterFormat::text(r).raw_bytes() != 0)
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
    let end = match *field_end {
        Some(end) => end + FIELD_OVERHEAD + (name + label) / 2 * 2,
        None if 2 * label + RESULT_START >= text.free => FIRST_FIELD + (label / 2 + 1) * 2,
        None => FIRST_FIELD,
    } % TEXT_PAGE;
    // The six field spans reuse the same formatting payload on the
    // character format page, independent of the bookmark name.
    for _ in 0..6 {
        if characters.push_record(Record::AnchorField, 18, false) {
            return false;
        }
    }
    *field_end = Some(end);
    text.free = TEXT_PAGE - end;
    text.pending = false;
    true
}

impl PrintPieces {
    /// The header stories already occupy part of each of the three pages.
    /// Read the text once and retain only breaks between runs of a paragraph.
    pub(crate) fn with_header_stories(
        document: &Document,
        styles: Option<&StylesPart>,
    ) -> Option<Self> {
        Self::body_pieces(document, styles, true)
    }

    pub(super) fn body_pieces(
        document: &Document,
        styles: Option<&StylesPart>,
        header: bool,
    ) -> Option<Self> {
        let body = document.body.as_ref()?;
        let mut pieces = Self::default();
        let mut text = TextPage::default();
        if header {
            text.free = TEXT_PAGE - HEADER_TEXT;
        }
        let mut paragraphs = Paragraphs::new(if header { HEADER_PARAGRAPHS } else { 0 });
        let mut characters = Characters::new(if header { HEADER_CHARACTERS } else { 0 });
        let mut previous_empty = None;
        let mut field_end = None;
        let empty = ParagraphProperties::default();
        let plain = RunProperties::default();
        let mark_defaults = styles.and_then(StylesPart::doc_default_run_properties);
        let styles = styles.filter(|_| header);
        let normal =
            styles.and_then(|s| s.resolve_paragraph_properties(s.default_paragraph_style_id()?));
        let alignment = normal
            .as_ref()
            .and_then(|p| p.alignment.as_deref())
            .unwrap_or("left");
        let mut defaults = std::collections::HashMap::new();
        'body: for (index, block) in body.elements.iter().enumerate() {
            let Some(p) = block.as_paragraph() else {
                let Some(table) = block.as_table().filter(|t| !header && empty_grid(t)) else {
                    break;
                };
                let mark = CharacterFormat::mark(&plain, &plain);
                text.pending |= previous_empty != Some(mark) && characters.record(mark);
                paragraphs.empty_table(table, &mut text);
                previous_empty = Some(mark);
                continue;
            };
            let pr = p.properties.as_ref().unwrap_or(&empty);
            if pr.mark_revision.is_some() || pr.frame.is_some() {
                break;
            }
            let extra = match &pr.section {
                Some(_) if header => break,
                Some(section) => {
                    let Some(count) = section_positions(section) else {
                        break;
                    };
                    count
                }
                None => 0,
            };
            let para = ParagraphFormat::new(pr);
            let bytes = para.bytes(alignment, header);
            text.pending |= paragraphs.push(para, bytes, false);
            let base = defaults.entry(pr.style.as_deref()).or_insert_with(|| {
                styles
                    .and_then(|s| s.resolve_effective_run_properties(pr.style.as_deref(), None))
                    .unwrap_or_default()
            });
            let mut mark =
                CharacterFormat::mark(pr.mark_run_properties.as_ref().unwrap_or(&plain), base);
            if let Some(defaults) = mark_defaults {
                mark.omit_default_languages(defaults);
            }
            // A blank paragraph and the mark that follows it form a
            // single character span if the two mark formats agree.
            let mut mark_page = previous_empty != Some(mark) && characters.record(mark);
            if header {
                text.pending |= std::mem::take(&mut mark_page);
            }
            if !header && extra == 0 && matches!(p.runs.as_slice(), [run] if inline_drawing(run)) {
                // The picture control and the paragraph mark each occupy one
                // position, even when the drawing has no text of its own.
                let after = characters.push_record(Record::InlineDrawing, 24, false);
                text.append(1);
                text.pending |= mark_page;
                text.append(1);
                text.pending |= after;
                previous_empty = None;
                continue;
            }
            if !header
                && extra == 0
                && matches!(p.runs.as_slice(), [run] if anchor_field(run, &mut text, &mut characters, &mut field_end))
            {
                previous_empty = Some(mark);
                continue;
            }
            let mut last = None;
            let mut after = false;
            for (run_index, run) in p.runs.iter().enumerate() {
                if run.image.is_some()
                    || run.field.is_some()
                    || run.text_box.is_some()
                    || run.math.is_some()
                    || run.hyperlink.is_some()
                    || run.revision.is_some()
                {
                    break 'body;
                }
                if run.text.is_empty() {
                    continue;
                }
                let format = CharacterFormat::text(run.properties.as_ref().unwrap_or(&plain));
                if last != Some(format) {
                    // Consecutive runs with the same properties close one
                    // character span. In the body the next format starts a
                    // new span immediately. With header stories Word commits
                    // these allocations together at the paragraph mark.
                    if !header {
                        mark_page |= std::mem::take(&mut after);
                    }
                    after |= characters.record(format);
                    last = Some(format);
                }
                let len = run.text.encode_utf16().count();
                // A new format for the preceding span normally separates
                // text after this run. If the run needs a fresh text page,
                // the format allocation precedes the run instead.
                if len >= text.free || text.free == 1 {
                    text.pending |= std::mem::take(&mut mark_page);
                }
                if text.append(len) && run_index != 0 {
                    pieces.following.push((index, run_index));
                }
                text.pending |= std::mem::take(&mut mark_page);
            }
            previous_empty = last.is_none().then_some(mark);
            // Like a run following a format change, the mark consumes the
            // new page only when it reaches the boundary. With two units
            // left the mark still fits, even though the next run may not.
            if !header && extra == 0 && text.free == 1 {
                text.pending |= std::mem::take(&mut after);
            }
            text.append(1 + extra);
            text.pending |= after || mark_page;
        }
        (!pieces.following.is_empty()).then_some(pieces)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
        let bytes = |base: &RunProperties| {
            let mut mark = CharacterFormat::mark(&props, base);
            mark.omit_default_languages(base);
            mark.raw_bytes()
        };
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
        assert_eq!(bytes("auto", 1.0, true), 18);
    }
}
