//! Physical Windows text pieces in a flow of equally formatted paragraphs.
//!
//! Word can coalesce adjacent runs, but the first character in a new
//! backing piece gets a fresh text matrix. The 256 UTF-16 unit text pages
//! stay contiguous until a formatting page is allocated between them.
//! Page sizes here follow the Windows Word captures. They concern storage
//! of the input string, so the line wrap and the PDF advances are unchanged.

use super::{Document, Paragraph, RunProperties};

const TEXT_PAGE: usize = 256;
mod formats;

#[derive(Debug, Default, Clone)]
pub(crate) struct PrintPieces {
    source: std::rc::Weak<Document>,
    opening: Option<(usize, usize)>,
    following: Vec<(usize, usize)>,
}

impl PrintPieces {
    /// A copy-on-write edit detaches the weak pointer. Source pieces must
    /// never be reused for a changed document, even with unchanged styles.
    pub(crate) fn for_source(mut self, document: &std::rc::Rc<Document>) -> Self {
        self.source = std::rc::Rc::downgrade(document);
        self
    }

    pub(super) fn is_source(&self, document: &std::rc::Rc<Document>) -> bool {
        self.source.as_ptr() == std::rc::Rc::as_ptr(document)
    }

    pub(super) fn new(document: &Document, printing: bool) -> Self {
        let mut pieces = Self {
            opening: super::opening_print_record(document),
            ..Self::default()
        };
        // The browser, editing benchmarks and short documents need only
        // the opening page. Never rescan a prefix for each paragraph.
        if printing {
            pieces.extend(document);
        }
        pieces
    }

    pub(super) fn run(&self, element: usize) -> Option<usize> {
        if let Some((block, index)) = self.opening {
            if block == element {
                return Some(index);
            }
        }
        if self.following.is_empty() {
            return None;
        }
        let pos = self
            .following
            .binary_search_by_key(&element, |p| p.0)
            .ok()?;
        Some(self.following[pos].1)
    }

    fn extend(&mut self, document: &Document) {
        let Some(body) = &document.body else { return };
        if body.elements.len() < 29 {
            return;
        }
        let Some(first) = body.elements[0].as_paragraph() else {
            return;
        };
        let Some(first_run) = first.runs.first() else {
            return;
        };
        let form = first_run.properties.as_ref();
        let Some((paragraphs, characters)) = format_capacities(first, form) else {
            return;
        };
        let mut page = TextPage::default();
        let mut next_ch = characters;
        for (index, item) in body.elements.iter().enumerate() {
            let Some(p) = item.as_paragraph() else { break };
            // A new set of property records, a field or a nested story
            // ends the range where these capacities apply.
            if p.properties != first.properties || p.runs.is_empty() {
                break;
            }
            let mut boundary = None;
            for (run_index, run) in p.runs.iter().enumerate() {
                if run.properties.as_ref() != form
                    || run.text.is_empty()
                    || run.image.is_some()
                    || run.field.is_some()
                    || run.text_box.is_some()
                    || run.math.is_some()
                    || run.hyperlink.is_some()
                    || run.text_controls.is_some()
                {
                    return;
                }
                let len = run.text.encode_utf16().count();
                // A character page allocated at the first run normally
                // separates the next two pieces. If the run itself needs
                // another text page the allocation precedes that run.
                let new_format = run_index == 0 && index * 2 == next_ch;
                let fills_page = len >= page.free || page.free == 1;
                if new_format && fills_page {
                    page.pending = true;
                }
                if page.append(len) && run_index != 0 {
                    boundary = Some(run_index);
                }
                // The text and the mark carry separate character formats.
                if new_format {
                    page.pending = !fills_page;
                    next_ch += characters;
                }
            }
            if let Some(run) = boundary {
                if self.opening != Some((index, run)) {
                    self.following.push((index, run));
                }
            }
            // A paragraph mark closes the character run before a
            // new format page can separate the following text. At
            // unit 255, moving this allocation ahead of the mark
            // would split twice at coincident page boundaries.
            page.append(1);
            if index * 2 + 1 == next_ch {
                page.pending = true;
                next_ch += characters;
            }
            if (index + 1).is_multiple_of(paragraphs) {
                page.pending = true;
            }
        }
    }
}

struct TextPage {
    free: usize,
    pending: bool,
}

impl Default for TextPage {
    fn default() -> Self {
        Self {
            free: TEXT_PAGE,
            pending: true,
        }
    }
}

