//! Formatting pages used while importing a Windows body with header stories.
//!
//! Record the origin changes before applying inherited formatting. A character
//! page holds a 4-byte offset and a 1-byte index for each span. Paragraph
//! descriptors need 13 bytes in addition to the offset. The payload is shared
//! by all records of the same format on a page.
use super::{Document, PrintPieces, RunProperties, TextPage, TEXT_PAGE};
use crate::document::{
    FontHint, Indent, Numbering, ParagraphProperties, RunFitText, Spacing, TabStop,
};
use crate::styles::StylesPart;

// Measured by moving the second run one UTF-16 unit at a time and by
// repeating/distinctly formatting paragraphs on either side of an overflow.
// Even an empty w:hdrShapeDefaults causes Word to initialize the stories.
const HEADER_TEXT: usize = 16;
const HEADER_PARAGRAPHS: usize = 12 * 17;
const HEADER_CHARACTERS: usize = 57;

struct Formats<T, const STRIDE: usize, const CAPACITY: usize> {
    left: usize,
    entries: Vec<T>,
    has_payload: bool,
}

type Paragraphs<'a> = Formats<ParagraphFormat<'a>, 17, 506>;
type Characters<'a> = Formats<CharacterFormat<'a>, 5, 508>;

impl<T: PartialEq, const STRIDE: usize, const CAPACITY: usize> Formats<T, STRIDE, CAPACITY> {
    fn after_header(used: usize) -> Self {
        Self {
            left: CAPACITY - used,
            entries: Vec::new(),
            has_payload: true,
        }
    }

    // True on the record that allocates a new formatting page. The first
    // nonempty character payload also aligns the end of its page.
    fn push(&mut self, value: T, bytes: usize, align: bool) -> bool {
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
}

impl<'a> ParagraphFormat<'a> {
    fn new(p: &'a ParagraphProperties) -> Self {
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
        }
    }

    fn bytes(&self, alignment: &str) -> usize {
        let mut size = 3; // style and length
        if self.alignment.is_some_and(|v| v != alignment) {
            size += 6;
        }
        if let Some(s) = self.spacing {
            size += usize::from(s.line.is_some()) * 6;
            size += [s.before, s.after, s.before_lines, s.after_lines]
                .iter()
                .flatten()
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
    fit: Option<&'a RunFitText>,
}

fn fonts(p: &RunProperties) -> [Option<&str>; 4] {
    p.fonts.as_ref().map_or([None; 4], |f| {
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
        Self {
            mark: false,
            style: r.style.as_deref(),
            fonts: fonts(r),
            hint: r.fonts.as_ref().and_then(|f| f.hint.as_ref()),
            sizes: [r.font_size, r.font_size_complex, r.kerning, r.char_spacing],
            toggles: [
                r.bold,
                r.italic,
                r.underline,
                r.strike,
                r.caps,
                r.small_caps,
            ],
            language: [r.language.as_deref(), r.east_asia_language.as_deref()],
            color: r.color.as_deref(),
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

    fn raw_bytes(&self) -> usize {
        let mut size = usize::from(self.mark) * 6;
        size += self.fonts.iter().flatten().count() * 4;
        size += usize::from(self.hint.is_some()) * 3;
        size += self.sizes.iter().flatten().count() * 4;
        size += self.toggles.iter().flatten().count() * 3;
        size += self.language.iter().flatten().count() * if self.mark { 8 } else { 4 };
        size += usize::from(self.style.is_some()) * 4;
        size += usize::from(self.color.is_some()) * 9;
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

impl PrintPieces {
    /// The header stories already occupy part of each of the three pages.
    /// Read the text once and retain only breaks between runs of a paragraph.
    pub(crate) fn with_header_stories(
        document: &Document,
        styles: Option<&StylesPart>,
    ) -> Option<Self> {
        let body = document.body.as_ref()?;
        let mut pieces = Self::default();
        let mut text = TextPage {
            free: TEXT_PAGE - HEADER_TEXT,
            pending: true,
        };
        let mut paragraphs = Paragraphs::after_header(HEADER_PARAGRAPHS);
        let mut characters = Characters::after_header(HEADER_CHARACTERS);
        let mut previous_empty = None;
        let empty = ParagraphProperties::default();
        let plain = RunProperties::default();
        let normal =
            styles.and_then(|s| s.resolve_paragraph_properties(s.default_paragraph_style_id()?));
        let alignment = normal
            .as_ref()
            .and_then(|p| p.alignment.as_deref())
            .unwrap_or("left");
        let mut defaults = std::collections::HashMap::new();
        'body: for (index, block) in body.elements.iter().enumerate() {
            let Some(p) = block.as_paragraph() else { break };
            let pr = p.properties.as_ref().unwrap_or(&empty);
            if pr.section.is_some() || pr.mark_revision.is_some() || pr.frame.is_some() {
                break;
            }
            let para = ParagraphFormat::new(pr);
            let bytes = para.bytes(alignment);
            text.pending |= paragraphs.push(para, bytes, false);
            let base = defaults.entry(pr.style.as_deref()).or_insert_with(|| {
                styles
                    .and_then(|s| s.resolve_effective_run_properties(pr.style.as_deref(), None))
                    .unwrap_or_default()
            });
            let mark =
                CharacterFormat::mark(pr.mark_run_properties.as_ref().unwrap_or(&plain), base);
            // A blank paragraph and the mark that follows it form a
            // single character span if the two mark formats agree.
            if previous_empty != Some(mark) {
                text.pending |= characters.record(mark);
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
                    after |= characters.record(format);
                    last = Some(format);
                }
                if text.append(run.text.encode_utf16().count()) && run_index != 0 {
                    pieces.following.push((index, run_index));
                }
            }
            previous_empty = last.is_none().then_some(mark);
            text.append(1);
            // The character span closes at the mark. Its allocation can
            // separate the next piece only after the current text is stored.
            text.pending |= after;
        }
        (!pieces.following.is_empty()).then_some(pieces)
    }
}
