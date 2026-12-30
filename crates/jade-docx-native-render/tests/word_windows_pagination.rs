//! Page and section flow rules measured in Windows Word 16.0.19127.20936
//! (Print Layout EMF glyph origins of generated probe documents).
//!
//! Every body line is exactly 12pt high, so a Letter page with one-inch
//! margins holds 54 of them and the assertions do not depend on a font.
mod common;

use common::{open_bytes, Doc};
use jade_docx_layout::line_metrics::{set_word_layout_platform, WordLayoutPlatform};
use std::io::Write;

const LINE_PX: f64 = 16.0;
const LINES_PER_PAGE: usize = 54;
const MARGINS: &str = r#"<w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440" w:header="720" w:footer="720" w:gutter="0"/>"#;

fn section(properties: &str, margins: &str) -> String {
    let (kind, rest) = match properties.strip_prefix("<w:type ") {
        Some(tail) => {
            let end = tail.find("/>").unwrap() + "<w:type ".len() + 2;
            properties.split_at(end)
        }
        None => ("", properties),
    };
    format!(r#"<w:sectPr>{kind}<w:pgSz w:w="12240" w:h="15840"/>{margins}{rest}</w:sectPr>"#)
}

fn para(properties: &str, content: &str) -> String {
    format!("<w:p><w:pPr>{properties}</w:pPr>{content}</w:p>")
}

fn text(value: &str) -> String {
    format!(r#"<w:r><w:t xml:space="preserve">{value}</w:t></w:r>"#)
}

fn lines(count: usize) -> String {
    (0..count).map(|_| para("", &text("Line"))).collect()
}

fn docx(body: &str, final_section: &str, compatibility_mode: u32) -> Vec<u8> {
    const W: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
    const CONTENT: &str = "application/vnd.openxmlformats-officedocument.wordprocessingml";
    const REL: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
    let parts = [
        (
            "[Content_Types].xml",
            format!(
                r#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/word/document.xml" ContentType="{CONTENT}.document.main+xml"/><Override PartName="/word/styles.xml" ContentType="{CONTENT}.styles+xml"/><Override PartName="/word/settings.xml" ContentType="{CONTENT}.settings+xml"/></Types>"#
            ),
        ),
        (
            "_rels/.rels",
            format!(
                r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="{REL}/officeDocument" Target="word/document.xml"/></Relationships>"#
            ),
        ),
        (
            "word/_rels/document.xml.rels",
            format!(
                r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rIdStyles" Type="{REL}/styles" Target="styles.xml"/><Relationship Id="rIdSettings" Type="{REL}/settings" Target="settings.xml"/></Relationships>"#
            ),
        ),
        (
            "word/styles.xml",
            format!(
                r#"<w:styles xmlns:w="{W}"><w:docDefaults><w:rPrDefault><w:rPr><w:rFonts w:ascii="Times New Roman" w:hAnsi="Times New Roman" w:eastAsia="Times New Roman" w:cs="Times New Roman"/><w:sz w:val="20"/><w:szCs w:val="20"/></w:rPr></w:rPrDefault><w:pPrDefault><w:pPr><w:spacing w:before="0" w:after="0" w:line="240" w:lineRule="exact"/></w:pPr></w:pPrDefault></w:docDefaults><w:style w:type="paragraph" w:default="1" w:styleId="Normal"><w:name w:val="Normal"/></w:style></w:styles>"#
            ),
        ),
        (
            "word/settings.xml",
            format!(
                r#"<w:settings xmlns:w="{W}"><w:defaultTabStop w:val="720"/><w:compat><w:compatSetting w:name="compatibilityMode" w:uri="http://schemas.microsoft.com/office/word" w:val="{compatibility_mode}"/></w:compat></w:settings>"#
            ),
        ),
        (
            "word/document.xml",
            format!(
                r#"<w:document xmlns:w="{W}"><w:body>{body}{final_section}</w:body></w:document>"#
            ),
        ),
    ];
    let mut out = Vec::new();
    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(&mut out));
    for (name, content) in parts {
        zip.start_file(name, zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.write_all(content.as_bytes()).unwrap();
    }
    zip.finish().unwrap();
    out
}

fn open(body: &str, final_section: &str) -> Doc {
    open_in_mode(body, final_section, 15)
}

fn open_in_mode(body: &str, final_section: &str, compatibility_mode: u32) -> Doc {
    set_word_layout_platform(WordLayoutPlatform::Windows);
    open_bytes(&docx(body, final_section, compatibility_mode))
}

/// An empty paragraph that only carries a section's properties.
fn section_mark(properties: &str) -> String {
    para(&section(properties, MARGINS), "")
}

/// The caret's x at the end of `paragraph`.
fn x_of(document: &mut Doc, paragraph: usize) -> f64 {
    let offset = document.caret_text(paragraph).unwrap().chars().count();
    document.place_caret(paragraph, offset).expect("a caret").x
}

/// Zero-based page and the caret's distance below that page's top edge, for
/// a caret at the end of `paragraph`.
fn end_of(document: &mut Doc, paragraph: usize) -> (usize, f64) {
    let offset = document
        .caret_text(paragraph)
        .unwrap_or_else(|| panic!("paragraph {paragraph}"))
        .chars()
        .count();
    let caret = document.place_caret(paragraph, offset).expect("a caret");
    document.page_and_offset(caret.document_y)
}

fn assert_at(actual: (usize, f64), page: usize, y: f64, what: &str) {
    assert!(
        actual.0 == page && (actual.1 - y).abs() < 0.5,
        "{what}: page {} y {}, expected page {page} y {y}",
        actual.0,
        actual.1
    );
}

const SPACED: &str = r#"<w:spacing w:before="480" w:after="480"/>"#;
const PAGE_BREAK: &str = r#"<w:r><w:br w:type="page"/></w:r>"#;

#[test]
fn before_spacing_is_omitted_at_the_top_of_a_page_the_flow_reaches() {
    // word-windows-feature-pagination-space-before-after-46: the paragraph
    // after a full page starts page 2 at the top margin, and its after
    // spacing still separates it from the next one.
    let body = lines(LINES_PER_PAGE) + &para(SPACED, &text("Spaced")) + &para("", &text("After"));
    let mut document = open(&body, &section("", MARGINS));
    let (_, top) = end_of(&mut document, 0);
    assert_at(
        end_of(&mut document, LINES_PER_PAGE - 1),
        0,
        top + 53.0 * LINE_PX,
        "last line",
    );
    assert_at(
        end_of(&mut document, LINES_PER_PAGE),
        1,
        top,
        "spaced paragraph",
    );
    assert_at(
        end_of(&mut document, LINES_PER_PAGE + 1),
        1,
        top + LINE_PX + 32.0,
        "following paragraph",
    );
}

#[test]
fn before_spacing_is_omitted_when_the_gap_itself_overflows_the_page() {
    // A 36pt gap below 53 lines does not fit the 12pt left on the page: the
    // paragraph moves to page 2 and drops the gap there.
    let body = lines(LINES_PER_PAGE - 1) + &para(r#"<w:spacing w:before="720"/>"#, &text("Spaced"));
    let mut document = open(&body, &section("", MARGINS));
    let (_, top) = end_of(&mut document, 0);
    assert_at(
        end_of(&mut document, LINES_PER_PAGE - 1),
        1,
        top,
        "spaced paragraph",
    );
}

#[test]
fn before_spacing_follows_a_paragraphs_leading_page_break() {
    // word-windows-feature-pagination-space-before-manual-break: the text
    // after the break sits 24pt below the top margin of page 2.
    let body = lines(3)
        + &para(SPACED, &format!("{PAGE_BREAK}{}", text("After the break")))
        + &para("", &text("After"));
    let mut document = open(&body, &section("", MARGINS));
    let (_, top) = end_of(&mut document, 0);
    assert_at(
        end_of(&mut document, 3),
        1,
        top + 32.0,
        "text after the break",
    );
    assert_at(
        end_of(&mut document, 4),
        1,
        top + 32.0 + LINE_PX + 32.0,
        "following paragraph",
    );
}

#[test]
fn before_spacing_after_a_leading_page_break_collapses_with_the_preceding_after_spacing() {
    // The text after the break takes the 24pt before spacing less the after
    // spacing of the paragraph above (6pt, 12pt, 24pt), whatever page
    // boundary lies between the two: none, a manual break ending that
    // paragraph, pageBreakBefore (in every compatibility mode) or a section
    // start. The committed word-windows-edge-page-break-leading-after-terminal
    // and -leading-page-break-before baselines have 12pt before below 16pt
    // after: the text sits at the top margin.
    let before = r#"<w:spacing w:before="480"/>"#;
    let leading = |properties: &str| {
        para(
            &format!("{properties}{before}"),
            &format!("{PAGE_BREAK}{}", text("After the break")),
        )
    };
    for (after, gap) in [(0, 32.0), (120, 24.0), (240, 16.0), (480, 0.0), (720, 0.0)] {
        let after = format!(r#"<w:spacing w:after="{after}"/>"#);
        let previous = para(&after, &text("Previous"));
        let breaking = para(&after, &format!("{}{PAGE_BREAK}", text("Previous")));
        let mark = para(
            &format!("{after}{}", section("", MARGINS)),
            &text("Previous"),
        );
        // (body, the section the document ends with, compatibility mode, text page)
        let cases = [
            (format!("{previous}{}", leading("")), "", 15, 1),
            (format!("{breaking}{}", leading("")), "", 15, 2),
            (format!("{breaking}{}", leading("")), "", 12, 2),
            (
                format!("{previous}{}", leading("<w:pageBreakBefore/>")),
                "",
                15,
                2,
            ),
            (
                format!("{previous}{}", leading("<w:pageBreakBefore/>")),
                "",
                14,
                2,
            ),
            (format!("{mark}{}", leading("")), NEXT_PAGE, 15, 2),
        ];
        for (index, (body, kind, mode, page)) in cases.into_iter().enumerate() {
            let body = lines(3) + &body + &para("", &text("After"));
            let mut document = open_in_mode(&body, &section(kind, MARGINS), mode);
            let (_, top) = end_of(&mut document, 0);
            let what = format!("case {index}, after {after}");
            assert_at(end_of(&mut document, 4), page, top + gap, &what);
            assert_at(end_of(&mut document, 5), page, top + gap + LINE_PX, &what);
        }
    }
}

#[test]
fn before_spacing_after_a_leading_page_break_collapses_across_a_full_page() {
    // 52 lines and a paragraph with 6pt after leave 6pt of page 1: the next
    // paragraph's break has no room there and its text starts page 2,
    // 24pt - 6pt below the top margin.
    let body = lines(LINES_PER_PAGE - 2)
        + &para(r#"<w:spacing w:after="120"/>"#, &text("Previous"))
        + &para(
            r#"<w:spacing w:before="480"/>"#,
            &format!("{PAGE_BREAK}{}", text("After the break")),
        );
    let mut document = open(&body, &section("", MARGINS));
    let (_, top) = end_of(&mut document, 0);
    assert_at(
        end_of(&mut document, LINES_PER_PAGE - 1),
        1,
        top + 24.0,
        "text after the break",
    );
}

#[test]
fn before_spacing_is_omitted_after_a_break_inside_the_paragraph() {
    // `Head<br/>Tail`: the head takes the spacing on page 1 and the tail
    // starts page 2 at the top margin.
    let body = lines(3)
        + &para(
            SPACED,
            &format!("{}{PAGE_BREAK}{}", text("Head"), text("Tail")),
        );
    let mut document = open(&body, &section("", MARGINS));
    let (_, top) = end_of(&mut document, 0);
    assert_at(end_of(&mut document, 3), 1, top, "tail");
}

const CONTINUOUS: &str = r#"<w:type w:val="continuous"/>"#;
const NEXT_PAGE: &str = r#"<w:type w:val="nextPage"/>"#;
const TWO_COLUMNS: &str = r#"<w:cols w:num="2" w:space="720"/>"#;

#[test]
fn an_empty_section_break_paragraph_takes_no_line() {
    // word-windows-feature-section-type-continuous: the next section's
    // first line follows the previous section's last line directly, even
    // when the mark carries spacing of its own.
    for mark in [
        section_mark(""),
        para(
            &format!(
                r#"<w:spacing w:before="240" w:after="240"/>{}"#,
                section("", MARGINS)
            ),
            "",
        ),
    ] {
        let body = lines(3) + &mark + &para("", &text("Second"));
        let mut document = open(&body, &section(CONTINUOUS, MARGINS));
        let (_, top) = end_of(&mut document, 0);
        assert_at(
            end_of(&mut document, 4),
            0,
            top + 3.0 * LINE_PX,
            "second section",
        );
    }
}

#[test]
fn a_section_break_paragraph_that_opens_its_section_keeps_its_line() {
    // Two marks in a row: the second is the only paragraph of its section
    // and Word gives it a line.
    let body =
        lines(3) + &section_mark("") + &section_mark(CONTINUOUS) + &para("", &text("Second"));
    let mut document = open(&body, &section(CONTINUOUS, MARGINS));
    let (_, top) = end_of(&mut document, 0);
    assert_at(
        end_of(&mut document, 5),
        0,
        top + 4.0 * LINE_PX,
        "second section",
    );
}

#[test]
fn a_section_break_paragraph_never_overflows_a_full_page() {
    // A full page, then the mark: the next section starts page 2, not 3,
    // whether the mark has no line or (opening its own section) one line.
    for (marks, kind) in [
        (section_mark(""), NEXT_PAGE),
        (section_mark(""), CONTINUOUS),
        (section_mark("") + &section_mark(CONTINUOUS), NEXT_PAGE),
        (section_mark("") + &section_mark(CONTINUOUS), CONTINUOUS),
    ] {
        let count = marks.matches("<w:p>").count();
        let body = lines(LINES_PER_PAGE) + &marks + &para("", &text("Second"));
        let mut document = open(&body, &section(kind, MARGINS));
        let (_, top) = end_of(&mut document, 0);
        assert_at(
            end_of(&mut document, LINES_PER_PAGE + count),
            1,
            top,
            &format!("{count} marks before a {kind} section"),
        );
    }
}

#[test]
fn balanced_columns_do_not_count_the_section_break_paragraph() {
    // word-windows-feature-section-continuous-columns-overflow and its
    // 40-line probe: an even number of lines splits evenly, the mark
    // adding no line to the second column.
    let body = lines(5)
        + &section_mark("")
        + &lines(40)
        + &section_mark(&format!("{CONTINUOUS}{TWO_COLUMNS}"))
        + &para("", &text("Tail"));
    let mut document = open(&body, &section(CONTINUOUS, MARGINS));
    let (_, top) = end_of(&mut document, 0);
    let columns_top = top + 5.0 * LINE_PX;
    let first = 6;
    assert_at(
        end_of(&mut document, first),
        0,
        columns_top,
        "first column line",
    );
    assert_at(
        end_of(&mut document, first + 19),
        0,
        columns_top + 19.0 * LINE_PX,
        "last line of column one",
    );
    assert_at(
        end_of(&mut document, first + 20),
        0,
        columns_top,
        "first line of column two",
    );
    assert!(x_of(&mut document, first + 20) > x_of(&mut document, first) + 200.0);
    assert_at(
        end_of(&mut document, first + 41),
        0,
        columns_top + 20.0 * LINE_PX,
        "tail below the balanced columns",
    );
}

#[test]
fn a_next_column_section_starts_a_page_from_compatibility_mode_15() {
    // word-windows-feature-section-next-column and its mode probes: three
    // lines in column one of two, then a nextColumn section with the same
    // columns. Modes up to 14 continue at the top of column two; mode 15
    // starts page 2.
    let next_column = format!(r#"<w:type w:val="nextColumn"/>{TWO_COLUMNS}"#);
    let body =
        lines(3) + &para(&section(TWO_COLUMNS, MARGINS), &text("Left")) + &para("", &text("Right"));
    for mode in [12, 14] {
        let mut document = open_in_mode(&body, &section(&next_column, MARGINS), mode);
        let (_, top) = end_of(&mut document, 0);
        assert_at(end_of(&mut document, 4), 0, top, &format!("mode {mode}"));
        assert!(
            x_of(&mut document, 4) > x_of(&mut document, 3) + 200.0,
            "mode {mode}"
        );
    }
    let mut document = open_in_mode(&body, &section(&next_column, MARGINS), 15);
    let (_, top) = end_of(&mut document, 0);
    assert_at(end_of(&mut document, 4), 1, top, "mode 15");
    assert!(x_of(&mut document, 4) < x_of(&mut document, 0) + 100.0);
}

#[test]
fn a_continuous_section_with_new_margins_stays_on_the_page() {
    // word-windows-feature-section-continuous-margins and its probes: the
    // section starts below the previous one with its own side margins. The
    // page keeps the top and bottom margins it started with; the section's
    // own apply from the next page.
    const WIDE: &str = r#"<w:pgMar w:top="2880" w:right="1440" w:bottom="2880" w:left="2880" w:header="720" w:footer="720" w:gutter="0"/>"#;
    const INCH_PX: f64 = 96.0;
    let body = lines(3) + &section_mark("") + &lines(LINES_PER_PAGE);
    let mut document = open(&body, &section(CONTINUOUS, WIDE));
    let (_, top) = end_of(&mut document, 0);
    let first = 4;
    assert_at(
        end_of(&mut document, first),
        0,
        top + 3.0 * LINE_PX,
        "section start",
    );
    assert!((x_of(&mut document, first) - x_of(&mut document, 0) - INCH_PX).abs() < 0.5);
    let fits = LINES_PER_PAGE - 3;
    assert_at(
        end_of(&mut document, first + fits - 1),
        0,
        top + (LINES_PER_PAGE as f64 - 1.0) * LINE_PX,
        "last line above the first page's own bottom margin",
    );
    assert_at(
        end_of(&mut document, first + fits),
        1,
        top + INCH_PX,
        "first line below the section's top margin",
    );
}

#[test]
fn balanced_columns_share_every_line_of_wrapped_paragraphs() {
    // Six equal paragraphs of several lines each balance as three and
    // three, not as the first lines of one paragraph against the rest.
    let wrapped = para("", &text(&"word ".repeat(70)));
    let body = lines(2)
        + &section_mark("")
        + &wrapped.repeat(6)
        + &section_mark(&format!("{CONTINUOUS}{TWO_COLUMNS}"))
        + &para("", &text("Tail"));
    let mut document = open(&body, &section(CONTINUOUS, MARGINS));
    let first = 3;
    let (page, bottom) = end_of(&mut document, first + 2);
    assert_at(
        end_of(&mut document, first + 5),
        page,
        bottom,
        "column two's last line",
    );
    assert!(x_of(&mut document, first + 3) > x_of(&mut document, first) + 200.0);
    assert!((x_of(&mut document, first + 2) - x_of(&mut document, first)).abs() < 0.5);
    assert_at(
        end_of(&mut document, first + 7),
        page,
        bottom + LINE_PX,
        "tail",
    );
}

#[test]
fn cell_text_fits_by_its_advances() {
    // The ink of an italic `f` reaches past its advance. Word keeps the word
    // on the line of a cell that holds the advances: 154.6pt of text stays on
    // one line in a 156pt cell.
    let words = r#"<w:r><w:rPr><w:i/></w:rPr><w:t xml:space="preserve">half of half</w:t></w:r>"#;
    let mut document = open(&para("", words), &section("", MARGINS));
    let start = document.place_caret(0, 0).expect("a caret").x;
    let twips = ((x_of(&mut document, 0) - start) * 15.0).ceil() as u32;
    let line_count = |text_twips: u32| {
        // An unstyled cell has 0.5pt margins.
        let table = format!(
            r#"<w:tbl><w:tblPr><w:tblLayout w:type="fixed"/></w:tblPr><w:tblGrid><w:gridCol w:w="{0}"/></w:tblGrid><w:tr><w:tc><w:tcPr><w:tcW w:w="{0}" w:type="dxa"/></w:tcPr>{1}</w:tc></w:tr></w:tbl>"#,
            text_twips + 20,
            para("", words),
        );
        let mut document = open(&(table + &para("", "")), &section("", MARGINS));
        let first = document.place_caret(0, 0).expect("a caret").document_y;
        let end = document.caret_text(0).unwrap().chars().count();
        let last = document.place_caret(0, end).expect("a caret").document_y;
        1 + ((last - first) / LINE_PX).round() as usize
    };
    assert_eq!(line_count(twips + 1), 1);
    assert_eq!(line_count(twips - 20), 2);
}

/// A one-cell table holding a two-column table whose first column is one
/// merged cell over a row per entry of `sides`.
fn nested_merge(owner: &str, sides: &[String]) -> String {
    let rows: String = sides
        .iter()
        .enumerate()
        .map(|(index, side)| {
            let (merge, content) = if index == 0 {
                (r#"<w:vMerge w:val="restart"/>"#, owner.to_string())
            } else {
                ("<w:vMerge/>", para("", ""))
            };
            format!(
                r#"<w:tr><w:tc><w:tcPr><w:tcW w:w="4000" w:type="dxa"/>{merge}</w:tcPr>{content}</w:tc><w:tc><w:tcPr><w:tcW w:w="4000" w:type="dxa"/></w:tcPr>{side}</w:tc></w:tr>"#
            )
        })
        .collect();
    format!(
        r#"<w:tbl><w:tblPr><w:tblW w:w="9000" w:type="dxa"/></w:tblPr><w:tblGrid><w:gridCol w:w="9000"/></w:tblGrid><w:tr><w:tc><w:tcPr><w:tcW w:w="9000" w:type="dxa"/></w:tcPr><w:tbl><w:tblPr><w:tblW w:w="8000" w:type="dxa"/></w:tblPr><w:tblGrid><w:gridCol w:w="4000"/><w:gridCol w:w="4000"/></w:tblGrid>{rows}</w:tbl>{}</w:tc></w:tr></w:tbl>{}"#,
        para("", &text("Host end")),
        para("", &text("After"))
    )
}

fn numbered(prefix: &str, count: usize) -> String {
    (0..count)
        .map(|index| para("", &text(&format!("{prefix}{index}"))))
        .collect()
}

/// Every labelled paragraph with its page and caret position.
fn placed(document: &mut Doc) -> Vec<(String, usize, f64)> {
    let count = document.paragraph_count();
    let mut placed = Vec::new();
    for paragraph in 0..count {
        let label = document.caret_text(paragraph).unwrap_or_default();
        if !label.is_empty() {
            let (page, y) = end_of(document, paragraph);
            placed.push((label, page, y));
        }
    }
    placed
}

fn assert_nested_merge_flows(owner: &str, sides: &[String], labels: usize) {
    let mut document = open(&nested_merge(owner, sides), &section("", MARGINS));
    let placed = placed(&mut document);
    assert_eq!(placed.len(), labels + 2, "{placed:?}");
    let pages = document.page_count();
    for (label, page, y) in &placed {
        assert!(*page < pages, "{label}: page {page} of {pages}");
        assert!((96.0..=960.5).contains(y), "{label}: page {page} y {y}");
    }
    let owner: Vec<_> = placed.iter().filter(|p| p.0.starts_with('m')).collect();
    for pair in owner.windows(2) {
        let (above, below) = (pair[0], pair[1]);
        assert!(
            (below.1 == above.1 && below.2 > above.2) || below.1 == above.1 + 1,
            "{above:?} then {below:?}"
        );
    }
    let (host, above) = placed[..placed.len() - 1].split_last().unwrap();
    let last = above
        .iter()
        .max_by(|a, b| (a.1, a.2).partial_cmp(&(b.1, b.2)).unwrap())
        .unwrap();
    assert!(
        (host.1, host.2) > (last.1, last.2),
        "{last:?} then {host:?}"
    );
    assert!(
        host.1 > last.1 || host.2 - last.2 < 3.0 * LINE_PX,
        "{last:?} then {host:?}"
    );
}

#[test]
fn merged_text_of_a_nested_table_continues_on_the_next_pages() {
    let sides: Vec<String> = (0..3).map(|row| numbered(&format!("s{row}-"), 1)).collect();
    for lines in [40, 53, 54, 80, 130] {
        assert_nested_merge_flows(&numbered("m", lines), &sides, lines + 3);
    }
}

#[test]
fn a_nested_merged_cell_breaks_beside_every_row_it_spans() {
    for sides in [[70, 1, 1], [1, 70, 1], [1, 1, 70], [30, 30, 30]] {
        let labels = 80 + sides.iter().sum::<usize>();
        let sides: Vec<String> = sides
            .iter()
            .enumerate()
            .map(|(row, &count)| numbered(&format!("s{row}-"), count))
            .collect();
        assert_nested_merge_flows(&numbered("m", 80), &sides, labels);
    }
}

#[test]
fn a_table_inside_a_nested_merged_cell_continues_on_the_next_page() {
    let rows: String = (0..70)
        .map(|index| {
            format!(
                r#"<w:tr><w:tc><w:tcPr><w:tcW w:w="3000" w:type="dxa"/></w:tcPr>{}</w:tc></w:tr>"#,
                para("", &text(&format!("m{index}")))
            )
        })
        .collect();
    let inner = format!(
        r#"<w:tbl><w:tblPr><w:tblW w:w="3000" w:type="dxa"/></w:tblPr><w:tblGrid><w:gridCol w:w="3000"/></w:tblGrid>{rows}</w:tbl>{}"#,
        para("", "")
    );
    let sides: Vec<String> = (0..3).map(|row| numbered(&format!("s{row}-"), 1)).collect();
    assert_nested_merge_flows(&inner, &sides, 73);
}

#[test]
fn a_dirty_index_shows_every_run_of_its_saved_result() {
    let begin = r#"<w:r><w:fldChar w:fldCharType="begin" w:dirty="true"/></w:r><w:r><w:instrText xml:space="preserve"> INDEX \c "2" </w:instrText></w:r><w:r><w:fldChar w:fldCharType="separate"/></w:r>"#;
    let end = r#"<w:r><w:fldChar w:fldCharType="end"/></w:r>"#;
    let entry = |term: &str| format!("{}<w:r><w:tab/></w:r>", text(term));
    let body = [
        para("", &format!("{begin}{}", entry("Alpha"))),
        para("", &format!("{}{end}", entry("Beta"))),
    ]
    .concat();
    let document = open(&body, &section("", MARGINS));
    assert_eq!(
        document.renderer().paragraph_debug_texts(),
        ["Alpha\t", "Beta\t"]
    );
}

#[test]
fn frame_properties_at_their_defaults_leave_the_paragraph_in_the_flow() {
    // What some producers write in the document defaults. No position, size
    // or wrap differs from a paragraph without a frame.
    let unpositioned = r#"<w:framePr w:anchorLock="0" w:w="0" w:h="0" w:vSpace="0" w:hSpace="0" w:xAlign="left" w:y="0" w:hRule="exact" w:vAnchor="margin"/>"#;
    let body = |properties: &str| {
        [
            lines(5),
            para(properties, &text("Pasted text")),
            para("", &text("After")),
        ]
        .concat()
    };
    let mut plain = open(&body(""), &section("", MARGINS));
    let mut framed = open(&body(unpositioned), &section("", MARGINS));
    for paragraph in [5, 6] {
        let (page, y) = end_of(&mut plain, paragraph);
        assert_at(end_of(&mut framed, paragraph), page, y, "caret");
        assert_eq!(x_of(&mut framed, paragraph), x_of(&mut plain, paragraph));
    }
}

#[test]
fn a_row_boundary_inside_a_nested_merged_cell_has_no_resize_handle() {
    let row = |merge: &str, content: &str| {
        format!(
            r#"<w:tr><w:tc><w:tcPr><w:tcW w:w="4000" w:type="dxa"/>{merge}</w:tcPr>{content}</w:tc></w:tr>"#
        )
    };
    let nested = [
        row(r#"<w:vMerge w:val="restart"/>"#, &lines(6)),
        row("<w:vMerge/>", &para("", "")),
        row("", &para("", &text("Below"))),
    ]
    .concat();
    let body = format!(
        r#"<w:tbl><w:tblPr><w:tblW w:w="9000" w:type="dxa"/></w:tblPr><w:tblGrid><w:gridCol w:w="9000"/></w:tblGrid><w:tr><w:tc><w:tcPr><w:tcW w:w="9000" w:type="dxa"/></w:tcPr><w:tbl><w:tblPr><w:tblW w:w="4000" w:type="dxa"/></w:tblPr><w:tblGrid><w:gridCol w:w="4000"/></w:tblGrid>{nested}</w:tbl>{}</w:tc></w:tr></w:tbl>{}"#,
        para("", ""),
        para("", "")
    );
    let document = open(&body, &section("", MARGINS));
    let layout = document.renderer().table_resize_metadata();
    let table = layout
        .tables
        .iter()
        .find(|table| table.row_heights.len() == 3)
        .unwrap();
    let rows: Vec<usize> = layout
        .row_handles
        .iter()
        .filter(|handle| handle.table_index == table.index)
        .map(|handle| handle.row_index)
        .collect();
    assert_eq!(rows, [1, 2]);
}