impl TextPage {
    fn append(&mut self, len: usize) -> bool {
        // A run needs space for a second copy while Word appends it.
        // Once allocated, subsequent text pages share one leading unit.
        let split = self.pending && 2 * len >= self.free;
        if split {
            self.free = TEXT_PAGE + 1;
            self.pending = false;
        }
        // A single run may occupy many consecutive text pages. The
        // start of a new piece is still the start of that run.
        self.free = if len >= self.free {
            TEXT_PAGE - (len - self.free) % TEXT_PAGE
        } else {
            self.free - len
        };
        split
    }
}

/// A repeated property set is stored once per formatting page. Each
/// paragraph uses a four-byte offset and a thirteen-byte descriptor.
/// Character formatting uses a four-byte offset and a one-byte index.
fn format_capacities(first: &Paragraph, form: Option<&RunProperties>) -> Option<(usize, usize)> {
    let props = first.properties.as_ref();
    if props.is_some_and(|p| {
        p.section.is_some()
            || p.numbering.is_some()
            || p.style.is_some()
            || p.mark_revision.is_some()
            || p.frame.is_some()
    }) {
        return None;
    }
    // Both generations of paragraph indents and justification are
    // present in the native property record. A default (left-aligned)
    // paragraph has no justification entry. The two-byte style and
    // count prefix are padded to a whole number of words.
    let mut para_bytes = 3usize;
    if let Some(p) = props {
        if p.alignment
            .as_deref()
            .is_some_and(|a| !matches!(a, "left" | "start"))
        {
            para_bytes += 6;
        }
        if let Some(s) = &p.spacing {
            if s.line.is_some_and(|value| {
                value != 240.0 || s.line_rule.as_deref().is_some_and(|r| r != "auto")
            }) {
                para_bytes += 6;
            }
            para_bytes += 4 * [s.before, s.after]
                .into_iter()
                .flatten()
                .filter(|&x| x != 0.0)
                .count();
        }
        if let Some(ind) = &p.indent {
            para_bytes += 8 * [
                ind.left.or(ind.start),
                ind.right.or(ind.end),
                ind.first_line.or(ind.hanging),
            ]
            .into_iter()
            .flatten()
            .filter(|&x| x != 0.0)
            .count();
        }
        let east = p.east_asian_settings.as_ref();
        para_bytes += 3 * [
            p.snap_to_grid,
            p.adjust_right_indent,
            p.widow_control,
            east.and_then(|e| e.auto_space_de),
            east.and_then(|e| e.auto_space_dn),
            east.and_then(|e| e.kinsoku),
            east.and_then(|e| e.word_wrap),
            east.and_then(|e| e.overflow_punctuation),
        ]
        .into_iter()
        .filter(|&x| x == Some(false))
        .count();
        para_bytes += 3 * [
            p.keep_next,
            p.keep_lines,
            p.contextual_spacing,
            p.page_break_before,
        ]
        .into_iter()
        .filter(|&x| x == Some(true))
        .count();
    }
    let para_bytes = para_bytes.next_multiple_of(2);
    let mark = props.and_then(|p| p.mark_run_properties.as_ref());
    let chars = run_bytes(form)? + run_bytes(mark)?;
    Some(((506 - para_bytes) / 17, (500 - chars) / 5))
}

fn run_bytes(form: Option<&RunProperties>) -> Option<usize> {
    let Some(r) = form else { return Some(0) };
    if r.style.is_some()
        || r.change.is_some()
        || r.shading.is_some()
        || r.border.is_some()
        || r.fit_text.is_some()
        || r.theme_color.is_some()
    {
        return None;
    }
    // Loading fills in missing font slots from the paragraph and document
    // defaults. Only direct formatting occupied the backing text page.
    let direct = &r.direct_font_properties;
    let (fonts, size, complex, kerning) = if direct.known {
        (
            &direct.fonts,
            direct.font_size,
            direct.font_size_complex,
            direct.kerning,
        )
    } else {
        (&r.fonts, r.font_size, r.font_size_complex, r.kerning)
    };
    let mut bytes = 0;
    if let Some(f) = fonts {
        bytes += [&f.ascii, &f.east_asia, &f.h_ansi, &f.complex]
            .iter()
            .filter(|slot| slot.is_some())
            .count()
            * 4;
        bytes += usize::from(f.hint.is_some()) * 3;
    }
    bytes += [
        r.bold,
        r.italic,
        r.underline,
        r.strike,
        r.caps,
        r.small_caps,
    ]
    .iter()
    .flatten()
    .count()
        * 3;
    bytes += [size, complex, kerning, r.char_spacing]
        .iter()
        .flatten()
        .count()
        * 4;
    bytes += [&r.language, &r.east_asia_language]
        .into_iter()
        .flatten()
        .count()
        * 4;
    bytes += usize::from(r.color.is_some()) * 9;
    Some(if bytes == 0 {
        0
    } else {
        (bytes + 1).next_multiple_of(2)
    })
}

