//! `PAGEREF` and `SECTION` results on a recording painter: a PAGEREF shows
//! the number its target's page displays, in that section's format; `\p`
//! keeps Word's saved relative text; a footer's SECTION names the section
//! supplying the page's chrome.

use super::recording_host::recording_renderer;
use super::*;
use crate::word_document::WordDocument;
use jade_painter::recording::{Op, RecordingPainter};
use std::io::Write;

const W: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
const R: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";

const GEOMETRY: &str = r#"<w:pgSz w:w="12240" w:h="15840"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440" w:header="720" w:footer="720" w:gutter="0"/>"#;

/// A `sectPr` sharing the footer `rF`, starting with `break_type`.
fn section_properties(break_type: &str, extra: &str) -> String {
    format!(
        r#"<w:sectPr><w:footerReference w:type="default" r:id="rF"/><w:type w:val="{break_type}"/>{GEOMETRY}{extra}</w:sectPr>"#
    )
}

/// A package of `body` and a footer holding `footer` (a paragraph's inner
/// XML).
fn package(body: &str, footer: &str) -> Vec<u8> {
    use zip::write::SimpleFileOptions;
    let parts = [
        (
            "[Content_Types].xml",
            r#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="xml" ContentType="application/xml"/><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/><Override PartName="/word/footer1.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.footer+xml"/></Types>"#.to_string(),
        ),
        (
            "_rels/.rels",
            format!(
                r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="{R}/officeDocument" Target="word/document.xml"/></Relationships>"#
            ),
        ),
        (
            "word/_rels/document.xml.rels",
            format!(
                r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rF" Type="{R}/footer" Target="footer1.xml"/></Relationships>"#
            ),
        ),
        (
            "word/document.xml",
            format!(
                r#"<w:document xmlns:w="{W}" xmlns:r="{R}"><w:body>{body}</w:body></w:document>"#
            ),
        ),
        (
            "word/footer1.xml",
            format!(r#"<w:ftr xmlns:w="{W}" xmlns:r="{R}"><w:p>{footer}</w:p></w:ftr>"#),
        ),
    ];
    let mut cursor = std::io::Cursor::new(Vec::new());
    {
        let mut zip = zip::ZipWriter::new(&mut cursor);
        let options = SimpleFileOptions::default();
        for (path, content) in parts {
            zip.start_file(path, options).expect("start entry");
            zip.write_all(content.as_bytes()).expect("write entry");
        }
        zip.finish().expect("finish package");
    }
    cursor.into_inner()
}

fn painted_text(renderer: &CanvasRenderer<RecordingPainter>) -> String {
    renderer
        .host
        .painter()
        .inner()
        .ops()
        .iter()
        .filter_map(|op| match op {
            // Paragraph and page-break marks are not field results.
            Op::FillText(text, _, _) if !matches!(text.as_str(), "\u{21b5}" | "\u{21d3}") => {
                Some(text.as_str())
            }
            _ => None,
        })
        .collect()
}

/// Prints `data`: renders it twice, as a view does once layout knows where a
/// forward reference's target lies, and returns the text the second render
/// painted. Word updates a PAGEREF where it prints.
fn render_twice(data: &[u8]) -> String {
    render_twice_for(data, true)
}

fn render_twice_for(data: &[u8], printing: bool) -> String {
    let word_doc =
        futures::executor::block_on(WordDocument::load(data, &Options::default())).expect("load");
    let document = word_doc.document.as_ref().expect("document");
    let mut renderer = recording_renderer();
    renderer.sync_word_document(&word_doc);
    renderer.set_spelling_export_mode(printing);
    renderer
        .render(document, &Options::default())
        .expect("first render");
    renderer.host.painter().inner().clear();
    renderer
        .render(document, &Options::default())
        .expect("second render");
    painted_text(&renderer)
}

/// Section 1 holds `field` between "[" and "]"; section 2, numbered by
/// `numbering`, holds the bookmark `target`.
fn forward_reference(field: &str, numbering: &str) -> Vec<u8> {
    let body = format!(
        r#"<w:p><w:r><w:t>[</w:t></w:r>{field}<w:r><w:t>]</w:t></w:r></w:p><w:p><w:pPr>{}</w:pPr></w:p><w:p><w:bookmarkStart w:id="0" w:name="target"/><w:r><w:t>T</w:t></w:r><w:bookmarkEnd w:id="0"/></w:p>{}"#,
        section_properties("nextPage", ""),
        section_properties("nextPage", numbering),
    );
    package(
        &body,
        r#"<w:r><w:t>F</w:t></w:r><w:fldSimple w:instr=" PAGE "><w:r><w:t>1</w:t></w:r></w:fldSimple>"#,
    )
}

/// Word shows the target page's displayed number: section 2 restarts at 1
/// in lower-case roman numerals, so physical page 2 shows "i".
#[test]
fn a_pageref_shows_the_roman_number_its_targets_section_displays() {
    let text = render_twice(&forward_reference(
        r#"<w:fldSimple w:instr=" PAGEREF target \h "><w:r><w:t>9</w:t></w:r></w:fldSimple>"#,
        r#"<w:pgNumType w:fmt="lowerRoman" w:start="1"/>"#,
    ));
    assert!(text.contains("[i]"), "{text:?}");
}

/// On screen Word shows what the file holds until the field is updated.
#[test]
fn a_pageref_shows_its_saved_result_on_screen() {
    let reference = |saved: &str| {
        forward_reference(
            &format!(
                r#"<w:fldSimple w:instr=" PAGEREF target \h "><w:r><w:t>{saved}</w:t></w:r></w:fldSimple>"#
            ),
            r#"<w:pgNumType w:start="5"/>"#,
        )
    };
    let text = render_twice_for(&reference("9"), false);
    assert!(text.contains("[9]"), "{text:?}");
    // With nothing saved the page is worked out.
    let text = render_twice_for(&reference(""), false);
    assert!(text.contains("[5]"), "{text:?}");
}

/// A restart applies without a format change.
#[test]
fn a_pageref_follows_its_targets_section_restart() {
    let text = render_twice(&forward_reference(
        r#"<w:fldSimple w:instr=" PAGEREF target "><w:r><w:t>9</w:t></w:r></w:fldSimple>"#,
        r#"<w:pgNumType w:start="5"/>"#,
    ));
    assert!(text.contains("[5]"), "{text:?}");
}

/// A section without `w:fmt` numbers in decimal: it does not take the
/// roman format of the section after it. Page 1's footer PAGE shows "1",
/// page 2's "i", and the PAGEREF on page 1 to page 2 shows "i".
#[test]
fn a_decimal_section_before_a_roman_one_keeps_decimal_numbers() {
    let text = render_twice(&forward_reference(
        r#"<w:fldSimple w:instr=" PAGEREF target "><w:r><w:t>9</w:t></w:r></w:fldSimple>"#,
        r#"<w:pgNumType w:fmt="lowerRoman" w:start="1"/>"#,
    ));
    assert_eq!(text, "[i]F1TFi");
}

/// A PAGEREF from a roman section back to a decimal one shows the decimal
/// number of the target's page.
#[test]
fn a_pageref_into_a_decimal_section_before_a_roman_one_is_decimal() {
    let body = format!(
        r#"<w:p><w:r><w:t>D</w:t></w:r></w:p><w:p><w:r><w:br w:type="page"/></w:r></w:p><w:p><w:bookmarkStart w:id="0" w:name="target"/><w:r><w:t>T</w:t></w:r><w:bookmarkEnd w:id="0"/></w:p><w:p><w:pPr>{}</w:pPr></w:p><w:p><w:r><w:t>[</w:t></w:r><w:fldSimple w:instr=" PAGEREF target "><w:r><w:t>9</w:t></w:r></w:fldSimple><w:r><w:t>]</w:t></w:r></w:p>{}"#,
        section_properties("nextPage", ""),
        section_properties(
            "nextPage",
            r#"<w:pgNumType w:fmt="lowerRoman" w:start="1"/>"#
        ),
    );
    let text = render_twice(&package(
        &body,
        r#"<w:r><w:t>F</w:t></w:r><w:fldSimple w:instr=" PAGE "><w:r><w:t>1</w:t></w:r></w:fldSimple>"#,
    ));
    assert_eq!(text, "DF1TF2[2]Fi");
}

/// Word for Windows 16.0.19127.20936 refers to the page a bookmark is on,
/// also when a page break in its own paragraph puts it there.
#[test]
fn windows_pageref_counts_the_page_breaks_before_its_bookmark() {
    use jade_docx_layout::line_metrics::{
        set_word_layout_platform, word_layout_platform, WordLayoutPlatform,
    };
    let default = word_layout_platform();
    let shown = |platform, before: &str| {
        set_word_layout_platform(platform);
        let body = format!(
            r#"<w:p><w:r><w:t>[</w:t></w:r><w:fldSimple w:instr=" PAGEREF target \h "><w:r><w:t>9</w:t></w:r></w:fldSimple><w:r><w:t>]</w:t></w:r></w:p><w:p>{before}<w:bookmarkStart w:id="0" w:name="target"/><w:r><w:t>T</w:t></w:r><w:bookmarkEnd w:id="0"/><w:r><w:br w:type="page"/></w:r></w:p><w:p/>"#
        );
        let text = render_twice(&package(&body, ""));
        set_word_layout_platform(default);
        text[text.find('[').unwrap()..=text.find(']').unwrap()].to_string()
    };
    let page = r#"<w:r><w:br w:type="page"/></w:r>"#;
    assert_eq!(shown(WordLayoutPlatform::Windows, ""), "[1]");
    assert_eq!(shown(WordLayoutPlatform::Windows, page), "[2]");
    assert_eq!(
        shown(
            WordLayoutPlatform::Windows,
            &format!("{page}<w:r><w:t>Text</w:t></w:r>{page}")
        ),
        "[3]"
    );
    // Word for Mac 16 prints the saved result.
    assert_eq!(shown(WordLayoutPlatform::Mac, page), "[9]");
}

/// Word for Windows 16.0.19127.20936 numbers the page a body PAGE field is
/// on: a paragraph whose first line does not fit moves to the next page
/// before its field is read, and so does the text after a page break.
#[test]
fn windows_page_field_shows_the_page_its_paragraph_moves_to() {
    use jade_docx_layout::line_metrics::{
        set_word_layout_platform, word_layout_platform, WordLayoutPlatform,
    };
    let default = word_layout_platform();
    let field = r#"<w:r><w:t>[</w:t></w:r><w:fldSimple w:instr=" PAGE "><w:r><w:t>9</w:t></w:r></w:fldSimple><w:r><w:t>]</w:t></w:r>"#;
    let numbers = |platform, body: &str| {
        set_word_layout_platform(platform);
        let text = render_twice(&package(body, ""));
        set_word_layout_platform(default);
        text.split('[')
            .skip(1)
            .map(|part| part.split(']').next().unwrap().parse::<usize>().unwrap())
            .collect::<Vec<_>>()
    };
    let filled = format!("<w:p>{field}</w:p>").repeat(200);
    let windows = numbers(WordLayoutPlatform::Windows, &filled);
    let first = |numbers: &[usize], page| numbers.iter().filter(|&&n| n == page).count();
    // Full pages hold the same number of lines.
    assert!(windows.contains(&3), "{windows:?}");
    assert_eq!(first(&windows, 1), first(&windows, 2));
    let mac = numbers(WordLayoutPlatform::Mac, &filled);
    assert_eq!(first(&mac, 1), first(&mac, 2) + 1);
    let broken = format!(r#"<w:p>{field}<w:r><w:br w:type="page"/></w:r>{field}</w:p>"#);
    assert_eq!(numbers(WordLayoutPlatform::Windows, &broken), [1, 2]);
}

/// `\p` prints relative text, which Jade does not generate: the saved
/// result stays.
#[test]
fn a_relative_pageref_paints_its_saved_result() {
    let text = render_twice(&forward_reference(
        r#"<w:fldSimple w:instr=" PAGEREF target \p "><w:r><w:t>on page 2</w:t></w:r></w:fldSimple>"#,
        r#"<w:pgNumType w:fmt="lowerRoman" w:start="1"/>"#,
    ));
    assert!(text.contains("[on page 2]"), "{text:?}");
}

#[test]
fn the_parser_keeps_pagerefs_relative_position_switch() {
    let word_doc = futures::executor::block_on(WordDocument::load(
        &forward_reference(
            r#"<w:fldSimple w:instr=" PAGEREF target \h \p "><w:r><w:t>above</w:t></w:r></w:fldSimple>"#,
            "",
        ),
        &Options::default(),
    ))
    .expect("load");
    let kind = word_doc
        .paragraph(0)
        .expect("paragraph")
        .runs
        .iter()
        .find_map(|run| run.field.as_ref())
        .map(|field| field.kind.clone());
    assert_eq!(
        kind,
        Some(RunFieldKind::PageRef {
            name: "target".into(),
            hyperlink: true,
            relative_position: true,
        })
    );
}

/// A footer's SECTION on a page shared across a continuous break names the
/// section at the page's top, whose footer the page shows; later pages
/// name the second section.
#[test]
fn a_footers_section_field_follows_the_pages_chrome_section() {
    let a: String = (0..3)
        .map(|index| format!("<w:p><w:r><w:t>a{index}</w:t></w:r></w:p>"))
        .collect();
    let b: String = (0..80)
        .map(|index| format!("<w:p><w:r><w:t>b{index}</w:t></w:r></w:p>"))
        .collect();
    let body = format!(
        "{a}<w:p><w:pPr>{}</w:pPr></w:p>{b}{}",
        section_properties("nextPage", ""),
        section_properties("continuous", ""),
    );
    let data = package(
        &body,
        r#"<w:r><w:t>S</w:t></w:r><w:fldSimple w:instr=" SECTION "><w:r><w:t>0</w:t></w:r></w:fldSimple><w:r><w:t>;</w:t></w:r>"#,
    );
    let word_doc =
        futures::executor::block_on(WordDocument::load(&data, &Options::default())).expect("load");
    let document = word_doc.document.as_ref().expect("document");
    let mut renderer = recording_renderer();
    renderer.sync_word_document(&word_doc);
    renderer
        .render(document, &Options::default())
        .expect("render");
    let text = painted_text(&renderer);
    assert!(text.contains("a2b0"), "B starts on page 1: {text:?}");
    let sections: Vec<&str> = text
        .split('S')
        .skip(1)
        .filter_map(|rest| rest.split(';').next())
        .collect();
    assert_eq!(sections, ["1", "2", "2"], "{text:?}");
}

/// The keep-next measurer resolves a forward PAGEREF as the body paints
/// it: from the previous pass's page sections. (A group at the top of the
/// page is not measured, hence the leading paragraph.)
#[test]
fn a_keep_next_chains_forward_pageref_measures_as_it_paints() {
    let field = r#"<w:fldSimple w:instr=" PAGEREF target "><w:r><w:t>9</w:t></w:r></w:fldSimple>"#;
    let body = format!(
        r#"<w:p><w:r><w:t>lead</w:t></w:r></w:p><w:p><w:pPr><w:keepNext/></w:pPr><w:r><w:t>[</w:t></w:r>{field}<w:r><w:t>]</w:t></w:r></w:p><w:p><w:r><w:t>next</w:t></w:r></w:p><w:p><w:pPr>{}</w:pPr></w:p><w:p><w:bookmarkStart w:id="0" w:name="target"/><w:r><w:t>T</w:t></w:r><w:bookmarkEnd w:id="0"/></w:p>{}"#,
        section_properties("nextPage", ""),
        section_properties(
            "nextPage",
            r#"<w:pgNumType w:fmt="lowerRoman" w:start="1"/>"#
        ),
    );
    let data = package(&body, "<w:r><w:t>F</w:t></w:r>");
    let word_doc =
        futures::executor::block_on(WordDocument::load(&data, &Options::default())).expect("load");
    let document = word_doc.document.as_ref().expect("document");
    let mut renderer = recording_renderer();
    renderer.sync_word_document(&word_doc);
    renderer.set_spelling_export_mode(true);
    for _ in 0..2 {
        renderer
            .render(document, &Options::default())
            .expect("render");
    }
    assert!(painted_text(&renderer).contains("[i]"));
    let measurer = renderer
        .keep_next_measurer
        .as_ref()
        .expect("the keepNext chain was measured");
    assert_eq!(
        measurer.page_sections_before_pass,
        renderer.page_sections_before_pass
    );
    assert_eq!(measurer.page_reference_number(2), "i");
}

/// A session over a loaded document and the renderer that laid it out,
/// as the browser's detached session reads its layout facts.
struct LaidOutSession {
    document: WordDocument,
    renderer: CanvasRenderer<RecordingPainter>,
    selection: Option<jade_selection::SelectionRange>,
    executor: crate::commands::CommandExecutor,
    /// Whether the session reports the renderer's page labels.
    labels: bool,
    /// Whether `complete_layout` may lay the rest of the document out, as
    /// a host with its renderer at hand can; a session over a snapshot of
    /// the layout cannot.
    can_layout: bool,
    /// Whether it also lays out what an edit made, before the edit's undo
    /// step ends.
    lays_out_edits: bool,
}

impl crate::word::WordSession for LaidOutSession {
    fn word_document(&self) -> &WordDocument {
        &self.document
    }
    fn selection_range(&self) -> Option<jade_selection::SelectionRange> {
        self.selection
    }
    fn set_selection_range(&mut self, range: Option<jade_selection::SelectionRange>) {
        self.selection = range;
    }
    fn apply_command(
        &mut self,
        _command: jade_docx_headless_api::HeadlessCommand,
        _keep: bool,
    ) -> Result<(), String> {
        Err("not used".into())
    }
    fn apply_commands(
        &mut self,
        _commands: Vec<jade_docx_headless_api::HeadlessCommand>,
        _keep: bool,
    ) -> Result<(), String> {
        Err("not used".into())
    }
    fn execute_command(
        &mut self,
        command: Box<dyn crate::commands::Command>,
        _keep: bool,
    ) -> Result<(), String> {
        let mut context =
            crate::commands::CommandContext::new(&mut self.document, &mut self.selection);
        self.executor
            .execute(command, &mut context)
            .map(|_| ())
            .map_err(|error| format!("{error:?}"))
    }
    fn cell_id_for_paragraph(&self, _paragraph: usize) -> Option<usize> {
        None
    }
    fn cell_layout(&self, _cell_id: usize) -> Option<&crate::word::CellLayout> {
        None
    }
    fn cell_layouts(&self) -> &[crate::word::CellLayout] {
        &[]
    }
    fn table_order_for(&self, _table_id: usize) -> Option<usize> {
        None
    }
    fn hyperlink_regions(&self) -> Vec<HyperlinkRegion> {
        Vec::new()
    }
    fn select_cells(&mut self, _anchor: usize, _focus: usize) -> Result<(), String> {
        Err("not used".into())
    }
    // The recording host always reports one page; count what was laid out.
    fn page_count(&self) -> Option<usize> {
        Some(self.renderer.displayed_page_labels().len())
    }
    fn paragraph_page(&self, paragraph: usize) -> Option<usize> {
        self.renderer.cached_paragraph_start_page(paragraph)
    }
    fn page_label(&self, page: usize) -> Option<crate::fields::PageLabel> {
        if !self.labels {
            return None;
        }
        self.renderer
            .displayed_page_labels()
            .get(page.checked_sub(1)?)
            .cloned()
    }
    fn has_page_labels(&self) -> bool {
        self.labels && self.renderer.has_page_labels()
    }
    fn complete_layout(&mut self) -> bool {
        if self.can_layout && !self.renderer.last_layout_complete() {
            let model = self.document.document.clone().expect("document");
            self.renderer.set_layout_page_limit(None);
            self.renderer
                .render(&model, &Options::default())
                .expect("complete the layout");
        }
        self.renderer.last_layout_complete()
    }
    fn lay_out_edit(&mut self) -> bool {
        if !(self.can_layout && self.lays_out_edits) {
            return false;
        }
        self.renderer.sync_word_document(&self.document);
        let model = self.document.document.clone().expect("document");
        self.renderer.set_layout_page_limit(None);
        self.renderer.invalidate_layout_from(0);
        self.renderer
            .render(&model, &Options::default())
            .expect("lay the edit out");
        self.renderer.last_layout_complete()
    }
    fn extend_last_edit(
        &mut self,
        command: Box<dyn crate::commands::Command>,
    ) -> Result<(), String> {
        let revision = self.executor.history_revision();
        let selection = self.selection;
        self.execute_command(command, true)?;
        self.selection = selection;
        self.executor.join_latest_undo(revision);
        Ok(())
    }
}

/// Updating a table of contents' page numbers writes the number the
/// target page displays — "i" in a lower-roman section restarting at 1,
/// not its physical page 2 — and leaves a `\p` entry's saved text.
#[test]
fn updating_toc_page_numbers_writes_the_displayed_number() {
    use crate::word::references::toc::WordToc;
    use crate::word::WordSession;
    let body = format!(
        r#"<w:p><w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText xml:space="preserve"> TOC \o "1-3" \h </w:instrText></w:r><w:r><w:fldChar w:fldCharType="separate"/></w:r><w:r><w:t>Chapter</w:t></w:r><w:r><w:tab/></w:r><w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText xml:space="preserve"> PAGEREF target \h </w:instrText></w:r><w:r><w:fldChar w:fldCharType="separate"/></w:r><w:r><w:t>9</w:t></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r></w:p><w:p><w:r><w:t xml:space="preserve">Rel </w:t></w:r><w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText xml:space="preserve"> PAGEREF target \p </w:instrText></w:r><w:r><w:fldChar w:fldCharType="separate"/></w:r><w:r><w:t>below</w:t></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r></w:p><w:p><w:pPr>{}</w:pPr></w:p><w:p><w:bookmarkStart w:id="0" w:name="target"/><w:r><w:t>T</w:t></w:r><w:bookmarkEnd w:id="0"/></w:p>{}"#,
        section_properties("nextPage", ""),
        section_properties(
            "nextPage",
            r#"<w:pgNumType w:fmt="lowerRoman" w:start="1"/>"#
        ),
    );
    let data = package(&body, "<w:r><w:t>F</w:t></w:r>");
    let document =
        futures::executor::block_on(WordDocument::load(&data, &Options::default())).expect("load");
    let mut renderer = recording_renderer();
    renderer.sync_word_document(&document);
    let model = document.document.clone().expect("document");
    for _ in 0..2 {
        renderer
            .render(&model, &Options::default())
            .expect("render");
    }
    let mut session = LaidOutSession {
        document,
        renderer,
        selection: Some(jade_selection::SelectionRange::collapsed(
            jade_selection::TextPosition::new(0, 0),
        )),
        executor: crate::commands::CommandExecutor::new(),
        labels: true,
        can_layout: true,
        lays_out_edits: false,
    };
    assert_eq!(session.paragraph_page(3), Some(2));
    session.update_toc(true).expect("update the page numbers");

    let text = |document: &WordDocument, index: usize| -> String {
        document
            .paragraph(index)
            .expect("paragraph")
            .runs
            .iter()
            .map(|run| run.text.as_str())
            .collect()
    };
    assert_eq!(text(&session.document, 0), "Chapter\ti");
    assert_eq!(text(&session.document, 1), "Rel below");
    let exported = session.document.export_docx().expect("export");
    let reloaded = futures::executor::block_on(WordDocument::load(&exported, &Options::default()))
        .expect("reload");
    assert_eq!(text(&reloaded, 0), "Chapter\ti");
    assert_eq!(text(&reloaded, 1), "Rel below");
}

/// Loads `body` (with a footer "F"), lays it out twice, and returns a
/// session over it with the caret at the start.
fn laid_out_session(body: &str) -> LaidOutSession {
    let data = package(body, "<w:r><w:t>F</w:t></w:r>");
    let document =
        futures::executor::block_on(WordDocument::load(&data, &Options::default())).expect("load");
    let mut renderer = recording_renderer();
    renderer.sync_word_document(&document);
    let model = document.document.clone().expect("document");
    for _ in 0..2 {
        renderer
            .render(&model, &Options::default())
            .expect("render");
    }
    LaidOutSession {
        document,
        renderer,
        selection: Some(jade_selection::SelectionRange::collapsed(
            jade_selection::TextPosition::new(0, 0),
        )),
        executor: crate::commands::CommandExecutor::new(),
        labels: true,
        can_layout: true,
        lays_out_edits: false,
    }
}

/// The text of each paragraph after exporting and reloading: its runs'
/// text, and a field's saved result where the field keeps it apart from
/// the run text (PAGE).
fn exported_paragraphs(document: &WordDocument) -> Vec<String> {
    let exported = document.export_docx().expect("export");
    let reloaded = futures::executor::block_on(WordDocument::load(&exported, &Options::default()))
        .expect("reload");
    (0..reloaded.paragraph_count())
        .map(|index| {
            reloaded
                .paragraph(index)
                .expect("paragraph")
                .runs
                .iter()
                .map(|run| run.saved_result())
                .collect()
        })
        .collect()
}

fn complex_field(instruction: &str, result: &str) -> String {
    format!(
        r#"<w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText xml:space="preserve"> {instruction} </w:instrText></w:r><w:r><w:fldChar w:fldCharType="separate"/></w:r><w:r><w:t>{result}</w:t></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r>"#
    )
}

const ROMAN_RESTART: &str = r#"<w:pgNumType w:fmt="lowerRoman" w:start="1"/>"#;

/// Updates every field of a two-page document: section 1 (numbered by
/// `first`) holds a PAGEREF to the start of section 2 (numbered by
/// `second`), which holds a PAGE and a `PAGE \* Arabic`. Returns the
/// exported text of the two paragraphs.
fn updated_page_fields(first: &str, second: &str) -> (String, String) {
    use crate::word::fields::{FieldHost, WordFields};
    let body = format!(
        r#"<w:p><w:r><w:t>[</w:t></w:r>{}<w:r><w:t>]</w:t></w:r></w:p><w:p><w:pPr>{}</w:pPr></w:p><w:p><w:bookmarkStart w:id="0" w:name="target"/><w:r><w:t>T</w:t></w:r><w:bookmarkEnd w:id="0"/><w:r><w:t>(</w:t></w:r>{}<w:r><w:t>|</w:t></w:r>{}<w:r><w:t>)</w:t></w:r></w:p>{}"#,
        complex_field("PAGEREF target \\h", "9"),
        section_properties("nextPage", first),
        complex_field("PAGE", "9"),
        complex_field("PAGE \\* Arabic", "9"),
        section_properties("nextPage", second),
    );
    let mut session = laid_out_session(&body);
    session
        .update_fields(
            crate::fields::FieldScope::Document,
            &FieldHost::default(),
            HashMap::new(),
        )
        .expect("update the fields");
    let paragraphs = exported_paragraphs(&session.document);
    (paragraphs[0].clone(), paragraphs[2].clone())
}

/// F9 writes the number the layout displays: a PAGEREF into, and a PAGE
/// in, a lower-roman section restarting at 1 give "i", where the physical
/// page is 2. A PAGE with its own numeric switch formats the PAGE value.
#[test]
fn updating_fields_writes_the_displayed_page_number() {
    assert_eq!(
        updated_page_fields("", ROMAN_RESTART),
        ("[i]".to_string(), "T(i|1)".to_string())
    );
}

/// A lower-roman section that continues from a first section starting at
/// 5 shows "vi" on physical page 2, as the layout numbers it.
#[test]
fn updating_fields_follows_the_layouts_continued_numbering() {
    assert_eq!(
        updated_page_fields(
            r#"<w:pgNumType w:start="5"/>"#,
            r#"<w:pgNumType w:fmt="lowerRoman"/>"#
        ),
        ("[vi]".to_string(), "T(vi|6)".to_string())
    );
}

/// Rebuilding a table of contents writes each entry's displayed page
/// number where the session has a layout.
#[test]
fn rebuilding_a_toc_writes_the_displayed_page_number() {
    use crate::word::references::toc::WordToc;
    let body = format!(
        r#"<w:p><w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText xml:space="preserve"> TOC \o "1-3" \h </w:instrText></w:r><w:r><w:fldChar w:fldCharType="separate"/></w:r><w:r><w:t>stale</w:t></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r></w:p><w:p><w:pPr>{}</w:pPr></w:p><w:p><w:pPr><w:pStyle w:val="Heading1"/></w:pPr><w:r><w:t>Chapter</w:t></w:r></w:p><w:p><w:r><w:t>body</w:t></w:r></w:p>{}"#,
        section_properties("nextPage", ""),
        section_properties("nextPage", ROMAN_RESTART),
    );
    let mut session = laid_out_session(&body);
    session.update_toc(false).expect("rebuild the table");
    let paragraphs = exported_paragraphs(&session.document);
    let entry = paragraphs
        .iter()
        .find(|text| text.starts_with("Chapter"))
        .expect("an entry for the heading");
    assert!(entry.ends_with("\ti"), "{paragraphs:?}");
}

/// Without page labels a rebuild keeps the generated placeholders.
#[test]
fn rebuilding_a_toc_without_labels_keeps_its_placeholders() {
    use crate::word::references::toc::WordToc;
    let body = format!(
        r#"<w:p><w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText xml:space="preserve"> TOC \o "1-3" \h </w:instrText></w:r><w:r><w:fldChar w:fldCharType="separate"/></w:r><w:r><w:t>stale</w:t></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r></w:p><w:p><w:pPr>{}</w:pPr></w:p><w:p><w:pPr><w:pStyle w:val="Heading1"/></w:pPr><w:r><w:t>Chapter</w:t></w:r></w:p>{}"#,
        section_properties("nextPage", ""),
        section_properties("nextPage", ROMAN_RESTART),
    );
    let mut session = laid_out_session(&body);
    session.labels = false;
    session.update_toc(false).expect("rebuild the table");
    let paragraphs = exported_paragraphs(&session.document);
    let entry = paragraphs
        .iter()
        .find(|text| text.starts_with("Chapter"))
        .expect("an entry for the heading");
    assert!(entry.ends_with("\t1"), "{paragraphs:?}");
}

/// Section A, then a continuous section B in lower-roman numerals from 7
/// that starts on page 2 (shared with A). A TOC entry and a PAGEREF point
/// at B's first paragraph, which holds a PAGE field. After a full layout,
/// a pixel-only rerender of page 1 stops its walk on page 2 while still in
/// A.
fn session_after_rerender() -> LaidOutSession {
    let mut session = laid_out_session(&shared_page_toc_body());
    let labels = |session: &LaidOutSession| -> Vec<String> {
        session
            .renderer
            .displayed_page_labels()
            .into_iter()
            .map(|label| label.text)
            .collect()
    };
    assert_eq!(labels(&session), ["1", "vii", "viii", "ix"]);
    let model = session.document.document.clone().expect("document");
    session.renderer.set_visible_page_range(Some(1..=1));
    session.renderer.set_layout_page_limit(Some(1));
    session.renderer.prepare_rerender_for_page(0);
    session.renderer.freeze_selection_for_pixel_rerender();
    session
        .renderer
        .render(&model, &Options::default())
        .expect("pixel rerender");
    assert_eq!(labels(&session), ["1", "vii", "viii", "ix"]);
    session
}

/// A TOC whose entry points at the first paragraph (with a PAGE field) of
/// a continuous lower-roman section from 7 that starts on page 2, shared
/// with the decimal section before it: labels 1, vii, viii, ix.
fn shared_page_toc_body() -> String {
    let filler: String = (0..60)
        .map(|index| format!("<w:p><w:r><w:t>a{index}</w:t></w:r></w:p>"))
        .collect();
    let tail: String = (0..60)
        .map(|index| format!("<w:p><w:r><w:t>b{index}</w:t></w:r></w:p>"))
        .collect();
    format!(
        r#"<w:p><w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText xml:space="preserve"> TOC \o "1-3" \h </w:instrText></w:r><w:r><w:fldChar w:fldCharType="separate"/></w:r><w:r><w:t>Chapter</w:t></w:r><w:r><w:tab/></w:r>{}<w:r><w:fldChar w:fldCharType="end"/></w:r></w:p>{filler}<w:p><w:pPr>{}</w:pPr></w:p><w:p><w:bookmarkStart w:id="0" w:name="target"/><w:r><w:t>T(</w:t></w:r><w:bookmarkEnd w:id="0"/>{}<w:r><w:t>)</w:t></w:r></w:p>{tail}{}"#,
        complex_field("PAGEREF target \\h", "9"),
        section_properties("nextPage", ""),
        complex_field("PAGE", "9"),
        section_properties(
            "continuous",
            r#"<w:pgNumType w:fmt="lowerRoman" w:start="7"/>"#
        ),
    )
}

/// A pixel-only rerender leaves the labels the last full layout recorded,
/// so updating a TOC's page numbers still writes "vii", not "2".
#[test]
fn a_toc_update_after_a_pixel_rerender_writes_the_laid_out_label() {
    use crate::word::references::toc::WordToc;
    let mut session = session_after_rerender();
    session.update_toc(true).expect("update the page numbers");
    assert_eq!(exported_paragraphs(&session.document)[0], "Chapter\tvii");
}

/// The same holds for F9: the PAGE field on the shared page shows "vii".
#[test]
fn f9_after_a_pixel_rerender_writes_the_laid_out_label() {
    use crate::word::fields::{FieldHost, WordFields};
    let mut session = session_after_rerender();
    session
        .update_fields(
            crate::fields::FieldScope::Document,
            &FieldHost::default(),
            HashMap::new(),
        )
        .expect("update the fields");
    let paragraphs = exported_paragraphs(&session.document);
    assert!(
        paragraphs.iter().any(|text| text == "T(vii)"),
        "{paragraphs:?}"
    );
}

/// Three sections over about eight pages: A in decimal, B in lower-roman
/// from 7, C from 50. A TOC entry in A points at C's first paragraph,
/// which holds a PAGE field. After a full layout, sections B and C switch
/// to upper-case letters from 3, and one pass lays out only the first
/// three pages. Only the pages that pass finished have labels, numbered
/// with the new formats; later pages have none until a pass reaches them.
fn session_after_numbering_edit() -> LaidOutSession {
    let paragraphs = |prefix: &str, count: usize| -> String {
        (0..count)
            .map(|index| format!("<w:p><w:r><w:t>{prefix}{index}</w:t></w:r></w:p>"))
            .collect()
    };
    let body = format!(
        r#"<w:p><w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText xml:space="preserve"> TOC \o "1-3" \h </w:instrText></w:r><w:r><w:fldChar w:fldCharType="separate"/></w:r><w:r><w:t>Chapter</w:t></w:r><w:r><w:tab/></w:r>{}<w:r><w:fldChar w:fldCharType="end"/></w:r></w:p>{}<w:p><w:pPr>{}</w:pPr></w:p>{}<w:p><w:pPr>{}</w:pPr></w:p><w:p><w:bookmarkStart w:id="0" w:name="target"/><w:r><w:t>T(</w:t></w:r><w:bookmarkEnd w:id="0"/>{}<w:r><w:t>)</w:t></w:r></w:p>{}{}"#,
        complex_field("PAGEREF target \\h", "9"),
        paragraphs("a", 60),
        section_properties("nextPage", ""),
        paragraphs("b", 120),
        section_properties(
            "nextPage",
            r#"<w:pgNumType w:fmt="lowerRoman" w:start="7"/>"#
        ),
        complex_field("PAGE", "9"),
        paragraphs("c", 70),
        section_properties("nextPage", r#"<w:pgNumType w:start="50"/>"#),
    );
    let mut session = laid_out_session(&body);
    let labels = |session: &LaidOutSession| -> Vec<String> {
        session
            .renderer
            .displayed_page_labels()
            .into_iter()
            .map(|label| label.text)
            .collect()
    };
    let before = labels(&session);
    let c_first = before
        .iter()
        .position(|label| label == "50")
        .expect("C starts at 50");
    for section in [1, 2] {
        session
            .document
            .set_page_number_format("upperLetter", Some(3), Some(section))
            .expect("renumber the section");
    }
    let model = session.document.document.clone().expect("document");
    session.renderer.set_layout_page_limit(Some(3));
    session
        .renderer
        .render(&model, &Options::default())
        .expect("a pass over the first three pages");
    session.renderer.set_layout_page_limit(None);
    assert!(!session.renderer.last_layout_complete);
    let after = labels(&session);
    let truth = ["1", "2", "C", "D", "E", "F", "C", "D"];
    assert_eq!(before.len(), truth.len(), "{before:?}");
    assert!(after.len() < c_first, "{after:?}");
    assert_eq!(after, truth[..after.len()], "{after:?}");
    assert!(!after.is_empty());
    session
}

/// After a numbering-only edit and an incomplete pass, updating the TOC's
/// page numbers first lays the rest of the document out, so the entry on
/// C's first page gets "C".
#[test]
fn a_toc_update_after_a_limited_pass_completes_the_layout_first() {
    use crate::word::references::toc::WordToc;
    let mut session = session_after_numbering_edit();
    assert_eq!(session.update_toc(true), Ok(0));
    assert_eq!(exported_paragraphs(&session.document)[0], "Chapter\tC");
}

/// The same for F9: the PAGE field on C's first page shows "C".
#[test]
fn f9_after_a_limited_pass_completes_the_layout_first() {
    use crate::word::fields::{FieldHost, WordFields};
    let mut session = session_after_numbering_edit();
    session
        .update_fields(
            crate::fields::FieldScope::Document,
            &FieldHost::default(),
            HashMap::new(),
        )
        .expect("update the fields");
    let paragraphs = exported_paragraphs(&session.document);
    assert!(
        paragraphs.iter().any(|text| text == "T(C)"),
        "{paragraphs:?}"
    );
}

/// A session that cannot lay out the rest leaves the entry and the field on
/// the page past the stop as they were, and says how many it left.
#[test]
fn without_a_complete_layout_unfinished_pages_are_left_and_counted() {
    use crate::word::fields::{FieldHost, WordFields};
    use crate::word::references::toc::WordToc;
    let mut session = session_after_numbering_edit();
    session.can_layout = false;
    assert_eq!(session.update_toc(true), Ok(1));
    assert_eq!(exported_paragraphs(&session.document)[0], "Chapter\t9");
    // F9 over the whole document also rebuilds the table (which finds no
    // headings here); only the PAGE field matters below.
    session
        .update_fields(
            crate::fields::FieldScope::Document,
            &FieldHost::default(),
            HashMap::new(),
        )
        .expect("update the fields");
    let paragraphs = exported_paragraphs(&session.document);
    assert!(
        paragraphs.iter().any(|text| text == "T(9)"),
        "{paragraphs:?}"
    );
}

/// From the review's probe: a stable one-character edit on page 1, armed
/// as the lazy view arms stable-height commands, stops its walk on the
/// edit page. It moved no page, so the labels stay, and a session that
/// cannot lay out further still writes "vii".
#[test]
fn a_toc_update_after_a_stable_edit_on_page_one_writes_the_laid_out_label() {
    use crate::word::references::toc::WordToc;
    let mut session = laid_out_session(&shared_page_toc_body());
    session.can_layout = false;
    let mut model: Document = (**session.document.document.as_ref().expect("document")).clone();
    if let Some(body) = model.body.as_mut() {
        if let BodyElement::Paragraph(paragraph) = &mut body.elements[1] {
            paragraph.runs.first_mut().expect("run").text.push('x');
        }
    }
    let height = session
        .renderer
        .cached_paragraph_height(1)
        .expect("laid out");
    session.renderer.clear_dirty_regions();
    session.renderer.set_incremental_dirty_from(1);
    session.renderer.set_fast_replay_trigger(1, height);
    session
        .renderer
        .render(&model, &Options::default())
        .expect("the edit");
    assert!(session.renderer.last_fast_replay_stable());
    assert!(!session.renderer.last_layout_complete());
    assert_eq!(session.update_toc(true), Ok(0));
    assert_eq!(exported_paragraphs(&session.document)[0], "Chapter\tvii");
}

/// A lazily opened document laid out only through page 1: updating the
/// TOC lays the rest out first and writes "vii" for the entry on page 2.
#[test]
fn a_toc_update_in_a_lazy_layout_completes_it_first() {
    use crate::word::references::toc::WordToc;
    let data = package(&shared_page_toc_body(), "<w:r><w:t>F</w:t></w:r>");
    let document =
        futures::executor::block_on(WordDocument::load(&data, &Options::default())).expect("load");
    let mut renderer = recording_renderer();
    renderer.sync_word_document(&document);
    let model = document.document.clone().expect("document");
    renderer.set_layout_page_limit(Some(1));
    renderer
        .render(&model, &Options::default())
        .expect("render page 1");
    assert!(!renderer.last_layout_complete());
    let mut session = LaidOutSession {
        document,
        renderer,
        selection: Some(jade_selection::SelectionRange::collapsed(
            jade_selection::TextPosition::new(0, 0),
        )),
        executor: crate::commands::CommandExecutor::new(),
        labels: true,
        can_layout: true,
        lays_out_edits: false,
    };
    assert_eq!(session.update_toc(true), Ok(0));
    assert_eq!(exported_paragraphs(&session.document)[0], "Chapter\tvii");
}

/// Print ranges and the TOC read the same labels after a pixel rerender.
#[test]
fn print_range_labels_agree_with_displayed_labels_after_a_rerender() {
    let session = session_after_rerender();
    let displayed: Vec<usize> = session
        .renderer
        .displayed_page_labels()
        .into_iter()
        .map(|label| label.value)
        .collect();
    let printed: Vec<usize> = session
        .renderer
        .labels_from_recorded_owners(displayed.len())
        .into_iter()
        .map(|(_, value)| value)
        .collect();
    assert_eq!(printed, displayed);
    assert_eq!(displayed, [1, 7, 8, 9]);
}

/// From the review's probe: a section is added or removed before the
/// stop, then a pass lays out one or three pages (with and without a
/// dirty hint). The labels it leaves are a prefix of what a fresh full
/// layout gives: nothing provisional is handed out for later pages.
#[test]
fn labels_after_a_structural_edit_and_a_limited_pass_are_a_prefix_of_the_truth() {
    let paragraphs = |prefix: &str, from: usize, to: usize| -> String {
        (from..to)
            .map(|index| format!("<w:p><w:r><w:t>{prefix}{index}</w:t></w:r></w:p>"))
            .collect()
    };
    let body = |split: bool, break_b: &str| -> String {
        let a = if split {
            format!(
                "{}<w:p><w:pPr>{}</w:pPr><w:r><w:t>a10</w:t></w:r></w:p>{}<w:p><w:pPr>{}</w:pPr></w:p>",
                paragraphs("a", 0, 10),
                section_properties("nextPage", ""),
                paragraphs("a", 11, 60),
                section_properties("continuous", ""),
            )
        } else {
            format!(
                "{}<w:p><w:pPr>{}</w:pPr></w:p>",
                paragraphs("a", 0, 60),
                section_properties("nextPage", ""),
            )
        };
        format!(
            "{a}{}<w:p><w:pPr>{}</w:pPr></w:p>{}{}",
            paragraphs("b", 0, 120),
            section_properties(break_b, r#"<w:pgNumType w:fmt="lowerRoman" w:start="7"/>"#),
            paragraphs("c", 0, 70),
            section_properties("nextPage", r#"<w:pgNumType w:start="50"/>"#),
        )
    };
    let options = Options::default();
    let texts = |renderer: &CanvasRenderer<RecordingPainter>| -> Vec<String> {
        renderer
            .displayed_page_labels()
            .into_iter()
            .map(|label| label.text)
            .collect()
    };
    for break_b in ["nextPage", "continuous"] {
        let load = |split: bool| {
            let data = package(&body(split, break_b), "<w:r><w:t>F</w:t></w:r>");
            futures::executor::block_on(WordDocument::load(&data, &options)).expect("load")
        };
        let (plain, split) = (load(false), load(true));
        for (first, second) in [(&plain, &split), (&split, &plain)] {
            let first_doc = first.document.clone().expect("document");
            let second_doc = second.document.clone().expect("document");
            let mut fresh = recording_renderer();
            fresh.sync_word_document(second);
            for _ in 0..2 {
                fresh.render(&second_doc, &options).expect("fresh");
            }
            let truth = texts(&fresh);
            for (hint, limit) in [(false, 1usize), (true, 1), (false, 3), (true, 3)] {
                let mut renderer = recording_renderer();
                renderer.sync_word_document(first);
                for _ in 0..2 {
                    renderer.render(&first_doc, &options).expect("render");
                }
                if hint {
                    renderer.set_incremental_dirty_from(10);
                }
                renderer.set_layout_page_limit(Some(limit));
                renderer.render(&second_doc, &options).expect("bounded");
                let labels = texts(&renderer);
                assert!(
                    labels.len() <= limit && truth.starts_with(&labels),
                    "{break_b} hint={hint} limit {limit}: {labels:?} vs {truth:?}"
                );
                renderer.set_layout_page_limit(None);
                renderer.render(&second_doc, &options).expect("full");
                assert_eq!(texts(&renderer), truth, "{break_b} then full");
            }
        }
    }
}

/// From the review's probe: a lazily laid out document (three of eight
/// pages), a height-neutral edit on page 1 armed as a stable fast replay,
/// then the layout completed as `complete_layout` does, with the
/// layout-extension seek. The stable pass cut the page owners to page 1,
/// so the seek may not resume past it: every label must match a fresh
/// layout's.
#[test]
fn completing_a_lazy_layout_after_a_stable_edit_labels_every_page_right() {
    let paragraphs = |prefix: &str, count: usize| -> String {
        (0..count)
            .map(|index| format!("<w:p><w:r><w:t>{prefix}{index}</w:t></w:r></w:p>"))
            .collect()
    };
    let body = format!(
        "{}<w:p><w:pPr>{}</w:pPr></w:p>{}<w:p><w:pPr>{}</w:pPr></w:p>{}{}",
        paragraphs("a", 60),
        section_properties("nextPage", ""),
        paragraphs("b", 120),
        section_properties(
            "nextPage",
            r#"<w:pgNumType w:fmt="lowerRoman" w:start="7"/>"#
        ),
        paragraphs("c", 70),
        section_properties("nextPage", r#"<w:pgNumType w:start="50"/>"#),
    );
    let options = Options::default();
    let data = package(&body, "<w:r><w:t>F</w:t></w:r>");
    let word_doc = futures::executor::block_on(WordDocument::load(&data, &options)).expect("load");
    let base = word_doc.document.clone().expect("document");
    let texts = |renderer: &CanvasRenderer<RecordingPainter>| -> Vec<String> {
        renderer
            .displayed_page_labels()
            .into_iter()
            .map(|label| label.text)
            .collect()
    };

    let mut edited: Document = (*base).clone();
    if let Some(body) = edited.body.as_mut() {
        if let BodyElement::Paragraph(paragraph) = &mut body.elements[1] {
            paragraph.runs.first_mut().expect("run").text.push('x');
        }
    }
    let edited = Rc::new(edited);
    let mut fresh = recording_renderer();
    fresh.sync_word_document(&word_doc);
    for _ in 0..2 {
        fresh.render(&edited, &options).expect("fresh");
    }
    let truth = texts(&fresh);
    assert!(truth.len() > 3, "{truth:?}");

    let mut renderer = recording_renderer();
    renderer.sync_word_document(&word_doc);
    renderer.set_layout_page_limit(Some(3));
    for _ in 0..2 {
        renderer.render(&base, &options).expect("lazy layout");
    }
    assert!(!renderer.last_layout_complete());
    let height = renderer.cached_paragraph_height(1).expect("laid out");
    renderer.clear_dirty_regions();
    renderer.set_incremental_dirty_from(1);
    renderer.set_fast_replay_trigger(1, height);
    renderer.render(&edited, &options).expect("the edit");
    assert!(renderer.last_fast_replay_stable());

    let previous_limit = renderer.layout_page_limit();
    renderer.set_layout_page_limit(None);
    renderer.prepare_layout_extension_seek(previous_limit, usize::MAX, &options);
    renderer
        .render_layout_with_numbering_rc(Rc::clone(&edited), &options, None, None, None, None)
        .expect("complete the layout");
    assert!(renderer.last_layout_complete());
    assert_eq!(texts(&renderer), truth);
}

/// From the review's probe: 17 pages in four sections. A stable edit on
/// page 1 (a bare fast-replay trigger) stops its walk there; typing
/// further down then goes through the lazy view's window seek, and the
/// layout is completed with the extension seek. The page owners, and so
/// the labels F9 writes, must match a fresh layout's: the stable pass
/// keeps the owners of the pages it did not reach, and no seek resumes
/// past owners it cannot restore.
#[test]
fn typing_after_a_stable_edit_keeps_every_page_owner() {
    let paragraphs = |prefix: &str, count: usize| -> String {
        (0..count)
            .map(|index| format!("<w:p><w:r><w:t>{prefix}{index}</w:t></w:r></w:p>"))
            .collect()
    };
    let body = format!(
        "{}<w:p><w:pPr>{}</w:pPr></w:p>{}<w:p><w:pPr>{}</w:pPr></w:p>{}<w:p><w:pPr>{}</w:pPr></w:p>{}{}",
        paragraphs("a", 60),
        section_properties("nextPage", ""),
        paragraphs("b", 120),
        section_properties(
            "nextPage",
            r#"<w:pgNumType w:fmt="lowerRoman" w:start="7"/>"#
        ),
        paragraphs("c", 200),
        section_properties("continuous", r#"<w:pgNumType w:start="50"/>"#),
        paragraphs("d", 90),
        section_properties("nextPage", r#"<w:pgNumType w:fmt="upperLetter"/>"#),
    );
    let options = Options::default();
    let data = package(&body, "<w:r><w:t>F</w:t></w:r>");
    let word_doc = futures::executor::block_on(WordDocument::load(&data, &options)).expect("load");
    let base: Document = (**word_doc.document.as_ref().expect("document")).clone();
    let edit = |document: &Document, index: usize, text: &str| -> Document {
        let mut edited = document.clone();
        if let Some(body) = edited.body.as_mut() {
            if let BodyElement::Paragraph(paragraph) = &mut body.elements[index] {
                paragraph.runs.first_mut().expect("run").text.push_str(text);
            }
        }
        edited
    };
    let texts = |renderer: &CanvasRenderer<RecordingPainter>| -> Vec<String> {
        renderer
            .displayed_page_labels()
            .into_iter()
            .map(|label| label.text)
            .collect()
    };
    let grow = "word ".repeat(1800);
    for target in [300usize, 420] {
        for text in ["x", grow.as_str()] {
            let mut renderer = recording_renderer();
            renderer.sync_word_document(&word_doc);
            for _ in 0..2 {
                renderer.render(&base, &options).expect("render");
            }
            renderer.clear_dirty_regions();
            // A stable edit on page 1.
            let first = edit(&base, 2, "x");
            let height = renderer.cached_paragraph_height(2).expect("laid out");
            renderer.set_incremental_dirty_from(2);
            renderer.mark_paragraph_dirty(2);
            renderer.set_fast_replay_trigger(2, height);
            renderer.render(&first, &options).expect("stable edit");
            renderer.clear_dirty_regions();
            // Typing further down, as the lazy typing path arms it.
            let page = renderer
                .cached_paragraph_start_page(target)
                .expect("laid out");
            let height = renderer.cached_paragraph_height(target).expect("laid out");
            let second = edit(&first, target, text);
            renderer.set_visible_page_range(Some(page..=page + 1));
            renderer.set_layout_page_limit(Some(page + 1));
            renderer.prefer_visible_window_seek_once();
            renderer.set_incremental_dirty_from(target);
            if !renderer.prepare_completed_pagination_edit(target, height) {
                renderer.invalidate_layout_from(target);
            }
            renderer.set_fast_replay_trigger(target, height);
            renderer.render(&second, &options).expect("typing");
            renderer.clear_dirty_regions();
            // Complete the layout as `complete_layout` does.
            if !renderer.last_layout_complete() {
                let previous_limit = renderer.layout_page_limit();
                renderer.set_layout_page_limit(None);
                renderer.prepare_layout_extension_seek(previous_limit, usize::MAX, &options);
                renderer
                    .render_layout_with_numbering_rc(
                        Rc::new(second.clone()),
                        &options,
                        None,
                        None,
                        None,
                        None,
                    )
                    .expect("complete the layout");
            }
            let mut fresh = recording_renderer();
            fresh.sync_word_document(&word_doc);
            for _ in 0..2 {
                fresh.render(&second, &options).expect("fresh");
            }
            let case = format!("typing {} chars at {target} (page {page})", text.len());
            assert_eq!(
                renderer.page_section_indices, fresh.page_section_indices,
                "{case}"
            );
            assert_eq!(texts(&renderer), texts(&fresh), "{case}");
        }
    }
}

/// A TOC (paragraph 0) over a lower-roman section of 60 paragraphs from
/// i, then a section restarting at 5 in decimal whose heading "Chapter"
/// (bookmark `target`, paragraph 62) is followed by "()" (paragraph 63).
/// After a full layout, typing on page 1 and a pass bounded to page 1
/// leave labels for page 1 only.
fn session_after_typing_on_page_one() -> LaidOutSession {
    session_after_typing_on_page_one_with("<w:r><w:t>stale</w:t></w:r>")
}

/// [`session_after_typing_on_page_one`] with the TOC's result `toc` (the
/// heading also carries the bookmark `_Toc100`).
fn session_after_typing_on_page_one_with(toc: &str) -> LaidOutSession {
    let filler: String = (0..60)
        .map(|index| format!("<w:p><w:r><w:t>a{index}</w:t></w:r></w:p>"))
        .collect();
    let tail: String = (0..60)
        .map(|index| format!("<w:p><w:r><w:t>b{index}</w:t></w:r></w:p>"))
        .collect();
    let body = format!(
        r#"<w:p><w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText xml:space="preserve"> TOC \o "1-3" \h </w:instrText></w:r><w:r><w:fldChar w:fldCharType="separate"/></w:r>{toc}<w:r><w:fldChar w:fldCharType="end"/></w:r></w:p>{filler}<w:p><w:pPr>{}</w:pPr></w:p><w:p><w:pPr><w:pStyle w:val="Heading1"/></w:pPr><w:bookmarkStart w:id="0" w:name="target"/><w:bookmarkStart w:id="1" w:name="_Toc100"/><w:r><w:t>Chapter</w:t></w:r><w:bookmarkEnd w:id="1"/><w:bookmarkEnd w:id="0"/></w:p><w:p><w:r><w:t>(</w:t></w:r><w:r><w:t>)</w:t></w:r></w:p>{tail}{}"#,
        section_properties("nextPage", ROMAN_RESTART),
        section_properties("nextPage", r#"<w:pgNumType w:start="5"/>"#),
    );
    let mut session = laid_out_session(&body);
    let labels = |session: &LaidOutSession| -> Vec<String> {
        session
            .renderer
            .displayed_page_labels()
            .into_iter()
            .map(|label| label.text)
            .collect()
    };
    let truth = labels(&session);
    assert_eq!(session.renderer.cached_paragraph_start_page(62), Some(3));
    assert_eq!(truth.get(2).map(String::as_str), Some("5"), "{truth:?}");
    {
        use crate::word::WordSession;
        session
            .execute_command(
                Box::new(crate::commands::insert_text::InsertTextCommand::new(
                    jade_selection::SelectionRange::collapsed(jade_selection::TextPosition::new(
                        1, 0,
                    )),
                    "typed ".repeat(40),
                    None,
                )),
                false,
            )
            .expect("type on page 1");
    }
    let model = session.document.document.clone().expect("document");
    session.renderer.set_layout_page_limit(Some(1));
    session
        .renderer
        .render(&model, &Options::default())
        .expect("a pass bounded to page 1");
    session.renderer.set_layout_page_limit(None);
    assert!(!session.renderer.last_layout_complete());
    let after = labels(&session);
    assert!(after.len() < 3, "{after:?}");
    session
}

/// 挿入 › フィールド of PAGE on page 3 after typing on page 1: the field
/// gets the label its page displays ("5", the restarted section), not
/// the empty result of a page the bounded pass did not reach.
#[test]
fn inserting_a_page_field_after_a_bounded_pass_writes_the_displayed_label() {
    use crate::word::fields::{FieldHost, WordFields};
    use crate::word::WordSession;
    let mut session = session_after_typing_on_page_one();
    session.set_selection_range(Some(jade_selection::SelectionRange::collapsed(
        jade_selection::TextPosition::new(63, 1),
    )));
    session
        .insert_field_code("PAGE", &FieldHost::default())
        .expect("insert the field");
    assert_eq!(exported_paragraphs(&session.document)[63], "(5)");
}

/// The same for a PAGEREF inserted on page 1 to the heading on page 3, and
/// for フィールドの編集 turning it into a PAGE on page 3.
#[test]
fn inserting_a_pageref_after_a_bounded_pass_writes_the_displayed_label() {
    use crate::word::fields::{FieldHost, WordFields};
    use crate::word::WordSession;
    let mut session = session_after_typing_on_page_one();
    session.set_selection_range(Some(jade_selection::SelectionRange::collapsed(
        jade_selection::TextPosition::new(63, 1),
    )));
    session
        .insert_field_code("PAGEREF target \\h", &FieldHost::default())
        .expect("insert the field");
    assert_eq!(exported_paragraphs(&session.document)[63], "(5)");

    let mut session = session_after_typing_on_page_one();
    session.set_selection_range(Some(jade_selection::SelectionRange::collapsed(
        jade_selection::TextPosition::new(1, 0),
    )));
    session
        .insert_field_code("PAGEREF target \\h", &FieldHost::default())
        .expect("insert the field");
    let paragraphs = exported_paragraphs(&session.document);
    assert!(paragraphs[1].starts_with("5typed"), "{:?}", paragraphs[1]);
}

/// フィールドの編集 after a bounded pass: the edited field is evaluated
/// with every page's label.
#[test]
fn editing_a_field_after_a_bounded_pass_writes_the_displayed_label() {
    use crate::word::fields::{FieldHost, WordFields};
    use crate::word::WordSession;
    let mut session = session_after_typing_on_page_one();
    let caret = jade_selection::SelectionRange::collapsed(jade_selection::TextPosition::new(63, 1));
    session.set_selection_range(Some(caret));
    // Inserted with the layout complete, then a bounded pass again.
    session
        .insert_field_code("PAGE \\* roman", &FieldHost::default())
        .expect("insert the field");
    assert_eq!(exported_paragraphs(&session.document)[63], "(v)");
    let model = session.document.document.clone().expect("document");
    session.renderer.invalidate_layout_from(1);
    session.renderer.set_layout_page_limit(Some(1));
    session
        .renderer
        .render(&model, &Options::default())
        .expect("a pass bounded to page 1");
    session.renderer.set_layout_page_limit(None);
    assert!(session.renderer.displayed_page_labels().len() < 3);
    session.set_selection_range(Some(caret));
    session
        .edit_field_code("PAGE", &FieldHost::default())
        .expect("edit the field");
    assert_eq!(exported_paragraphs(&session.document)[63], "(5)");
}

/// F9 over the whole document rebuilds the TOC with the label the
/// heading's page displays ("5"), as 目次の更新 does, not "1".
#[test]
fn f9_rebuilds_a_toc_with_the_displayed_labels() {
    use crate::word::fields::{FieldHost, WordFields};
    let mut session = session_after_typing_on_page_one();
    session
        .update_fields(
            crate::fields::FieldScope::Document,
            &FieldHost::default(),
            HashMap::new(),
        )
        .expect("update the fields");
    assert_eq!(exported_paragraphs(&session.document)[0], "Chapter\t5");
}

/// Printing's 印刷前にフィールドを更新する and the 目次 dialog's insertion
/// write the displayed label too.
#[test]
fn printing_and_inserting_a_toc_write_the_displayed_labels() {
    use crate::word::references::toc::WordToc;
    use crate::word::WordSession;
    let mut session = session_after_typing_on_page_one();
    crate::word::printing::update_fields(&mut session);
    assert_eq!(exported_paragraphs(&session.document)[0], "Chapter\t5");

    let mut session = session_after_typing_on_page_one();
    session.set_selection_range(Some(jade_selection::SelectionRange::collapsed(
        jade_selection::TextPosition::new(63, 0),
    )));
    let dialog = session.toc_dialog(None);
    assert_eq!(dialog.replacing, None);
    session.apply_toc_dialog(&dialog).expect("insert a table");
    let paragraphs = exported_paragraphs(&session.document);
    assert!(
        paragraphs[63..]
            .iter()
            .any(|text| text.starts_with("Chapter") && text.ends_with("\t5")),
        "{:?}",
        &paragraphs[60..70]
    );
}

/// The numbers a table of contents saves against the ones its headings'
/// pages display in the reopened document.
#[track_caller]
fn assert_toc_numbers_are_settled(session: &LaidOutSession, index: usize) {
    use crate::word::references::toc::toc_page_results_at;
    let exported = session.document.export_docx().expect("export");
    let document = futures::executor::block_on(WordDocument::load(&exported, &Options::default()))
        .expect("reload");
    let mut renderer = recording_renderer();
    renderer.sync_word_document(&document);
    let model = document.document.clone().expect("document");
    for _ in 0..2 {
        renderer
            .render(&model, &Options::default())
            .expect("render");
    }
    let labels = renderer.displayed_page_labels();
    let saved = toc_page_results_at(&document, index);
    assert!(!saved.is_empty());
    for (name, number) in saved {
        let paragraph = document.bookmark_position(&name).expect("anchor").paragraph;
        let page = renderer
            .cached_paragraph_start_page(paragraph)
            .expect("laid out");
        assert_eq!(number, labels[page - 1].text, "{name} on page {page}");
    }
}

/// Sixty chapters, whose table takes more than a page: every heading moves
/// when it goes in. The saved numbers are those of the document with the
/// table, from one insertion or one update, and one undo takes both the
/// table and its numbers back.
#[test]
fn a_long_toc_saves_the_pages_it_moves_its_headings_to() {
    use crate::word::fields::{FieldHost, WordFields};
    use crate::word::references::toc::WordToc;
    let chapters: String = (1..=60)
        .map(|index| {
            format!(
                r#"<w:p><w:pPr><w:pStyle w:val="Heading1"/></w:pPr><w:r><w:t>Chapter {index}</w:t></w:r></w:p><w:p><w:r><w:t>text</w:t></w:r></w:p>"#
            )
        })
        .collect();
    let body = format!("{chapters}{}", section_properties("nextPage", ""));
    let mut session = laid_out_session(&body);
    session.lays_out_edits = true;
    let before = exported_paragraphs(&session.document);
    let dialog = session.toc_dialog(None);
    session.apply_toc_dialog(&dialog).expect("insert a table");
    assert_toc_numbers_are_settled(&session, 0);
    let inserted = exported_paragraphs(&session.document);
    assert_eq!(session.executor.undo_depth(), 1);

    // Forty more headings make the table longer still.
    let mut longer = session.document.export_docx().map(|_| laid_out_session(&{
        let more: String = (61..=100)
            .map(|index| format!(
                r#"<w:p><w:pPr><w:pStyle w:val="Heading1"/></w:pPr><w:r><w:t>Chapter {index}</w:t></w:r></w:p>"#
            ))
            .collect();
        let toc = r#"<w:p><w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText xml:space="preserve"> TOC \o "1-3" \h \z </w:instrText></w:r><w:r><w:fldChar w:fldCharType="separate"/></w:r><w:r><w:t>stale</w:t></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r></w:p>"#;
        format!("{toc}{chapters}{more}{}", section_properties("nextPage", ""))
    })).expect("export");
    longer.lays_out_edits = true;
    assert_eq!(longer.update_toc(false).expect("update"), 0);
    assert_toc_numbers_are_settled(&longer, 0);
    assert_eq!(longer.executor.undo_depth(), 1);
    longer
        .update_fields(
            crate::fields::FieldScope::Document,
            &FieldHost::default(),
            HashMap::new(),
        )
        .expect("F9");
    assert_toc_numbers_are_settled(&longer, 0);

    let mut context =
        crate::commands::CommandContext::new(&mut session.document, &mut session.selection);
    assert!(session.executor.undo(&mut context).expect("undo"));
    assert_eq!(exported_paragraphs(&session.document), before);
    let mut context =
        crate::commands::CommandContext::new(&mut session.document, &mut session.selection);
    assert!(session.executor.redo(&mut context).expect("redo"));
    assert_eq!(exported_paragraphs(&session.document), inserted);
}

/// A gallery table over sections that restart and format their numbers
/// saves what their pages display.
#[test]
fn a_gallery_toc_saves_section_page_labels() {
    use crate::word::references::toc::WordToc;
    use crate::word_document::BuiltInToc;
    let chapter = |text: &str, section: &str| {
        format!(
            r#"<w:p><w:pPr><w:pStyle w:val="Heading1"/></w:pPr><w:r><w:t>{text}</w:t></w:r></w:p><w:p><w:pPr>{section}</w:pPr></w:p>"#
        )
    };
    let body = format!(
        "{}{}{}{}",
        chapter("Front", &section_properties("nextPage", ROMAN_RESTART)),
        chapter(
            "Main",
            &section_properties("nextPage", r#"<w:pgNumType w:start="5"/>"#)
        ),
        r#"<w:p><w:pPr><w:pStyle w:val="Heading1"/></w:pPr><w:r><w:t>End</w:t></w:r></w:p>"#,
        section_properties("nextPage", ""),
    );
    let mut session = laid_out_session(&body);
    session.lays_out_edits = true;
    assert_eq!(
        session.insert_built_in_toc(BuiltInToc::Automatic1),
        Ok(Some(0))
    );
    let paragraphs = exported_paragraphs(&session.document);
    assert_eq!(paragraphs[..4], ["内容", "Front\ti", "Main\t5", "End\t6"]);
    assert_toc_numbers_are_settled(&session, 0);
}

/// Only a code that reads page data lays the document out first: AUTHOR
/// or DATE after a bounded pass leaves the layout as it was.
#[test]
fn inserting_a_field_without_page_data_does_not_complete_the_layout() {
    use crate::word::fields::{FieldHost, WordFields};
    use crate::word::WordSession;
    for code in ["AUTHOR", "DATE \\@ \"yyyy\"", "STYLEREF \"Heading 1\""] {
        assert!(!crate::fields::code_reads_pages(code), "{code}");
    }
    for code in [
        "PAGE",
        "PAGEREF target \\h",
        "NUMPAGES",
        "SECTIONPAGES",
        "IF { PAGE } = 1 \"a\" \"b\"",
        "DOCPROPERTY Pages",
        "TOC \\o \"1-3\"",
    ] {
        assert!(crate::fields::code_reads_pages(code), "{code}");
    }
    let mut session = session_after_typing_on_page_one();
    session.set_selection_range(Some(jade_selection::SelectionRange::collapsed(
        jade_selection::TextPosition::new(63, 1),
    )));
    session
        .insert_field_code("AUTHOR", &FieldHost::default())
        .expect("insert the field");
    assert!(!session.renderer.last_layout_complete());
}

/// F9 on a session that cannot lay out the rest: the TOC entry on the page
/// the bounded pass did not reach keeps the number it had ("9"), as a
/// PAGEREF does, rather than the generated "1".
#[test]
fn f9_keeps_a_toc_entrys_number_on_a_page_not_laid_out() {
    use crate::word::fields::{FieldHost, WordFields};
    let toc = format!(
        "<w:r><w:t>Chapter</w:t></w:r><w:r><w:tab/></w:r>{}",
        complex_field("PAGEREF _Toc100 \\h", "9")
    );
    let mut session = session_after_typing_on_page_one_with(&toc);
    session.can_layout = false;
    session
        .update_fields(
            crate::fields::FieldScope::Document,
            &FieldHost::default(),
            HashMap::new(),
        )
        .expect("update the fields");
    assert_eq!(exported_paragraphs(&session.document)[0], "Chapter\t9");
}

/// From the review: with the caret in a two-paragraph table of figures,
/// the new table of contents goes inside that field and is no table of
/// its own. The later table's numbers ("Beta 20", "Gamma 40") must not be
/// relabelled as if they were the new table's.
#[test]
fn inserting_a_toc_inside_another_table_relabels_no_other_table() {
    use crate::word::references::toc::WordToc;
    let heading = |id: usize, name: &str, text: &str| {
        format!(
            r#"<w:p><w:pPr><w:pStyle w:val="Heading1"/></w:pPr><w:bookmarkStart w:id="{id}" w:name="{name}"/><w:r><w:t>{text}</w:t></w:r><w:bookmarkEnd w:id="{id}"/></w:p>"#
        )
    };
    let body = format!(
        r#"<w:p><w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText xml:space="preserve"> TOC \h \z \c "Figure" </w:instrText></w:r><w:r><w:fldChar w:fldCharType="separate"/></w:r><w:r><w:t>Figure 1</w:t></w:r></w:p><w:p><w:r><w:t>Figure 2</w:t></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r></w:p><w:p><w:r><w:t>x</w:t></w:r></w:p><w:p><w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText xml:space="preserve"> TOC \o "1-3" \h </w:instrText></w:r><w:r><w:fldChar w:fldCharType="separate"/></w:r><w:r><w:t>Beta</w:t></w:r><w:r><w:tab/></w:r>{}</w:p><w:p><w:r><w:t>Gamma</w:t></w:r><w:r><w:tab/></w:r>{}<w:r><w:fldChar w:fldCharType="end"/></w:r></w:p>{}{}{}"#,
        complex_field("PAGEREF _Toc1 \\h", "20"),
        complex_field("PAGEREF _Toc2 \\h", "40"),
        heading(1, "_Toc1", "Beta"),
        heading(2, "_Toc2", "Gamma"),
        section_properties("nextPage", ""),
    );
    let mut session = laid_out_session(&body);
    let dialog = session.toc_dialog(None);
    assert_eq!(dialog.replacing, None);
    session.apply_toc_dialog(&dialog).expect("insert a table");
    let paragraphs = exported_paragraphs(&session.document);
    assert!(
        paragraphs.iter().any(|text| text == "Beta\t20")
            && paragraphs.iter().any(|text| text == "Gamma\t40"),
        "{paragraphs:?}"
    );
}

/// A bounded edit that asked for its downstream, on the stable-edit path
/// armed by a dirty paragraph alone (no completed pagination to keep), whose
/// layout then changed: there are no cells to hand over with the selection
/// tail, so nothing is handed over, and the tail the pass parked is
/// discarded rather than left parked until the next edit.
#[test]
fn an_unstable_edit_without_cells_leaves_no_tail_parked() {
    let body: String = (0..40)
        .map(|index| format!("<w:p><w:r><w:t>p{index}</w:t></w:r></w:p>"))
        .chain(std::iter::once(format!(
            "<w:p><w:pPr>{}</w:pPr></w:p>",
            section_properties("nextPage", "")
        )))
        .collect();
    let options = Options::default();
    let data = package(&body, "<w:r><w:t>F</w:t></w:r>");
    let word_doc = futures::executor::block_on(WordDocument::load(&data, &options)).expect("load");
    let base = word_doc.document.clone().expect("document");
    let mut edited: Document = (*base).clone();
    if let Some(body) = edited.body.as_mut() {
        if let BodyElement::Paragraph(paragraph) = &mut body.elements[1] {
            // Wraps onto several lines: the edit's layout does not stand.
            paragraph.runs.first_mut().expect("run").text = "word ".repeat(80);
        }
    }
    let edited = Rc::new(edited);

    let mut renderer = recording_renderer();
    renderer.sync_word_document(&word_doc);
    for _ in 0..2 {
        renderer.render(&base, &options).expect("layout");
    }
    let paragraphs_before = renderer.selection_manager().paragraphs().len();
    assert!(paragraphs_before > 2);
    let height = renderer.cached_paragraph_height(1).expect("laid out");
    renderer.clear_dirty_regions();
    renderer.set_aside_edit_downstream(1);
    renderer.set_incremental_dirty_from(1);
    renderer.set_fast_replay_trigger(1, height);
    renderer.render(&edited, &options).expect("the edit");

    assert!(!renderer.last_fast_replay_stable());
    assert!(renderer.take_edit_downstream().is_none());
    assert!(!renderer.selection_manager().has_parked_selection_suffix());
}

/// Laid out only through page 1, as a lazily opened document is: a
/// two-page front section in lower-roman numerals, then a decimal section
/// restarting at 1 over three pages. "Alpha" is marked on page ii and on
/// page 3, "Beta" over the bookmark `span` (pages 1–2), and the citation
/// "Smith v. Jones" on page ii. The INDEX and the TOA close the document.
fn lazy_index_session() -> LaidOutSession {
    let page_break = "<w:pageBreakBefore/>";
    let text = |text: &str| format!(r#"<w:r><w:t xml:space="preserve">{text}</w:t></w:r>"#);
    let alpha = complex_field(r#"XE "Alpha""#, "");
    let body = [
        format!("<w:p>{}</w:p>", text("Preface")),
        format!(
            "<w:p><w:pPr>{page_break}{}</w:pPr>{}{alpha}{}</w:p>",
            section_properties("nextPage", ROMAN_RESTART),
            text("Alpha front"),
            complex_field(r#"TA \l "Smith v. Jones" \s "Smith" \c 1"#, ""),
        ),
        format!(
            r#"<w:p><w:bookmarkStart w:id="0" w:name="span"/>{}{}</w:p>"#,
            text("Body"),
            complex_field(r#"XE "Beta" \r "span""#, ""),
        ),
        format!(
            r#"<w:p><w:pPr>{page_break}</w:pPr>{}<w:bookmarkEnd w:id="0"/></w:p>"#,
            text("Beta end"),
        ),
        format!(
            "<w:p><w:pPr>{page_break}</w:pPr>{}{alpha}</w:p>",
            text("Alpha again"),
        ),
        format!(
            "<w:p>{}</w:p>",
            complex_field(r#"INDEX \e ", " \c "1""#, "index")
        ),
        format!(
            "<w:p>{}</w:p>",
            complex_field(r#"TOA \h \c "1" \p"#, "authorities")
        ),
        section_properties("nextPage", r#"<w:pgNumType w:start="1"/>"#),
    ]
    .concat();
    let data = package(&body, &complex_field("PAGE", "1"));
    let document =
        futures::executor::block_on(WordDocument::load(&data, &Options::default())).expect("load");
    let mut renderer = recording_renderer();
    renderer.sync_word_document(&document);
    let model = document.document.clone().expect("document");
    renderer.set_layout_page_limit(Some(1));
    renderer
        .render(&model, &Options::default())
        .expect("render page 1");
    assert!(!renderer.last_layout_complete());
    LaidOutSession {
        document,
        renderer,
        selection: Some(jade_selection::SelectionRange::collapsed(
            jade_selection::TextPosition::new(0, 0),
        )),
        executor: crate::commands::CommandExecutor::new(),
        labels: true,
        can_layout: true,
        lays_out_edits: false,
    }
}

/// Updating the index lays the rest of the document out first and writes
/// each page's displayed label, in physical page order: "ii, 3" (not the
/// physical "2, 5", nor the labels' own order "3, ii"), and the bookmarked
/// range as "1–2".
#[test]
fn an_index_update_in_a_lazy_layout_writes_the_displayed_labels() {
    use crate::word::references::index::WordIndex;
    let mut session = lazy_index_session();
    assert_eq!(session.update_indexes(), Ok(1));
    let paragraphs = exported_paragraphs(&session.document);
    assert_eq!(
        paragraphs[5..7],
        ["Alpha, ii, 3", "Beta, 1–2"],
        "{paragraphs:?}"
    );
}

/// The table of authorities the same: the citation on page ii says "ii".
#[test]
fn a_toa_update_in_a_lazy_layout_writes_the_displayed_label() {
    use crate::word::references::index::WordIndex;
    let mut session = lazy_index_session();
    assert_eq!(session.update_tables_of_authorities(), Ok(1));
    let paragraphs = exported_paragraphs(&session.document);
    assert_eq!(
        paragraphs[6..8],
        ["判例", "Smith v. Jones\tii"],
        "{paragraphs:?}"
    );
}

/// A session that cannot lay the rest out leaves both tables as they were
/// and says so, rather than writing entries without their page numbers.
#[test]
fn without_a_complete_layout_the_index_and_toa_are_left_as_they_were() {
    use crate::word::references::index::WordIndex;
    let mut session = lazy_index_session();
    session.can_layout = false;
    let before = exported_paragraphs(&session.document);
    assert!(session.update_indexes().is_err());
    assert!(session.update_tables_of_authorities().is_err());
    assert_eq!(exported_paragraphs(&session.document), before);
    assert_eq!(before[5..7], ["index", "authorities"], "{before:?}");
}

/// `\h` makes a cross-reference follow its target when clicked; Word sets
/// its text as the text around it, and only a link in link colours.
#[test]
fn a_cross_reference_is_not_painted_as_a_link() {
    let link_color = |content: &str| {
        let data = forward_reference(content, "");
        let word_doc =
            futures::executor::block_on(WordDocument::load(&data, &Options::default())).unwrap();
        let mut renderer = recording_renderer();
        renderer.sync_word_document(&word_doc);
        renderer
            .render(word_doc.document.as_ref().unwrap(), &Options::default())
            .unwrap();
        let ops = renderer.host.painter().inner().ops();
        ops.iter().any(
            |op| matches!(op, Op::SetFillStyle(color) if color.eq_ignore_ascii_case("#0563C1")),
        )
    };
    for code in ["REF target", "PAGEREF target"] {
        let field =
            format!(r#"<w:fldSimple w:instr=" {code} \h "><w:r><w:t>T</w:t></w:r></w:fldSimple>"#);
        assert!(!link_color(&field), "{code}");
    }
    assert!(link_color(
        r#"<w:hyperlink w:anchor="target"><w:r><w:t>T</w:t></w:r></w:hyperlink>"#
    ));
}

/// A full capture is compared with what Word prints: a field out of date in
/// the file is captured at the value Word prints, in the body and in a table,
/// and the page goes on showing the saved result.
#[test]
fn a_full_capture_has_the_fields_word_prints() {
    let fields = r#"<w:p><w:fldSimple w:instr=" IF 1 = 1 &quot;now&quot; &quot;no&quot; "><w:r><w:t>stale</w:t></w:r></w:fldSimple><w:r><w:t>,</w:t></w:r><w:fldSimple w:instr=" REF empty "><w:r><w:t>gone</w:t></w:r></w:fldSimple><w:r><w:t>.</w:t></w:r></w:p>"#;
    let body = format!(
        r#"<w:p><w:r><w:t>T</w:t></w:r><w:bookmarkStart w:id="0" w:name="empty"/><w:bookmarkEnd w:id="0"/></w:p>{fields}<w:tbl><w:tblGrid><w:gridCol w:w="3600"/></w:tblGrid><w:tr><w:tc><w:tcPr><w:tcW w:w="3600" w:type="dxa"/></w:tcPr>{fields}</w:tc></w:tr></w:tbl><w:p/>{}"#,
        section_properties("nextPage", ""),
    );
    let data = package(&body, "");
    let word_doc =
        futures::executor::block_on(WordDocument::load(&data, &Options::default())).expect("load");
    let mut renderer = recording_renderer();
    renderer.sync_word_document(&word_doc);
    renderer
        .render(word_doc.document.as_ref().unwrap(), &Options::default())
        .expect("render");
    let text = |lines: &[LayoutLineDebug]| -> String {
        (lines.iter())
            .flat_map(|line| &line.fragments)
            .flat_map(|fragment| &fragment.glyphs)
            .map(|glyph| glyph.text.as_str())
            .collect()
    };
    let shown = "Tstale,gone.stale,gone.";
    assert_eq!(text(&renderer.layout_debug_lines()), shown);
    let captured = renderer.capture_full_layout_debug().expect("capture");
    assert_eq!(text(&captured.body_lines), "Tnow,.now,.");
    assert_eq!(text(&renderer.layout_debug_lines()), shown);
}
