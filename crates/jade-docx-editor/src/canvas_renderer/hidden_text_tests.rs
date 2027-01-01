//! Positions in stories and results that sit beside text the view hides.

use super::recording_host::RecordingHost;
use super::*;
use crate::word_document::{HeaderFooterRole, HeaderFooterVariant, WordDocument};
use jade_docx_headless_api::HeadlessCommand;
use jade_painter::recording::RecordingPainter;
use std::io::Write;

const DELETED: &str = r#"<w:r><w:t>甲乙</w:t></w:r><w:del w:id="1" w:author="A"><w:r><w:delText>消去</w:delText></w:r></w:del><w:r><w:t>丙丁戊</w:t></w:r>"#;
const TEXT: &str = "甲乙消去丙丁戊";

fn load(body: &str, header: &str) -> WordDocument {
    let w = r#"xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships""#;
    let relationships = "http://schemas.openxmlformats.org/package/2006/relationships";
    let office = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
    let main = "application/vnd.openxmlformats-officedocument.wordprocessingml";
    let mut cursor = std::io::Cursor::new(Vec::new());
    let mut zip = zip::ZipWriter::new(&mut cursor);
    for (path, content) in [
        (
            "[Content_Types].xml",
            format!(
                r#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/word/document.xml" ContentType="{main}.document.main+xml"/><Override PartName="/word/header1.xml" ContentType="{main}.header+xml"/></Types>"#
            ),
        ),
        (
            "_rels/.rels",
            format!(
                r#"<Relationships xmlns="{relationships}"><Relationship Id="rId1" Type="{office}/officeDocument" Target="word/document.xml"/></Relationships>"#
            ),
        ),
        (
            "word/_rels/document.xml.rels",
            format!(
                r#"<Relationships xmlns="{relationships}"><Relationship Id="rId1" Type="{office}/header" Target="header1.xml"/></Relationships>"#
            ),
        ),
        (
            "word/header1.xml",
            format!("<w:hdr {w}><w:p>{header}</w:p></w:hdr>"),
        ),
        (
            "word/document.xml",
            format!(
                r#"<w:document {w}><w:body><w:p>{body}</w:p><w:sectPr><w:headerReference w:type="default" r:id="rId1"/><w:pgSz w:w="12240" w:h="15840"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440" w:header="720" w:footer="720"/></w:sectPr></w:body></w:document>"#
            ),
        ),
    ] {
        zip.start_file(path, zip::write::SimpleFileOptions::default())
            .expect("start entry");
        zip.write_all(content.as_bytes()).expect("write entry");
    }
    zip.finish().expect("finish package");
    futures::executor::block_on(WordDocument::load(
        &cursor.into_inner(),
        &Options::default(),
    ))
    .expect("load")
}

fn render(doc: &WordDocument) -> CanvasRenderer<RecordingPainter> {
    render_painted(doc).0
}

fn render_painted(doc: &WordDocument) -> (CanvasRenderer<RecordingPainter>, RecordingPainter) {
    let painter = RecordingPainter::new();
    let host = RecordingHost {
        painter: painter.clone(),
    };
    let mut renderer =
        CanvasRenderer::with_host(Box::new(host), false).expect("recording renderer");
    renderer.sync_word_document(doc);
    renderer
        .render_with_numbering_rc(
            Rc::clone(doc.document.as_ref().expect("document")),
            &Options {
                render_changes: false,
                ..Options::default()
            },
            None,
            doc.header_lines.as_deref(),
            doc.footer_lines.as_deref(),
            None,
        )
        .expect("render");
    (renderer, painter)
}