#[cfg(test)]
mod tests {
    use super::super::{
        section_tests::build_docx_with_body, Options, ParagraphStyle, WindowsPrintRecords,
    };
    use super::PrintPieces;
    use crate::word_document::WordDocument;

    #[test]
    fn windows_print_records_follow_layout_mode_across_wrapped_lines() {
        use jade_docx_layout::line_metrics::WordLayoutPlatform;
        use jade_docx_layout::line_wrap::EastAsianLineBreakingRules;

        let text = "春".repeat(540);
        let breaks = |mode, continues| {
            let style = ParagraphStyle {
                word_platform: WordLayoutPlatform::Windows,
                east_asian_rules: EastAsianLineBreakingRules {
                    compatibility_mode: Some(mode),
                    ..Default::default()
                },
                ..Default::default()
            };
            let mut records = WindowsPrintRecords::new(&style);
            records.begin_page(0, 0, continues);
            for end in [150, 300, 450, 540] {
                records.extend(&style, &text, &[], 0, end * 3);
            }
            records.style.windows_print_boundaries
        };
        assert_eq!(breaks(15, false), [256 * 3, 512 * 3]);
        assert_eq!(breaks(15, true), [256 * 3, 512 * 3]);
        assert!(breaks(14, false).is_empty());
        assert_eq!(breaks(14, true), [512 * 3]);
    }

    fn source_document(body: &str) -> crate::document::Document {
        let xml = format!(
            r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>{body}</w:body></w:document>"#
        );
        crate::parser::DocumentParser::new()
            .parse_document_xml(&xml)
            .unwrap()
    }

    #[test]
    fn print_pieces_use_the_header_prefix_only_for_the_open_source() {
        use std::rc::Rc;
        let mut source = Rc::new(source_document(&format!(
            "<w:p><w:r><w:t>春夏</w:t></w:r><w:r><w:t>{}</w:t></w:r></w:p>",
            "秋".repeat(119)
        )));
        assert_eq!(PrintPieces::new(&source, true).run(0), None);
        let pieces = PrintPieces::with_header_stories(&source, None)
            .unwrap()
            .for_source(&source);
        assert_eq!(pieces.run(0), Some(1));
        assert!(pieces.is_source(&source));
        Rc::make_mut(&mut source).body = None;
        assert!(!pieces.is_source(&source));
    }

