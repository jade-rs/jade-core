//! Physical Windows text pieces in the main text story.
//!
//! Word can coalesce adjacent runs, but the first character in a new
//! backing piece gets a fresh text matrix. The 256 UTF-16 unit text pages
//! stay contiguous until a formatting page is allocated between them.
//! Page sizes here follow the Windows Word captures. They concern storage
//! of the input string, so the line wrap and the PDF advances are unchanged.

use super::{Document, RunProperties};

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

    #[cfg(test)]
    fn new(document: &Document, printing: bool) -> Self {
        Self::for_paint(document, printing, None)
    }

    pub(super) fn for_paint(
        document: &Document,
        printing: bool,
        styles: Option<&crate::styles::StylesPart>,
    ) -> Self {
        // Only a Windows print pass needs the later text pieces. Avoid
        // scanning the entire story during interactive layout.
        if printing {
            if let Some(pieces) = Self::body_pieces(document, styles, false) {
                return pieces;
            }
        }
        Self {
            opening: super::opening_print_record(document),
            ..Self::default()
        }
    }

    pub(super) fn run(&self, element: usize) -> Option<usize> {
        self.run_from(element, 0)
    }

    /// Multiple formatting pages can fill before a long paragraph ends.
    pub(super) fn run_from(&self, element: usize, from: usize) -> Option<usize> {
        if let Some((block, index)) = self.opening {
            return (block == element && index >= from).then_some(index);
        }
        if self.following.is_empty() {
            return None;
        }
        let pos = self.following.partition_point(|&key| key < (element, from));
        let &(block, run) = self.following.get(pos)?;
        (block == element).then_some(run)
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
        parse_body(body, false)
    }

    fn parse_body(body: &str, mark_fields: bool) -> crate::document::Document {
        let xml = format!(
            r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>{body}</w:body></w:document>"#
        );
        crate::parser::DocumentParser::new()
            .marking_field_results(mark_fields)
            .parse_document_xml(&xml)
            .unwrap()
    }

    #[test]
    fn print_pieces_return_all_record_starts_in_source_order() {
        let pieces = PrintPieces {
            following: vec![(3, 2), (3, 5), (5, 1)],
            ..Default::default()
        };
        assert_eq!(pieces.run(3), Some(2));
        assert_eq!(pieces.run_from(3, 3), Some(5));
        assert_eq!(pieces.run_from(3, 6), None);
        assert_eq!(pieces.run(4), None);
        assert_eq!(pieces.run(5), Some(1));
    }

    #[test]
    fn print_pieces_do_not_extend_the_opening_piece_through_a_hyperlink() {
        let lead = r#"<w:r><w:t>z</w:t></w:r>"#;
        let link = format!(r#"<w:hyperlink w:anchor="field">{lead}</w:hyperlink>"#);
        for (first, expected) in [(lead, Some(1)), (link.as_str(), None)] {
            let body = format!(
                "<w:p>{first}</w:p><w:p><w:r><w:t>bbbbbbbb</w:t></w:r><w:r><w:t>{}</w:t></w:r></w:p>",
                "a".repeat(150)
            );
            let doc = source_document(&body);
            assert_eq!(PrintPieces::new(&doc, true).run(1), expected);
        }
    }

    #[test]
    fn print_pieces_resume_internal_fields_across_plain_paragraphs() {
        let p = |content: &str| {
            format!(
                r#"<w:p><w:pPr><w:spacing w:line="245" w:lineRule="exact" w:after="0"/></w:pPr>{content}</w:p>"#
            )
        };
        let run = "<w:r><w:t>k</w:t></w:r>";
        let link = p(&format!(
            r#"<w:hyperlink w:anchor="field">{run}</w:hyperlink>"#
        ));
        let probe = p(&run.repeat(220));
        for (before, between, count, expected) in [
            (0, 0, 1, 164),
            (4, 0, 1, 172),
            (0, 0, 2, 102),
            (0, 4, 2, 110),
        ] {
            let mut body = p(run).repeat(before);
            body.push_str(&link);
            body.push_str(&p(run).repeat(between));
            if count == 2 {
                body.push_str(&link);
            }
            body.push_str(&p(run).repeat(29 - count - before - between));
            body.push_str(&probe);
            let doc = source_document(&body);
            assert_eq!(PrintPieces::new(&doc, true).run(29), Some(expected));
            // Windows also marks link text as a field result before
            // resolving the local target. Neither adds a text character.
            let mut doc = parse_body(&body, true);
            for element in &mut doc.body.as_mut().unwrap().elements {
                for run in &mut element.as_paragraph_mut().unwrap().runs {
                    if let Some(link) = &mut run.hyperlink {
                        link.target_mode = Some("Internal".into());
                    }
                }
            }
            assert_eq!(PrintPieces::new(&doc, true).run(29), Some(expected));
            let link = &mut doc.body.as_mut().unwrap().elements[before]
                .as_paragraph_mut()
                .unwrap()
                .runs[0];
            assert!(link.is_in_field_result());
            // A distinct print boundary remains a real control.
            link.text_controls.as_mut().unwrap().starts_print_record = true;
            assert_eq!(PrintPieces::new(&doc, true).run(29), None);
        }
    }

    #[test]
    fn print_pieces_follow_section_data_stored_after_the_mark() {
        // Word 16.0.19127.20936. A4 and the four margins occupy six
        // property records. An explicit next-page break is the default.
        let page = r#"<w:pgSz w:w="11906" w:h="16838"/><w:pgMar w:top="900" w:right="750" w:bottom="900" w:left="1350"/>"#;
        for (kind, sections, lead, threshold) in [
            ("nextPage", 1, "", 117),
            ("continuous", 1, "", 116),
            ("continuous", 1, "fghij", 114),
            ("continuous", 2, "", 108),
        ] {
            let prefix = format!(
                r#"<w:p><w:pPr><w:sectPr><w:type w:val="{kind}"/>{page}</w:sectPr></w:pPr><w:r><w:t>{lead}</w:t></w:r></w:p>"#
            ).repeat(sections);
            for len in [threshold - 1, threshold] {
                let body = format!(
                    "{prefix}<w:p><w:r><w:t>bbbbbbbb</w:t></w:r><w:r><w:t>{}</w:t></w:r></w:p>",
                    "a".repeat(len)
                );
                let doc = source_document(&body);
                let pieces = PrintPieces::new(&doc, true);
                assert_eq!(
                    pieces.run(sections),
                    (len == threshold).then_some(1),
                    "{kind} {sections} {lead} {len}"
                );
            }
        }
    }

    #[test]
    fn print_pieces_count_empty_cells_and_row_ends_separately() {
        // Word 16.0.19127.20936. The first text run has eight characters.
        // With one cell and one row end, the next run starts a new piece
        // at 123 characters. Two identical rows reduce the threshold to 122.
        for (rows, threshold) in [(1, 123), (2, 122)] {
            let grid = "<w:tr><w:tc><w:p/></w:tc></w:tr>".repeat(rows);
            for len in [threshold - 1, threshold] {
                let body = format!(
                    "<w:tbl>{grid}</w:tbl><w:p><w:r><w:t>bbbbbbbb</w:t></w:r><w:r><w:t>{}</w:t></w:r></w:p>",
                    "a".repeat(len)
                );
                let doc = source_document(&body);
                let pieces = PrintPieces::new(&doc, true);
                assert_eq!(pieces.run(1), (len == threshold).then_some(1));
            }
        }
    }

    #[test]
    fn print_pieces_follow_paragraph_format_pages_even_in_short_documents() {
        for (auto, second) in [(0, 10), (1, 11)] {
            let body: String = (0..16)
                .map(|i| format!(
                    r#"<w:p><w:pPr><w:widowControl w:val="0"/><w:autoSpaceDE w:val="{auto}"/><w:autoSpaceDN w:val="{auto}"/><w:spacing w:before="0" w:after="0" w:line="360" w:lineRule="exact"/><w:ind w:left="{}"/><w:jc w:val="both"/></w:pPr><w:r><w:t>春春春春春春</w:t></w:r><w:r><w:t>{}</w:t></w:r></w:p>"#,
                    800 + i,
                    "夏".repeat(33)
                ))
                .collect();
            let doc = source_document(&body);
            let pieces = PrintPieces::new(&doc, true);
            let starts: Vec<_> = (0..16).filter(|&i| pieces.run(i) == Some(1)).collect();
            assert_eq!(starts, [5, second], "automatic spacing {auto}");
        }
    }

    #[test]
    fn print_pieces_close_a_span_only_when_direct_character_format_changes() {
        let mut body = String::new();
        let run = |len: usize, spacing: usize| {
            let text = "春".repeat(len);
            format!(
                r#"<w:r><w:rPr><w:rFonts w:ascii="ＭＳ 明朝" w:eastAsia="ＭＳ 明朝" w:hAnsi="ＭＳ 明朝" w:hint="eastAsia"/><w:sz w:val="18"/><w:szCs w:val="18"/><w:kern w:val="2"/><w:lang w:val="en-US" w:eastAsia="ja-JP"/><w:spacing w:val="{spacing}"/></w:rPr><w:t>{text}</w:t></w:r>"#
            )
        };
        for index in 0..84 {
            let spacing = 1 + (index / 3) % 9;
            body.push_str(&format!(
                r#"<w:p><w:pPr><w:snapToGrid w:val="0"/><w:spacing w:after="0" w:line="400" w:lineRule="exact"/><w:ind w:left="720" w:hanging="766"/></w:pPr>{}{}{}</w:p>"#,
                run(3 + index % 4, spacing + 1),
                run(5 + index % 5, spacing),
                run(9, spacing),
            ));
        }
        let document = source_document(&body);
        let pieces = PrintPieces::new(&document, true);
        // The first run already differs in tracking. These are the three
        // additional text matrices between equally formatted runs in Word.
        let starts: Vec<_> = (0..84).filter(|&i| pieces.run(i) == Some(2)).collect();
        assert_eq!(starts, [11, 45, 80]);
    }

    #[test]
    fn print_pieces_close_the_last_highlight_at_the_paragraph_mark() {
        // In the Windows capture the 43rd paragraph mark fills the page.
        // Moving its split one character later changes five later records.
        let mut body = String::new();
        let run = |len: usize, color: &str| {
            let text = "春".repeat(len);
            format!(
                r#"<w:r><w:rPr><w:rFonts w:ascii="ＭＳ 明朝" w:eastAsia="ＭＳ 明朝" w:hAnsi="ＭＳ 明朝" w:hint="eastAsia"/><w:sz w:val="18"/><w:szCs w:val="18"/><w:kern w:val="2"/><w:lang w:val="en-US" w:eastAsia="ja-JP"/><w:spacing w:val="1"/><w:highlight w:val="{color}"/></w:rPr><w:t>{text}</w:t></w:r>"#
            )
        };
        for index in 0..84 {
            body.push_str(&format!(
                r#"<w:p><w:pPr><w:snapToGrid w:val="0"/><w:spacing w:after="0" w:line="400" w:lineRule="exact"/><w:ind w:left="720" w:hanging="766"/></w:pPr>{}{}{}</w:p>"#,
                run(3 + index % 4, ["yellow", "cyan", "green"][index % 3]),
                run(5 + index % 5, "magenta"),
                run(22, "magenta"),
            ));
        }
        let pieces = PrintPieces::new(&source_document(&body), true);
        let starts: Vec<_> = (0..84)
            .filter(|&i| pieces.run_from(i, 2) == Some(2))
            .collect();
        assert_eq!(starts, [6, 57, 64]);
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