/// The header editor counts the header's whole text, the deletion the page
/// does not show included.
#[test]
fn a_header_caret_counts_the_deletion_the_view_hides() {
    let doc = load("<w:r><w:t>body</w:t></w:r>", DELETED);
    let lines = doc.header_lines.as_ref().expect("header lines");
    assert_eq!(lines[0].left.as_deref(), Some(TEXT));
    let renderer = render(&doc);
    let at = |offset| TextPosition::new(0, offset);
    let caret = |offset| {
        renderer
            .hf_story_caret_metrics(0, true, at(offset), TEXT)
            .expect("the caret of the painted header")
    };
    // Offsets of 甲乙|消去|丙丁戊.
    assert_eq!(caret(6).x, caret(12).x);
    assert!(caret(12).x < caret(15).x);
    for offset in [0, 3, 12, 15, 18, 21] {
        let caret = caret(offset);
        assert_eq!(
            renderer.hf_story_hit_test(
                0,
                true,
                caret.x,
                caret.absolute_top + caret.height / 2.0,
                |_, paragraph| paragraph.is_layout_of(TEXT),
            ),
            Some(at(offset)),
            "click at {offset}"
        );
    }
    let press = |offset, movement| {
        renderer
            .hf_story_navigate_selection(
                (0, true),
                SelectionRange::collapsed(at(offset)),
                movement,
                false,
                None,
                &[TEXT],
            )
            .expect("navigate the painted header")
            .0
            .focus
    };
    assert_eq!(press(0, CaretMovement::LineEnd), at(21));
    assert_eq!(press(15, CaretMovement::Left), at(12));
    assert_eq!(press(12, CaretMovement::Left), at(3));
    assert_eq!(press(3, CaretMovement::Right), at(12));
    // Backspace takes 乙, not the hidden 去.
    assert_eq!(
        renderer.hf_story_delete_origin(0, true, at(12), true, TEXT),
        at(6)
    );
    assert_eq!(
        renderer.hf_story_delete_origin(0, true, at(6), false, TEXT),
        at(12)
    );
}