    #[test]
    fn print_pieces_count_direct_paragraph_properties_before_inheritance() {
        // Word 16.0.19127.20936. Vary the indent to prevent reuse of a
        // previous paragraph payload, and the flags to exercise alignment.
        let flags = [
            r#"<w:widowControl w:val="0"/>"#,
            r#"<w:adjustRightInd w:val="0"/>"#,
            r#"<w:snapToGrid w:val="0"/>"#,
            "<w:contextualSpacing/>",
            r#"<w:textAlignment w:val="baseline"/>"#,
            r#"<w:outlineLvl w:val="1"/>"#,
        ];
        let text = "春".repeat(128);
        for (step, expected) in [
            (1, [0, 9, 22, 35, 44, 48, 60, 74, 87]),
            (7, [0, 7, 20, 33, 44, 46, 59, 72, 85]),
        ] {
            let mut body = String::new();
            for i in 0..88 {
                body.push_str("<w:p><w:pPr>");
                for (j, flag) in flags.iter().enumerate() {
                    if j == 3 {
                        body.push_str(&format!(r#"<w:ind w:left="{}"/>"#, 33 + i % 26 * 12));
                    }
                    if ((i + 1) * step) & (1 << j) != 0 {
                        body.push_str(flag);
                    }
                }
                body.push_str(&format!(
                    "</w:pPr><w:r><w:t>春</w:t></w:r><w:r><w:t>{text}</w:t></w:r></w:p>"
                ));
            }
            let doc = source_document(&body);
            let pieces = PrintPieces::with_header_stories(&doc, None).unwrap();
            let cuts: Vec<_> = (0..88).filter(|&i| pieces.run(i) == Some(1)).collect();
            assert_eq!(cuts, expected);
        }
    }

    #[test]
    fn print_pieces_share_identical_character_formats_after_blank_paragraphs() {
        // Word 16.0.19127.20936, alternating the format before and
        // after an empty paragraph. Only matching successive marks merge.
        let font = r#"<w:rFonts w:ascii="ＭＳ 明朝" w:eastAsia="ＭＳ 明朝" w:hAnsi="ＭＳ 明朝"/>"#;
        let rpr = r#"<w:rPr><w:rFonts w:ascii="ＭＳ 明朝" w:eastAsia="ＭＳ 明朝" w:hAnsi="ＭＳ 明朝" w:hint="eastAsia"/><w:szCs w:val="21"/></w:rPr>"#;
        let text = format!(
            "<w:r>{rpr}<w:t>春</w:t></w:r><w:r>{rpr}<w:t>{}</w:t></w:r>",
            "春".repeat(128)
        );
        for (after, expected) in [
            (
                false,
                [0, 17, 46, 76, 98, 104, 133, 151, 163, 191, 205, 220],
            ),
            (true, [0, 17, 46, 56, 76, 104, 122, 133, 163, 188, 191, 220]),
        ] {
            let mut body = String::new();
            for i in 0..230 {
                let blank = i != 0 && i % 3 == 0;
                let size = if blank || i % 3 == if after { 1 } else { 2 } {
                    r#"<w:szCs w:val="21"/>"#
                } else {
                    r#"<w:sz w:val="22"/>"#
                };
                let runs = if blank { "" } else { &text };
                body.push_str(&format!(
                    "<w:p><w:pPr><w:rPr>{font}{size}</w:rPr></w:pPr>{runs}</w:p>"
                ));
            }
            let doc = source_document(&body);
            let pieces = PrintPieces::with_header_stories(&doc, None).unwrap();
            let cuts: Vec<_> = (0..230).filter(|&i| pieces.run(i) == Some(1)).collect();
            assert_eq!(cuts, expected);
        }
    }

    #[test]
    fn print_pieces_track_justification_and_a_run_spanning_a_text_page() {
        let make_run = |len: usize| {
            let text = "春".repeat(len);
            format!(
                r#"<w:r><w:rPr><w:rFonts w:ascii="ＭＳ 明朝" w:eastAsia="ＭＳ 明朝" w:hAnsi="ＭＳ 明朝" w:hint="eastAsia"/><w:sz w:val="21"/><w:szCs w:val="21"/><w:lang w:val="en-US" w:eastAsia="ja-JP"/></w:rPr><w:t>{text}</w:t></w:r>"#
            )
        };
        for (split, expected) in [
            (5, &[0, 28, 47, 56, 84, 93, 112, 140][..]),
            (24, &[1, 28, 47, 56, 93, 112][..]),
        ] {
            let para = format!(
                r#"<w:p><w:pPr><w:widowControl w:val="0"/><w:autoSpaceDE w:val="0"/><w:autoSpaceDN w:val="0"/><w:adjustRightInd w:val="0"/><w:snapToGrid w:val="0"/><w:spacing w:line="300" w:lineRule="exact"/><w:jc w:val="both"/></w:pPr>{}{}</w:p>"#,
                make_run(split),
                make_run(137 - split),
            );
            let data = build_docx_with_body(&para.repeat(160));
            let doc = futures::executor::block_on(WordDocument::load(&data, &Options::default()))
                .unwrap();
            let pieces = PrintPieces::new(doc.document.as_ref().unwrap(), true);
            // Each index is a paragraph in which Windows Word starts a
            // new text matrix at the second identically formatted run.
            let cuts: Vec<_> = (0..160).filter(|&i| pieces.run(i) == Some(1)).collect();
            assert_eq!(cuts, expected, "split at {split}");
        }
    }

    #[test]
    fn print_pieces_resume_after_paragraph_and_character_pages() {
        let runs = concat!(
            r#"<w:r><w:rPr><w:rFonts w:ascii="ＭＳ 明朝" w:eastAsia="ＭＳ 明朝" "#,
            r#"w:hAnsi="ＭＳ 明朝" w:hint="eastAsia"/><w:sz w:val="21"/></w:rPr>"#,
            "<w:t>春</w:t></w:r>"
        )
        .repeat(43);
        let para = format!(
            r#"<w:p><w:pPr><w:jc w:val="left"/><w:spacing w:line="286" w:lineRule="exact" w:after="0"/></w:pPr>{runs}</w:p>"#
        );
        let data = build_docx_with_body(&para.repeat(80));
        let doc =
            futures::executor::block_on(WordDocument::load(&data, &Options::default())).unwrap();
        let document = doc.document.as_ref().unwrap();
        let starts = |printing| {
            let pieces = PrintPieces::new(document, printing);
            (0..80)
                .filter_map(|i| pieces.run(i).map(|run| (i, run)))
                .collect::<Vec<_>>()
        };
        // Word starts new records at CP 254, 1277, 2300 and 2555.
        assert_eq!(starts(true), [(5, 34), (29, 1), (52, 12), (58, 3)]);
        assert_eq!(starts(false), [(5, 34)]);
    }
}
