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

// An inner table starts its own row/cell/block numbering but consumes the
// same print records as its parent. Identify each by its source table, as
// in nested autofit. The key is only compared within the source document
// and never dereferenced. Empty cuts allow adjacent equal spans to join.
pub(super) type CellPieces =
    std::collections::BTreeMap<(*const crate::document::Table, [usize; 3]), Vec<usize>>;

#[derive(Debug, Default, Clone)]
pub(crate) struct PrintPieces {
    source: std::rc::Weak<Document>,
    opening: Option<(usize, usize)>,
    following: Vec<(usize, usize)>,
    pub(super) tables: std::collections::BTreeMap<usize, std::rc::Rc<CellPieces>>,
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
        Self::for_paint(document, printing, None, None)
    }
    pub(super) fn for_paint(
        document: &Document,
        printing: bool,
        styles: Option<&crate::styles::StylesPart>,
        numbering: Option<&crate::numbering::NumberingPart>,
    ) -> Self {
        // Only a Windows print pass needs the later text pieces. Avoid
        // scanning the entire story during interactive layout.
        if printing {
            if let Some(pieces) = Self::with_stories(document, styles, numbering, false, |_| None) {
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
    fn append_section_properties(&mut self, positions: usize) {
        if positions == 0 {
            return;
        }
        // The section payload never continues on the next text page.
        if self.free < positions {
            self.free = TEXT_PAGE;
            self.pending = false;
        }
        // A section record is written once. Only a text run needs room
        // for the copy that would force an early split on a pending page.
        self.consume(positions);
    }

    fn append(&mut self, len: usize) -> bool {
        // A run needs space for a second copy while Word appends it.
        // Once allocated, subsequent text pages share one leading unit.
        let split = self.pending && 2 * len >= self.free;
        if split {
            self.free = TEXT_PAGE + 1;
            self.pending = false;
        }
        self.consume(len);
        split
    }

    fn consume(&mut self, len: usize) {
        // A single run may occupy many consecutive text pages. The
        // start of a new piece is still the start of that run.
        self.free = if len >= self.free {
            TEXT_PAGE - (len - self.free) % TEXT_PAGE
        } else {
            self.free - len
        };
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
    fn print_pieces_preserve_cell_and_row_format_boundaries_in_byte_offsets() {
        let fmt = r#"<w:rPr><w:rFonts w:ascii="Cambria" w:hAnsi="Cambria" w:eastAsia="Cambria" w:cs="Cambria"/><w:sz w:val="18"/></w:rPr>"#;
        for (first, rest, expected) in [
            ("qq", "k".repeat(76), vec![2, 13, 24, 30]),
            ("森森", "空".repeat(42), vec![4, 14, 24]),
        ] {
            let p = format!(
                r#"<w:p><w:pPr><w:spacing w:line="233" w:lineRule="exact" w:before="0" w:after="0"/>{fmt}</w:pPr><w:r>{fmt}<w:t>{first}</w:t></w:r><w:r>{fmt}<w:t>{rest}</w:t></w:r></w:p>"#
            );
            let rows = format!("<w:tr><w:tc>{p}</w:tc></w:tr>").repeat(32);
            let doc = source_document(&format!("<w:tbl>{rows}</w:tbl>"));
            let pieces = PrintPieces::new(&doc, true);
            let cells = &pieces.tables[&0];
            assert_eq!(cells.len(), 32);
            let breaks = cells
                .iter()
                .filter(|(_, cuts)| !cuts.is_empty())
                .map(|((_, index), cuts)| {
                    assert_eq!(cuts, &[first.len()]);
                    index[0]
                })
                .collect::<Vec<_>>();
            assert_eq!(breaks, expected);
            assert!(PrintPieces::new(&doc, false).tables.is_empty());
        }
    }

    #[test]
    fn print_pieces_walk_nested_tables_in_body_order() {
        let p = "<w:p><w:r><w:t>森</w:t></w:r><w:r><w:t>空</w:t></w:r></w:p>";
        let table = |s: &str| format!("<w:tbl><w:tr><w:tc>{s}</w:tc></w:tr></w:tbl>");
        let outer = table(&format!("{p}{}{p}", table(p)));
        let doc = source_document(&format!("{outer}{}", table(p)));
        let pieces = PrintPieces::new(&doc, true);
        let body = doc.body.as_ref().unwrap();
        let parent = body.elements[0].as_table().unwrap();
        let child = parent.rows[0].cells[0].blocks[1].as_table().unwrap();
        let cuts = &pieces.tables[&0];
        assert_eq!(cuts.len(), 3);
        for (grid, block) in [(parent, 0), (child, 0), (parent, 2)] {
            assert!(cuts.contains_key(&(std::ptr::from_ref(grid), [0, 0, block])));
        }
        assert_eq!(pieces.tables[&1].len(), 1);
    }

    #[test]
    fn print_pieces_keep_automatic_and_omitted_table_widths_distinct() {
        let fmt = r#"<w:rPr><w:rFonts w:ascii="Cambria" w:hAnsi="Cambria" w:eastAsia="Cambria" w:cs="Cambria"/><w:sz w:val="18"/></w:rPr>"#;
        let p = format!(
            r#"<w:p><w:pPr><w:spacing w:line="233" w:lineRule="exact" w:before="0" w:after="0"/>{fmt}</w:pPr><w:r>{fmt}<w:t>qq</w:t></w:r><w:r>{fmt}<w:t>{}</w:t></w:r></w:p>"#,
            "k".repeat(76)
        );
        let rows = format!("<w:tr><w:tc>{p}</w:tc></w:tr>").repeat(32);
        for (pr, expected) in [
            ("", [2, 13, 24, 30]),
            (r#"<w:tblW w:w="0" w:type="auto"/>"#, [2, 11, 22, 30]),
            (r#"<w:tblW w:w="4650" w:type="pct"/>"#, [2, 11, 22, 30]),
            (
                r#"<w:tblW w:w="9900" w:type="dxa"/><w:tblLayout w:type="fixed"/>"#,
                [2, 13, 24, 30],
            ),
        ] {
            let doc = source_document(&format!("<w:tbl><w:tblPr>{pr}</w:tblPr>{rows}</w:tbl>"));
            let data = PrintPieces::new(&doc, true);
            let breaks = data.tables[&0]
                .iter()
                .filter(|(_, cuts)| !cuts.is_empty())
                .map(|((_, index), _)| index[0])
                .collect::<Vec<_>>();
            assert_eq!(breaks, expected, "{pr}");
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
            (0, 4, 2, 102),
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
    fn print_pieces_include_odd_sized_gaps_between_styled_fields() {
        let field = r#"<w:p><w:hyperlink w:anchor="field"><w:r><w:rPr><w:b/></w:rPr><w:t>z</w:t></w:r></w:hyperlink></w:p>"#;
        let gap = "<w:p><w:r><w:t>mm</w:t></w:r></w:p>".repeat(3);
        let run = "<w:r><w:t>k</w:t></w:r>";
        let tail = format!("<w:p>{run}</w:p>").repeat(20);
        let probe = run.repeat(220);
        let doc = parse_body(
            &format!("{field}{gap}{field}{gap}{field}{tail}<w:p>{probe}</w:p>"),
            true,
        );
        // Each gap occupies nine units including its three paragraph
        // marks. Word includes eight of those units in the next field.
        assert_eq!(PrintPieces::new(&doc, true).run(29), Some(36));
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
    fn referenced_section_properties_stay_together_on_a_text_page() {
        for (free, pending, expected) in [
            (9, false, 239),
            (18, false, 1),
            (37, true, 20),
            (30, true, 13),
            (17, true, super::TEXT_PAGE),
            (16, true, 239),
        ] {
            let mut page = super::TextPage { free, pending };
            page.append_section_properties(17);
            assert_eq!(page.free, expected);
            assert_eq!(page.pending, pending && free >= 17);
        }
    }

    #[test]
    fn print_records_include_stories_at_the_section_reference() {
        let fmt = r#"<w:rPr><w:rFonts w:ascii="Cambria" w:eastAsia="Cambria" w:hAnsi="Cambria"/><w:sz w:val="18"/></w:rPr>"#;
        let prop = r#"<w:spacing w:line="223" w:lineRule="exact" w:after="0"/>"#;
        let refs = r#"<w:headerReference w:type="default" r:id="rStory0"/><w:footerReference w:type="default" r:id="rStory1"/>"#;
        let marker = format!("<w:p><w:pPr>{prop}<w:sectPr>{refs}</w:sectPr></w:pPr></w:p>");
        let line = format!(
            "<w:p><w:pPr>{prop}</w:pPr><w:r>{fmt}<w:t>q</w:t></w:r><w:r>{fmt}<w:t>{}</w:t></w:r></w:p>",
            "k".repeat(77)
        );
        let story = format!("<w:p><w:pPr>{prop}</w:pPr><w:r>{fmt}<w:t>XXX</w:t></w:r></w:p>");
        let doc = source_document(&(marker + &line.repeat(52)));
        for (count, expected) in [(1, vec![1, 13, 41]), (2, vec![1, 10, 38, 40])] {
            let part = source_document(&story.repeat(count));
            for header in [false, true] {
                let pieces = PrintPieces::with_stories(&doc, None, None, header, |id| {
                    assert!(matches!(id, "rStory0" | "rStory1"));
                    part.body.as_ref()
                })
                .unwrap();
                let actual: Vec<_> = (0..52).filter(|&i| pieces.run(i + 1) == Some(1)).collect();
                assert_eq!(actual, expected, "{count}, {header}");
            }
        }
    }

    #[test]
    fn print_pieces_count_the_source_width_of_footer_page_counters() {
        // Compare the last split and the first unsplit second run of a
        // two-run paragraph, after a section with a single footer story.
        let footer = r#"<w:ftr xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:p>"#;
        let marker = r#"<w:p><w:pPr><w:sectPr><w:footerReference w:type="default" r:id="rStory"/></w:sectPr></w:pPr></w:p>"#;
        let page = r#"<w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText xml:space="preserve"> PAGE </w:instrText></w:r><w:r><w:fldChar w:fldCharType="separate"/></w:r><w:r><w:t>1</w:t></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r>"#;
        let nocache = r#"<w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText xml:space="preserve"> PAGE </w:instrText></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r>"#;
        let simple = r#"<w:fldSimple w:instr=" PAGE "><w:r><w:t>1</w:t></w:r></w:fldSimple>"#;
        for (story, threshold) in [
            (page.to_owned(), 29),
            (nocache.to_owned(), 27),
            (simple.to_owned(), 29),
            (page.repeat(2), 39),
            (page.replace(">1<", ">12345<"), 33),
            (page.replace(" PAGE ", r#" PAGE \* MERGEFORMAT "#), 44),
            (
                page.replace(
                    " PAGE ",
                    r#" PA</w:instrText></w:r><w:r><w:instrText xml:space="preserve">GE "#,
                ),
                29,
            ),
        ] {
            let part = crate::parser::DocumentParser::new()
                .formatting_windows_counters(true)
                .marking_field_results(true)
                .parse_document_xml(&format!("{footer}{story}</w:p></w:ftr>"))
                .unwrap();
            for n in [threshold, threshold + 1] {
                let prefix = 8 + n % 2;
                let suffix = (256 - n - prefix) / 2;
                let doc = source_document(&format!(
                    "{marker}<w:p><w:r><w:t>{}</w:t></w:r><w:r><w:t>{}</w:t></w:r></w:p>",
                    "b".repeat(prefix),
                    "a".repeat(suffix)
                ));
                let pieces =
                    PrintPieces::with_stories(&doc, None, None, true, |_| part.body.as_ref())
                        .unwrap_or_default();
                assert_eq!(pieces.run(1), (n == threshold).then_some(1), "{story} {n}");
            }
        }
    }

    #[test]
    fn print_pieces_use_the_source_footer_before_spacing_defaults() {
        use jade_docx_reader::word_platform::{
            set_word_layout_platform, word_layout_platform, WordLayoutPlatform,
        };
        // Measured on Word 16.0.19127. Each of the 52 paragraphs after
        // the section contains one 'q' followed by 77 'k's in a second
        // run. Check which of those runs begin new EMF text records.
        let spacing = r#"<w:spacing w:line="223" w:lineRule="exact" w:after="0"/>"#;
        let run = |t: &str| {
            format!(
                r#"<w:r><w:rPr><w:rFonts w:ascii="Cambria" w:eastAsia="Cambria" w:hAnsi="Cambria"/><w:sz w:val="18"/></w:rPr><w:t>{t}</w:t></w:r>"#
            )
        };
        let rows = format!(
            r#"<w:p><w:pPr>{spacing}</w:pPr>{}{}</w:p>"#,
            run("q"),
            run(&"k".repeat(77))
        )
        .repeat(52);
        let w = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
        let rel = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
        let pkg = "http://schemas.openxmlformats.org/package/2006/relationships";
        let files = [
            ("[Content_Types].xml", r#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="xml" ContentType="application/xml"/><Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/></Types>"#.to_owned()),
            ("_rels/.rels",format!(r#"<Relationships xmlns="{pkg}"><Relationship Id="rDoc" Type="{rel}/officeDocument" Target="word/document.xml"/></Relationships>"#)),
            ("word/_rels/document.xml.rels",format!(r#"<Relationships xmlns="{pkg}"><Relationship Id="rStyle" Type="{rel}/styles" Target="styles.xml"/><Relationship Id="rSettings" Type="{rel}/settings" Target="settings.xml"/><Relationship Id="rStory" Type="{rel}/footer" Target="footer.xml"/></Relationships>"#)),
            ("word/settings.xml",format!(r#"<w:settings xmlns:w="{w}"><w:hdrShapeDefaults/></w:settings>"#)),
            ("word/styles.xml",format!(r#"<w:styles xmlns:w="{w}"><w:docDefaults><w:pPrDefault><w:pPr><w:spacing w:before="0" w:after="0" w:line="240" w:lineRule="auto"/></w:pPr></w:pPrDefault></w:docDefaults><w:style w:type="paragraph" w:default="1" w:styleId="Normal"><w:name w:val="Normal"/></w:style></w:styles>"#)),
            ("word/document.xml",format!(r#"<w:document xmlns:w="{w}" xmlns:r="{rel}"><w:body><w:p><w:pPr>{spacing}<w:sectPr><w:footerReference w:type="default" r:id="rStory"/></w:sectPr></w:pPr>{}</w:p>{rows}<w:sectPr/></w:body></w:document>"#,run("Z"))),
            ("word/footer.xml",format!(r#"<w:ftr xmlns:w="{w}"><w:p><w:pPr>{spacing}</w:pPr><w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText xml:space="preserve"> PAGE </w:instrText></w:r><w:r><w:fldChar w:fldCharType="separate"/></w:r><w:r><w:t>1</w:t></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r></w:p></w:ftr>"#)),
        ].into_iter().map(|(k,v)|(k.to_owned(),v.into_bytes())).collect();
        let input = jade_docx_writer::write_docx(&files, &Default::default()).unwrap();
        let platform = word_layout_platform();
        set_word_layout_platform(WordLayoutPlatform::Windows);
        let result = futures::executor::block_on(WordDocument::load_for_initial_render(
            &input,
            &crate::Options::default(),
        ));
        set_word_layout_platform(platform);
        let doc = result.unwrap();
        let pieces = doc
            .initial_print_pieces
            .as_ref()
            .expect("source boundaries");
        let splits: Vec<_> = (0..52).filter(|i| pieces.run(i + 1) == Some(1)).collect();
        assert_eq!(splits, [1, 16, 40, 43]);
    }

    #[test]
    fn print_records_include_section_numbering_and_grid_bytes() {
        for (section, total) in [
            (r#"<w:pgNumType w:fmt="decimal"/>"#, 1usize),
            (r#"<w:pgNumType w:start="0"/>"#, 4),
            (r#"<w:pgNumType w:start="1"/>"#, 9),
            (r#"<w:pgNumType w:start="2"/>"#, 9),
            (r#"<w:pgNumType w:start="14" w:fmt="upperRoman"/>"#, 10),
            (r#"<w:docGrid w:linePitch="277" w:charSpace="1768"/>"#, 7),
            (
                r#"<w:docGrid w:type="linesAndChars" w:linePitch="277" w:charSpace="0"/>"#,
                6,
            ),
            (r#"<w:type w:val="continuous"/><w:titlePg/>"#, 5),
        ] {
            for header in [false, true] {
                let used = total + usize::from(header) * 16;
                let prefix = 8 + used % 2;
                let threshold = (256 - used - prefix) / 2;
                for length in [threshold - 1, threshold] {
                    let body=format!(
                        "<w:p><w:pPr><w:sectPr>{section}</w:sectPr></w:pPr></w:p><w:p><w:r><w:t>{}</w:t></w:r><w:r><w:t>{}</w:t></w:r></w:p>",
                        "b".repeat(prefix),"a".repeat(length)
                    );
                    let doc = source_document(&body);
                    let pieces = PrintPieces::body_pieces(&doc, None, header).unwrap_or_default();
                    assert_eq!(
                        pieces.run(1),
                        (length == threshold).then_some(1),
                        "{section} {header}"
                    );
                }
            }
        }
    }

    #[test]
    fn note_references_change_the_print_boundaries_of_following_paragraphs() {
        let fmt = r#"<w:rPr><w:rFonts w:ascii="Cambria" w:eastAsia="Cambria" w:hAnsi="Cambria"/><w:sz w:val="18"/></w:rPr>"#;
        let spacing = r#"<w:pPr><w:spacing w:line="223" w:lineRule="exact" w:after="0"/></w:pPr>"#;
        let tail = format!(
            "<w:p>{spacing}<w:r>{fmt}<w:t>q</w:t></w:r><w:r>{fmt}<w:t>{}</w:t></w:r></w:p>",
            "k".repeat(77)
        )
        .repeat(52);
        let text = r#"<w:rPr><w:sz w:val="21"/><w:szCs w:val="21"/></w:rPr>"#;
        for note in ["footnoteReference", "endnoteReference"] {
            for (count, super_script, vary, expected) in [
                (1, false, false, vec![2, 26, 41]),
                (18, false, false, vec![0, 2, 4, 33, 49]),
                (18, true, false, vec![0, 5, 33, 48]),
                (10, true, true, vec![1, 4, 28]),
                (22, true, true, vec![0, 3, 21, 50]),
            ] {
                let mut prefix = String::new();
                for i in 1..=count {
                    let size = if vary { 14 + i } else { 21 };
                    let baseline = if super_script {
                        r#"<w:vertAlign w:val="superscript"/>"#
                    } else {
                        ""
                    };
                    let reference = format!(
                        r#"<w:r><w:rPr><w:sz w:val="{size}"/><w:szCs w:val="21"/>{baseline}</w:rPr><w:{note} w:id="{i}"/></w:r>"#
                    );
                    prefix.push_str(&format!("<w:p><w:pPr>{text}</w:pPr><w:r>{text}<w:t>Qxy</w:t></w:r>{reference}<w:r>{text}<w:t>WV</w:t></w:r></w:p><w:p><w:pPr>{text}</w:pPr></w:p>"));
                }
                let doc = source_document(&format!("{prefix}{tail}"));
                let pieces = PrintPieces::new(&doc, true);
                let actual: Vec<_> = (0..52)
                    .filter(|&i| pieces.run(i + 2 * count) == Some(1))
                    .collect();
                assert_eq!(
                    actual, expected,
                    "{note} count={count} superscript={super_script} vary={vary}"
                );
            }
        }
    }

    #[test]
    fn row_formatting_moves_print_boundaries_in_following_body_text() {
        let fmt = r#"<w:rPr><w:rFonts w:ascii="Cambria" w:eastAsia="Cambria" w:hAnsi="Cambria"/><w:sz w:val="18"/></w:rPr>"#;
        let spacing = r#"<w:pPr><w:spacing w:line="223" w:lineRule="exact" w:after="0"/></w:pPr>"#;
        let prefix = format!(
            r#"<w:p><w:pPr><w:pStyle w:val="Leaf"/></w:pPr><w:r>{fmt}<w:t>B</w:t></w:r></w:p>"#
        );
        let cell = format!(
            r#"<w:tc><w:tcPr><w:tcW w:w="4392" w:type="dxa"/></w:tcPr><w:p>{spacing}<w:r>{fmt}<w:t>{}</w:t></w:r></w:p></w:tc>"#,
            "Z".repeat(17)
        );
        let tail = format!(
            "<w:p>{spacing}<w:r>{fmt}<w:t>q</w:t></w:r><w:r>{fmt}<w:t>{}</w:t></w:r></w:p>",
            "k".repeat(77)
        )
        .repeat(52);
        // Indices of split runs from Windows Word, relative to the first
        // paragraph after the table. None of the visible text changes.
        for (style, expected) in [
            ("TableGrid", vec![1, 20, 45, 50]),
            ("TableNormal", vec![1, 19, 47, 49]),
            ("", vec![1, 19, 47]),
        ] {
            let name = if style.is_empty() {
                String::new()
            } else {
                format!(r#"<w:tblStyle w:val="{style}"/>"#)
            };
            let doc = source_document(&format!(
                r#"{prefix}<w:tbl><w:tblPr>{name}<w:tblW w:w="8784" w:type="dxa"/><w:tblLayout w:type="fixed"/></w:tblPr><w:tblGrid><w:gridCol w:w="4392"/><w:gridCol w:w="4392"/></w:tblGrid><w:tr>{cell}{cell}</w:tr></w:tbl>{tail}"#
            ));
            let pieces = PrintPieces::new(&doc, true);
            let actual: Vec<_> = (0..52).filter(|&i| pieces.run(i + 2) == Some(1)).collect();
            assert_eq!(actual, expected, "{style}");
        }
    }

    #[test]
    fn print_pieces_resume_after_styled_cells_with_header_stories() {
        let fmt = r#"<w:rPr><w:rFonts w:ascii="Cambria" w:eastAsia="Cambria" w:hAnsi="Cambria"/><w:sz w:val="18"/></w:rPr>"#;
        let line = r#"<w:spacing w:line="223" w:lineRule="exact" w:after="0"/>"#;
        let row = |n: usize| {
            format!("<w:p><w:pPr>{line}</w:pPr><w:r>{fmt}<w:t>{}</w:t></w:r><w:r>{fmt}<w:t>{}</w:t></w:r></w:p>","q".repeat(n),"k".repeat(78-n))
        };
        let cell = format!(
            r#"<w:tc><w:p><w:pPr><w:pStyle w:val="Leaf"/>{line}</w:pPr><w:r>{fmt}<w:t>{}</w:t></w:r></w:p></w:tc>"#,
            "Z".repeat(17)
        );
        for (prefix, n, expected) in [
            (String::new(), 5, vec![2, 17, 46]),
            (
                format!("<w:tbl><w:tr>{cell}</w:tr></w:tbl>"),
                1,
                vec![1, 9, 37, 42],
            ),
            (
                format!(
                    "<w:tbl>{}</w:tbl>",
                    format!("<w:tr>{}</w:tr>", cell.repeat(3)).repeat(4)
                ),
                5,
                vec![0, 18, 46],
            ),
        ] {
            let start = usize::from(!prefix.is_empty());
            let doc = source_document(&(prefix + &row(n).repeat(52)));
            let pieces = PrintPieces::with_header_stories(&doc, None).unwrap();
            let actual: Vec<_> = (0..52)
                .filter(|&i| pieces.run(i + start) == Some(1))
                .collect();
            assert_eq!(actual, expected);
        }
    }

    #[test]
    fn windows_group_shapes_keep_source_order_and_reserve_their_story_marks() {
        use jade_docx_reader::document::{GroupedStory, RunGroupShape, RunImage, RunShapeGroup};
        // Word 16.0.19127.20936. Swapping the end lengths in an asymmetric
        // group changes where the suffix first breaks into print records.
        let font = r#"<w:rFonts w:ascii="Cambria" w:eastAsia="Cambria" w:hAnsi="Cambria"/><w:sz w:val="18"/>"#;
        let pr = r#"<w:pPr><w:spacing w:line="223" w:lineRule="exact" w:after="0"/></w:pPr>"#;
        let paragraph = |n| format!("<w:p><w:r><w:t>{}</w:t></w:r></w:p>", "m".repeat(n));
        let patterns: &[(usize, &[usize], &[usize])] = &[
            (19, &[2, 44, 3], &[1, 6, 34, 36]),
            (19, &[2, 136, 3], &[7, 35]),
            (17, &[2, 147, 27], &[6, 34, 36]),
            (17, &[29, 139, 2], &[7, 35]),
            (17, &[2, 12, 133, 42], &[3, 31, 34]),
        ];
        let run = |s: &str| format!("<w:r><w:rPr>{font}</w:rPr><w:t>{s}</w:t></w:r>");
        let suffix = format!(
            "<w:p>{pr}{}{}</w:p>",
            run(&"q".repeat(11)),
            run(&"k".repeat(67))
        )
        .repeat(52);
        let styles=crate::styles::StylesPart::from_xml(r#"<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
            <w:style w:type="paragraph" w:default="1" w:styleId="Normal"><w:name w:val="Normal"/><w:pPr><w:spacing w:after="160" w:line="259" w:lineRule="auto"/></w:pPr></w:style>
        </w:styles>"#).unwrap();
        for &(lead, sizes, expected) in patterns {
            let mut doc = source_document(&format!("{}{}{suffix}", paragraph(lead), paragraph(1)));
            let children = sizes
                .iter()
                .map(|&size| RunGroupShape {
                    blocks: GroupedStory(source_document(&paragraph(size)).body.unwrap().elements),
                    ..Default::default()
                })
                .collect();
            let anchor = &mut doc.body.as_mut().unwrap().elements[1]
                .as_paragraph_mut()
                .unwrap()
                .runs[0];
            anchor.text.clear();
            anchor.image = Some(RunImage {
                shape_group: Some(RunShapeGroup {
                    children,
                    ..Default::default()
                }),
                ..Default::default()
            });
            let pieces = PrintPieces::with_header_stories(&doc, Some(&styles)).unwrap();
            let actual: Vec<_> = (0..52).filter(|i| pieces.run(i + 2) == Some(1)).collect();
            assert_eq!(actual, expected, "{sizes:?}");
        }
    }

    #[test]
    fn text_box_paragraphs_shift_the_following_print_records() {
        use crate::document::RunTextBox;
        let font = r#"<w:rFonts w:ascii="Cambria" w:eastAsia="Cambria" w:hAnsi="Cambria"/><w:sz w:val="18"/>"#;
        let pr = r#"<w:pPr><w:spacing w:line="223" w:lineRule="exact" w:after="0"/></w:pPr>"#;
        let run = |text: &str, extra: &str| {
            format!("<w:r><w:rPr>{font}{extra}</w:rPr><w:t>{text}</w:t></w:r>")
        };
        let line = format!(
            "<w:p>{pr}{}{}</w:p>",
            run("q", ""),
            run(&"k".repeat(77), "")
        )
        .repeat(52);
        let first = format!("<w:p>{pr}<w:r><w:t>!</w:t></w:r></w:p>").repeat(2);
        for (inside, expected) in [
            (run("VVVVVVVVVVVV", ""), vec![1, 7, 35, 37]),
            (run("VVVVVVVVVVVV", "<w:b/>"), vec![1, 7, 31, 36]),
            (
                run("V", "") + &run("VVVVVVVVVVV", "<w:b/>"),
                vec![1, 7, 29, 37],
            ),
            (String::new(), vec![1, 7, 36]),
        ] {
            let mut doc = source_document(&format!("{first}{line}"));
            for entry in &mut doc.body.as_mut().unwrap().elements[..2] {
                let blocks = source_document(&format!("<w:p>{pr}{inside}</w:p>").repeat(2))
                    .body
                    .unwrap()
                    .elements;
                let run = &mut entry.as_paragraph_mut().unwrap().runs[0];
                run.text.clear();
                run.text_box = Some(RunTextBox {
                    blocks,
                    ..Default::default()
                });
            }
            let pieces = PrintPieces::with_header_stories(&doc, None).unwrap();
            let actual: Vec<_> = (0..52).filter(|&i| pieces.run(i + 2) == Some(1)).collect();
            assert_eq!(actual, expected);
        }
    }

    #[test]
    fn editing_placeholders_in_textless_shapes_do_not_start_a_print_story() {
        use crate::document::{ParagraphProperties, Spacing};
        let drawing = r#"<w:r><w:drawing xmlns:wp="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing" xmlns:wps="http://schemas.microsoft.com/office/word/2010/wordprocessingShape" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"><wp:inline><wp:extent cx="97800" cy="101600"/><wp:docPr id="1" name="Box"/><a:graphic><a:graphicData uri="http://schemas.microsoft.com/office/word/2010/wordprocessingShape"><wps:wsp><wps:cNvSpPr txBox="0"/><wps:spPr><a:prstGeom prst="rect"><a:avLst/></a:prstGeom></wps:spPr><wps:bodyPr/></wps:wsp></a:graphicData></a:graphic></wp:inline></w:drawing></w:r>"#;
        let blank_story = drawing.replace("txBox=\"0\"", "txBox=\"1\"").replace(
            "</wps:spPr>",
            "</wps:spPr><wps:txbx><w:txbxContent><w:p/></w:txbxContent></wps:txbx>",
        );
        for (shape, count, limit) in [
            (drawing, 1, 123),
            (drawing, 2, 122),
            (blank_story.as_str(), 1, 122),
            (blank_story.as_str(), 2, 119),
        ] {
            let boxes = format!("<w:p>{shape}</w:p>").repeat(count);
            for len in [limit - 1, limit] {
                let body = format!(
                    "{boxes}<w:p><w:r><w:t>bbbbbbbb</w:t></w:r><w:r><w:t>{}</w:t></w:r></w:p>",
                    "a".repeat(len)
                );
                let mut file = WordDocument::from_document(source_document(&body));
                let doc = std::rc::Rc::make_mut(file.document.as_mut().unwrap());
                for block in &mut doc.body.as_mut().unwrap().elements[..count] {
                    let shape = block.as_paragraph_mut().unwrap().runs[0]
                        .text_box
                        .as_mut()
                        .unwrap();
                    let blank = shape.blocks[0].as_paragraph_mut().unwrap();
                    blank.properties = Some(ParagraphProperties {
                        spacing: Some(Spacing {
                            before: Some(0.),
                            after: Some(0.),
                            line: Some(1.),
                            line_rule: Some("auto".into()),
                            ..Default::default()
                        }),
                        ..Default::default()
                    });
                }
                assert_eq!(
                    PrintPieces::new(doc, true).run(count),
                    (len == limit).then_some(1)
                );
            }
        }
    }

    #[test]
    fn print_pieces_follow_a_drawing_and_text_on_the_same_line() {
        use crate::document::{RunImage, RunImageKind, RunImageLayout};
        let fmt = r#"<w:rPr><w:rFonts w:ascii="Cambria" w:eastAsia="Cambria" w:hAnsi="Cambria"/><w:sz w:val="18"/></w:rPr>"#;
        let pr = r#"<w:pPr><w:spacing w:line="223" w:lineRule="exact" w:after="0"/></w:pPr>"#;
        let body = format!(
            "<w:p>{pr}<w:r>{fmt}<w:t>q</w:t></w:r><w:r>{fmt}<w:t>{}</w:t></w:r></w:p>",
            "k".repeat(77)
        )
        .repeat(52);
        for kind in [RunImageKind::Inline, RunImageKind::Floating] {
            let head =
                format!("<w:p>{pr}<w:r><w:t>!</w:t></w:r><w:r>{fmt}<w:t>VVVVV</w:t></w:r></w:p>")
                    .repeat(2);
            let mut doc = source_document(&(head + &body));
            for entry in &mut doc.body.as_mut().unwrap().elements[..2] {
                let run = &mut entry.as_paragraph_mut().unwrap().runs[0];
                run.text.clear();
                run.image = Some(RunImage {
                    layout: RunImageLayout {
                        kind,
                        ..Default::default()
                    },
                    ..Default::default()
                });
            }
            let pieces = PrintPieces::with_header_stories(&doc, None).unwrap();
            let actual: Vec<_> = (0..52).filter(|&i| pieces.run(i + 2) == Some(1)).collect();
            assert_eq!(actual, [1, 16, 37, 45]);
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