/// Results that name a place in a paragraph name it in the document.
#[test]
fn line_offsets_and_links_count_the_deletion_the_view_hides() {
    let link = |text: &str| {
        format!(r#"<w:hyperlink w:anchor="a"><w:r><w:t>{text}</w:t></w:r></w:hyperlink>"#)
    };
    let body = format!("{DELETED}{}", link("己庚"));
    let doc = load(&body, "");
    let mut renderer = render(&doc);
    let line = &renderer.layout_debug_lines()[0];
    assert_eq!((line.start, line.end), (0, 27));
    let starts: Vec<usize> = line
        .fragments
        .iter()
        .flat_map(|fragment| fragment.glyphs.iter().map(|glyph| glyph.start))
        .collect();
    assert_eq!(starts, [0, 3, 12, 15, 18, 21, 24]);
    let region = &renderer.derive_hyperlink_regions_from_document(&doc)[0];
    let caret = |offset| {
        renderer
            .caret_metrics_at(TextPosition::new(0, offset))
            .expect("caret")
            .x
    };
    assert_eq!((region.start, region.end), (21, 27));
    assert!((region.x - caret(21)).abs() < 0.01);
    assert!((region.x + region.width - caret(27)).abs() < 0.01);
    // A selection from 乙 to 丙, over the deletion.
    let (from, to) = (caret(3), caret(15));
    renderer.set_selection_range(Some(SelectionRange::new(
        TextPosition::new(0, 3),
        TextPosition::new(0, 15),
    )));
    assert_eq!(renderer.selection_text().as_deref(), Some("乙丙"));
    let rects = renderer.collect_selection_overlay();
    assert_eq!(rects.len(), 1);
    assert!((rects[0].x - from).abs() < 0.01);
    assert!((rects[0].x + rects[0].width - to).abs() < 0.01);
}

/// A comment is highlighted on the characters it is on.
#[test]
fn a_comment_after_a_hidden_deletion_is_drawn_on_its_text() {
    use jade_painter::recording::Op;
    let doc = load(
        &format!(
            r#"{}<w:commentRangeStart w:id="7"/><w:r><w:t>己</w:t></w:r><w:commentRangeEnd w:id="7"/><w:r><w:commentReference w:id="7"/></w:r><w:r><w:t>庚辛</w:t></w:r>"#,
            DELETED
        ),
        "",
    );
    let (renderer, painter) = render_painted(&doc);
    let caret = |offset| {
        renderer
            .caret_metrics_at(TextPosition::new(0, offset))
            .expect("caret")
            .x
    };
    // 己 is 21..24 in the document.
    let (from, to) = (caret(21), caret(24));
    let highlights: Vec<_> = painter
        .ops()
        .into_iter()
        .filter_map(|op| match op {
            Op::FillRect(x, _, width, _) if (width - (to - from)).abs() < 0.01 => Some(x),
            _ => None,
        })
        .collect();
    assert_eq!(highlights.len(), 1, "{highlights:?}");
    assert!((highlights[0] - from).abs() < 0.01);
}

/// A header line as `甲[-消-]*太*` with paragraphs apart, and its XML.
fn header_state(doc: &WordDocument) -> (String, String) {
    let xml = doc
        .read_xml_part_content("word/header1.xml")
        .expect("header part");
    (story_state(&xml), xml)
}

fn story_state(xml: &str) -> String {
    let (document, _) = crate::parser::DocumentParser::new()
        .parse_document_xml_with_raw_tree(xml)
        .expect("parse story");
    document
        .body
        .expect("story")
        .elements
        .iter()
        .filter_map(BodyElement::as_paragraph)
        .map(|paragraph| runs_state(&paragraph.runs))
        .collect::<Vec<_>>()
        .join("¶")
}

fn runs_state(runs: &[Run]) -> String {
    let mut out = String::new();
    let mut open = "";
    for run in runs.iter().filter(|run| !run.text.is_empty()) {
        let bold = run.properties.as_ref().and_then(|p| p.bold) == Some(true);
        let mark = match run.revision.as_ref().map(|mark| &mark.kind) {
            Some(RevisionKind::Deleted | RevisionKind::MovedFrom) => "-",
            Some(_) => "+",
            None if bold => "*",
            None => "",
        };
        if mark != open {
            if !open.is_empty() {
                out.push(']');
            }
            if !mark.is_empty() {
                out.push('[');
                out.push_str(mark);
            }
            open = mark;
        }
        out.push_str(&run.text);
    }
    if !open.is_empty() {
        out.push(']');
    }
    out
}

const HEADER: (HeaderFooterRole, HeaderFooterVariant) =
    (HeaderFooterRole::Header, HeaderFooterVariant::Default);

const STORIES: [(&str, &str); 5] = [
    (DELETED, "甲乙[-消去]丙丁戊"),
    (
        r#"<w:del w:id="1" w:author="A"><w:r><w:delText>消去</w:delText></w:r></w:del><w:r><w:t>甲乙</w:t></w:r>"#,
        "[-消去]甲乙",
    ),
    (
        r#"<w:r><w:t>甲乙</w:t></w:r><w:del w:id="1" w:author="A"><w:r><w:delText>消去</w:delText></w:r></w:del>"#,
        "甲乙[-消去]",
    ),
    (
        r#"<w:del w:id="1" w:author="A"><w:r><w:delText>消</w:delText></w:r><w:r><w:rPr><w:b/></w:rPr><w:delText>去</w:delText></w:r></w:del>"#,
        "[-消去]",
    ),
    (
        r#"<w:r><w:t>甲</w:t></w:r><w:moveFrom w:id="1" w:author="A"><w:r><w:t>移</w:t></w:r></w:moveFrom><w:del w:id="2" w:author="A"><w:r><w:delText>消</w:delText></w:r></w:del><w:r><w:t>乙</w:t></w:r>"#,
        "甲[-移消]乙",
    ),
];

/// Replacing any range of a header line that holds a tracked deletion does
/// what it does to the same line in the body.
#[test]
fn a_header_line_with_a_deletion_is_edited_like_a_body_line() {
    use crate::headless_api::apply_headless_commands_to_document;
    use jade_docx_headless_api::HeadlessEditRequest;
    for (content, state) in STORIES {
        let doc = load(content, content);
        assert_eq!(header_state(&doc).0, state);
        let len = doc.paragraph_text_len_at(0).expect("body line");
        let offsets: Vec<usize> = (0..=len).step_by(3).collect();
        for &start in &offsets {
            for &end in offsets.iter().filter(|&&end| end >= start) {
                for insert in ["", "X"] {
                    let context = format!("{state} {start}..{end} by {insert:?}");
                    let mut header = doc.clone();
                    let edited = header
                        .edit_hf_paragraph_range(HEADER.0, HEADER.1, 0, start, end, insert)
                        .expect("edit header");
                    assert!(edited, "{context}: refused");
                    let mut body = doc.clone();
                    apply_headless_commands_to_document(
                        &mut body,
                        &HeadlessEditRequest {
                            commands: vec![HeadlessCommand::ReplaceRange {
                                start_paragraph: 0,
                                start_offset: start,
                                end_paragraph: 0,
                                end_offset: end,
                                text: insert.into(),
                            }],
                        },
                    )
                    .unwrap_or_else(|error| panic!("{context}: {error}"));
                    let (got, xml) = header_state(&header);
                    let want = runs_state(&body.paragraph(0).expect("body line").runs);
                    if start == end || insert.is_empty() {
                        assert_eq!(got, want, "{context}: {xml}");
                    } else {
                        // A replacement goes where the range starts, as its
                        // caret is counted; the body puts it after a deletion
                        // the range takes in. Both show and keep the same.
                        assert_eq!(split_state(&got), split_state(&want), "{context}: {xml}");
                    }
                    assert_valid_deletions(&xml, &context);
                }
            }
        }
    }
}

/// The live text and the deleted text of a line apart.
fn split_state(state: &str) -> (String, String) {
    let (mut live, mut deleted) = (String::new(), String::new());
    let mut into_deleted = false;
    for ch in state.chars() {
        match ch {
            '-' => into_deleted = true,
            '[' | ']' => into_deleted = false,
            '*' => {}
            _ if into_deleted => deleted.push(ch),
            _ => live.push(ch),
        }
    }
    (live, deleted)
}

/// `w:del` holds `w:delText` and nothing else does, and none is empty.
fn assert_valid_deletions(xml: &str, context: &str) {
    for deletion in xml.split("<w:del ").skip(1) {
        let (inside, _) = deletion.split_once("</w:del>").expect("an open deletion");
        assert!(!inside.contains("<w:t>"), "{context}: {xml}");
        assert!(inside.contains("<w:r"), "{context}: {xml}");
    }
    let outside: String = xml
        .split("<w:del ")
        .map(|part| part.split_once("</w:del>").map_or(part, |(_, after)| after))
        .collect();
    assert!(!outside.contains("w:delText"), "{context}: {xml}");
}

#[test]
fn a_header_line_with_a_deletion_takes_formats_enter_and_case() {
    use crate::word_document::HfRunFormat;
    let bold = HfRunFormat {
        bold: Some(true),
        ..HfRunFormat::default()
    };
    // A format chosen at a caret beside the deletion goes to what is typed.
    for (at, state) in [
        (12, "甲乙[-消去][*X]丙丁戊"),
        (6, "甲乙[*X][-消去]丙丁戊"),
        (9, "甲乙[-消][*X][-去]丙丁戊"),
    ] {
        let mut doc = load("<w:r><w:t>b</w:t></w:r>", DELETED);
        assert!(doc
            .apply_hf_caret_run_format(HEADER.0, HEADER.1, 0, at, &bold)
            .expect("format caret"));
        assert!(doc
            .edit_hf_paragraph_range(HEADER.0, HEADER.1, 0, at, at, "X")
            .expect("type"));
        let (got, xml) = header_state(&doc);
        assert_eq!(got, state, "caret {at}: {xml}");
        assert_valid_deletions(&xml, state);
    }
    // A range over the deletion.
    let mut doc = load("<w:r><w:t>b</w:t></w:r>", DELETED);
    assert!(doc
        .apply_hf_range_run_format(HEADER.0, HEADER.1, 0, 3, 15, &bold)
        .expect("format range"));
    let (got, xml) = header_state(&doc);
    assert_eq!(got, "甲[*乙][-消去][*丙]丁戊");
    assert_valid_deletions(&xml, "bold");
    // 大文字: the deleted text keeps its case.
    let mut doc = load(
        "<w:r><w:t>b</w:t></w:r>",
        r#"<w:r><w:t>ab</w:t></w:r><w:del w:id="1" w:author="A"><w:r><w:delText>cd</w:delText></w:r></w:del><w:r><w:t>ef</w:t></w:r>"#,
    );
    doc.change_hf_story_case(
        HEADER.0,
        HEADER.1,
        SelectionRange::new(TextPosition::new(0, 0), TextPosition::new(0, 6)),
        jade_docx_headless_api::HeadlessChangeCaseMode::Upper,
    )
    .expect("change case");
    let (got, xml) = header_state(&doc);
    assert_eq!(got, "AB[-cd]EF");
    assert_valid_deletions(&xml, "case");
    // Enter on either side of the deletion, then the paragraphs joined again.
    for (chars, state) in [(4, "甲乙[-消去]¶丙丁戊"), (2, "甲乙¶[-消去]丙丁戊")] {
        let mut doc = load("<w:r><w:t>b</w:t></w:r>", DELETED);
        doc.split_hf_paragraph_at_display_offset(HEADER.0, HEADER.1, 0, chars, 1)
            .expect("Enter");
        let (got, xml) = header_state(&doc);
        assert_eq!(got, state, "{xml}");
        assert_valid_deletions(&xml, state);
        doc.merge_hf_paragraph_with_previous(HEADER.0, HEADER.1, 1)
            .expect("join");
        assert_eq!(header_state(&doc).0, "甲乙[-消去]丙丁戊");
    }
}

/// What hosts are told: the offsets of a selection index
/// `selectionOffsetText`, and shown text cannot be indexed with them.
#[test]
fn selection_offsets_index_the_offset_text_and_not_the_shown_text() {
    let doc = load(&format!("{DELETED}<w:r><w:t>丁</w:t></w:r>"), "");
    let mut renderer = render(&doc);
    let whole = doc.rendered_paragraph_text(0);
    assert_eq!(whole, "甲乙消去丙丁戊丁");
    let select = |renderer: &mut CanvasRenderer<RecordingPainter>, start, end| {
        renderer.set_selection_range(Some(SelectionRange::new(
            TextPosition::new(0, start),
            TextPosition::new(0, end),
        )));
        let range = renderer.selection_range().expect("selection");
        (
            (range.anchor.offset, range.focus.offset),
            renderer.selection_text(),
        )
    };
    let (range, shown) = select(&mut renderer, 0, usize::MAX);
    assert_eq!(range, (0, whole.len()));
    assert_eq!(shown.as_deref(), Some("甲乙丙丁戊丁"));
    for (at, ch) in whole.char_indices() {
        let (range, shown) = select(&mut renderer, at, at + ch.len_utf8());
        if (6..12).contains(&at) {
            assert_eq!((range, shown), ((12, 12), None), "{ch}");
        } else {
            assert_eq!(range, (at, at + ch.len_utf8()), "{ch}");
            assert_eq!(shown, Some(ch.to_string()));
        }
    }
    // The ends leave out the hidden text beside them.
    assert_eq!(
        select(&mut renderer, 6, 15),
        ((12, 15), Some("丙".to_string()))
    );
}
