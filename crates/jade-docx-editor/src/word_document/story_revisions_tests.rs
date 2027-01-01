//! 変更履歴の記録 in headers and footers: the part holds what the body would.

use super::*;
use crate::headless_api::RevisionSelector;
use crate::Options;

const HEADER: HeaderFooterRole = HeaderFooterRole::Header;
const DEFAULT: HeaderFooterVariant = HeaderFooterVariant::Default;

fn document_with_header(content: &str) -> WordDocument {
    let path =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../public/fixtures/header.docx");
    let mut document = futures::executor::block_on(WordDocument::load(
        &std::fs::read(path).unwrap(),
        &Options::default(),
    ))
    .unwrap();
    let part = document
        .resolve_header_footer_part_path_for(HEADER, DEFAULT)
        .unwrap();
    document.upsert_xml_part_content(
        &part,
        format!(
            r#"<w:hdr xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">{content}</w:hdr>"#
        ),
    );
    document
        .refresh_header_footer_lines_for(HEADER, DEFAULT, &part)
        .unwrap();
    document.set_revision_session(Some(RevisionSession {
        author: Some("Reviewer".into()),
        date: Some("2026-01-01T00:00:00Z".into()),
        date_utc: None,
    }));
    document
}

fn header_xml(document: &mut WordDocument) -> String {
    let part = document
        .resolve_header_footer_part_path_for(HEADER, DEFAULT)
        .unwrap();
    let xml = document.read_xml_part_content(&part).unwrap();
    let start = xml.find("<w:p").unwrap_or(0);
    xml[start..].trim_end_matches("</w:hdr>").to_string()
}

/// The text the story keeps with every change accepted, and rejected.
fn accepted_and_rejected(xml: &str) -> (String, String) {
    let tree = DocxXmlDocument::parse(&format!(
        r#"<w:hdr xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">{xml}</w:hdr>"#
    ))
    .unwrap();
    fn read(element: &XmlElement, inside: &str, out: &mut (String, String)) {
        for child in &element.children {
            match child {
                XmlNode::Element(child) => {
                    let inside = match child.name.as_str() {
                        "w:ins" | "w:del" => child.name.as_str(),
                        "w:tab" if element.name == "w:r" => {
                            out.0.push('\t');
                            out.1.push('\t');
                            inside
                        }
                        _ => inside,
                    };
                    read(child, inside, out);
                }
                XmlNode::Text(text) if matches!(element.name.as_str(), "w:t" | "w:delText") => {
                    assert_eq!(
                        element.name == "w:delText",
                        inside == "w:del",
                        "deleted text is w:delText"
                    );
                    if inside != "w:del" {
                        out.0.push_str(text);
                    }
                    if inside != "w:ins" {
                        out.1.push_str(text);
                    }
                }
                _ => {}
            }
        }
        if element.name == "w:p" {
            out.0.push('|');
            out.1.push('|');
        }
    }
    let mut out = (String::new(), String::new());
    read(tree.root(), "", &mut out);
    out
}

fn at(paragraph: usize, offset: usize) -> TextPosition {
    TextPosition::new(paragraph, offset)
}

fn edit(
    document: &mut WordDocument,
    start: TextPosition,
    end: TextPosition,
    edit: StoryTextEdit<'_>,
) -> TextPosition {
    document
        .edit_hf_story_as_body(HEADER, DEFAULT, SelectionRange::new(start, end), edit)
        .unwrap()
        .expect("ordinary story text")
}

#[test]
fn typing_is_an_insertion_by_the_author() {
    let mut document = document_with_header("<w:p><w:r><w:t>Header</w:t></w:r></w:p>");
    let caret = edit(
        &mut document,
        at(0, 6),
        at(0, 6),
        StoryTextEdit::Replace("a"),
    );
    assert_eq!(caret, at(0, 7));
    let caret = edit(&mut document, caret, caret, StoryTextEdit::Replace("b"));
    assert_eq!(caret, at(0, 8));
    let xml = header_xml(&mut document);
    assert!(
        xml.contains(r#"w:author="Reviewer" w:date="2026-01-01T00:00:00Z""#),
        "{xml}"
    );
    assert_eq!(
        accepted_and_rejected(&xml),
        ("Headerab|".into(), "Header|".into())
    );
}

#[test]
fn backspace_marks_text_and_takes_back_its_own_typing() {
    let mut document = document_with_header("<w:p><w:r><w:t>Header</w:t></w:r></w:p>");
    let backspace = StoryTextEdit::Delete(DeleteDirection::Backward);
    let caret = edit(&mut document, at(0, 6), at(0, 6), backspace);
    assert_eq!(caret, at(0, 5));
    let caret = edit(&mut document, caret, caret, backspace);
    assert_eq!(caret, at(0, 4));
    let xml = header_xml(&mut document);
    assert_eq!(
        accepted_and_rejected(&xml),
        ("Head|".into(), "Header|".into()),
        "{xml}"
    );
    let caret = edit(&mut document, caret, caret, StoryTextEdit::Replace("x"));
    edit(&mut document, caret, caret, backspace);
    assert!(!header_xml(&mut document).contains("<w:ins "));
}

#[test]
fn replacing_a_selection_across_paragraphs_keeps_both_until_review() {
    let mut document = document_with_header(
        "<w:p><w:r><w:t>First</w:t></w:r></w:p><w:p><w:r><w:t>Second</w:t></w:r></w:p>",
    );
    edit(
        &mut document,
        at(0, 2),
        at(1, 3),
        StoryTextEdit::Replace("NEW"),
    );
    let xml = header_xml(&mut document);
    let (accepted, rejected) = accepted_and_rejected(&xml);
    assert_eq!(accepted.replace('|', ""), "FiNEWond", "{xml}");
    assert_eq!(rejected, "First|Second|", "{xml}");
    assert!(xml.contains("<w:rPr><w:del "), "the mark is deleted: {xml}");
}

#[test]
fn enter_marks_the_new_paragraph_mark_inserted() {
    let mut document = document_with_header("<w:p><w:r><w:t>Header</w:t></w:r></w:p>");
    let caret = edit(&mut document, at(0, 3), at(0, 3), StoryTextEdit::Break(1));
    assert_eq!(caret, at(1, 0));
    let xml = header_xml(&mut document);
    assert_eq!(accepted_and_rejected(&xml).0, "Hea|der|", "{xml}");
    assert!(xml.contains("<w:rPr><w:ins "), "{xml}");
}

#[test]
fn a_tabbed_header_with_a_page_number_keeps_its_field() {
    let field = r#"<w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText xml:space="preserve"> PAGE </w:instrText></w:r><w:r><w:fldChar w:fldCharType="separate"/></w:r><w:r><w:t>7</w:t></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r>"#;
    let mut document = document_with_header(&format!(
        "<w:p><w:r><w:t>Left</w:t></w:r><w:r><w:tab/></w:r><w:r><w:t xml:space=\"preserve\">Page </w:t></w:r>{field}</w:p>"
    ));
    let caret = edit(
        &mut document,
        at(0, 4),
        at(0, 4),
        StoryTextEdit::Replace("!"),
    );
    assert_eq!(caret, at(0, 5));
    let xml = header_xml(&mut document);
    assert!(xml.contains(" PAGE "), "{xml}");
    assert!(
        xml.contains("<w:t>7</w:t>"),
        "the saved result stays: {xml}"
    );
    assert_eq!(
        accepted_and_rejected(&xml),
        ("Left!\tPage 7|".into(), "Left\tPage 7|".into())
    );
}

/// Typing goes on after a field that ends the story, whether or not another
/// field stands before it.
#[test]
fn typing_after_a_field_at_the_end_leaves_the_field_whole() {
    let field = |code: &str| {
        format!(
            r#"<w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText xml:space="preserve"> {code} </w:instrText></w:r><w:r><w:fldChar w:fldCharType="separate"/></w:r><w:r><w:t>7</w:t></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r>"#
        )
    };
    let page = format!(
        r#"<w:r><w:t xml:space="preserve">Page </w:t></w:r>{}"#,
        field("PAGE")
    );
    let of = format!(
        r#"{page}<w:r><w:t xml:space="preserve"> of </w:t></w:r>{}"#,
        field("NUMPAGES")
    );
    let middle = format!(r#"{page}<w:r><w:t xml:space="preserve"> end</w:t></w:r>"#);
    for (story, before, after) in [
        (&page, "Page 7", ""),
        (&of, "Page 7 of 7", ""),
        (&middle, "Page 7", " end"),
    ] {
        let mut document = document_with_header(&format!("<w:p>{story}</w:p>"));
        let shown = document
            .hf_ruler_paragraph(HEADER, DEFAULT, 0)
            .and_then(|paragraph| WordDocument::hf_field_edit_paragraph_text(&paragraph))
            .unwrap();
        let mut caret = at(0, shown.len() - after.len());
        for character in ["(", "d", ")"] {
            let step = document.clone();
            caret = edit(
                &mut document,
                caret,
                caret,
                StoryTextEdit::Replace(character),
            );
            document.record_hf_changes(&step).unwrap();
        }
        let xml = header_xml(&mut document);
        for kind in ["begin", "separate", "end"] {
            assert_eq!(
                xml.matches(&format!(r#"w:fldCharType="{kind}""#)).count(),
                story.matches(&format!(r#"w:fldCharType="{kind}""#)).count(),
                "{xml}"
            );
        }
        assert_eq!(
            accepted_and_rejected(&xml),
            (format!("{before}(d){after}|"), format!("{before}{after}|")),
            "{xml}"
        );
        assert!(!xml.contains("<w:del "), "{xml}");
    }
}

#[test]
fn formatting_keeps_what_it_was() {
    let mut document = document_with_header("<w:p><w:r><w:t>Header</w:t></w:r></w:p>");
    let before = document.clone();
    let bold = HfRunFormat {
        bold: Some(true),
        ..HfRunFormat::default()
    };
    document
        .apply_hf_paragraph_run_format(HEADER, DEFAULT, 0, &bold)
        .unwrap();
    document
        .set_hf_paragraph_alignment(HEADER, DEFAULT, 0, "center")
        .unwrap();
    document
        .track_hf_formatting(&before, HEADER, DEFAULT)
        .unwrap();
    let xml = header_xml(&mut document);
    assert_eq!(xml.matches("<w:rPrChange ").count(), 1, "{xml}");
    assert_eq!(xml.matches("<w:pPrChange ").count(), 1, "{xml}");
    assert!(xml.contains("<w:b/>"), "{xml}");
}

#[test]
fn typing_takes_the_formatting_picked_at_the_caret() {
    let mut document = document_with_header("<w:p><w:r><w:t>Header</w:t></w:r></w:p>");
    let bold = HfRunFormat {
        bold: Some(true),
        ..HfRunFormat::default()
    };
    document
        .apply_hf_caret_run_format(HEADER, DEFAULT, 0, 6, &bold)
        .unwrap();
    edit(
        &mut document,
        at(0, 6),
        at(0, 6),
        StoryTextEdit::Replace("x"),
    );
    let xml = header_xml(&mut document);
    let inserted = &xml[xml.find("<w:ins ").unwrap()..];
    assert!(inserted.contains("<w:b/>"), "{xml}");
}

/// The run properties of the run with `text`.
fn run_properties_of<'a>(xml: &'a str, text: &str) -> &'a str {
    let end = xml.find(&format!(">{text}</w:t>")).expect(xml);
    let start = xml[..end].rfind("<w:r>").unwrap();
    &xml[start..end]
}

#[test]
fn typing_takes_no_direct_format_when_the_caret_says_so() {
    let bold =
        r#"<w:p><w:r><w:rPr><w:b/><w:color w:val="FF0000"/></w:rPr><w:t>Header</w:t></w:r></w:p>"#;
    for (scale, offset) in [(None, 6), (Some(50.0), 6), (Some(50.0), 3), (None, 0)] {
        let mut document = document_with_header(bold);
        let format = HfRunFormat {
            clear_visual: true,
            patch: scale.map(|scale| jade_docx_headless_api::HeadlessRunFormat {
                scale: Some(scale),
                ..Default::default()
            }),
            ..HfRunFormat::default()
        };
        document
            .apply_hf_caret_run_format(HEADER, DEFAULT, 0, offset, &format)
            .unwrap();
        let caret = at(0, offset);
        edit(&mut document, caret, caret, StoryTextEdit::Replace("new"));
        let xml = header_xml(&mut document);
        let typed = run_properties_of(&xml, "new");
        assert!(!typed.contains("<w:b"), "{xml}");
        assert!(!typed.contains("w:color"), "{xml}");
        assert_eq!(
            typed.contains(r#"<w:w w:val="50"/>"#),
            scale.is_some(),
            "{xml}"
        );
        // What is typed on goes on like it.
        let caret = at(0, offset + 3);
        edit(&mut document, caret, caret, StoryTextEdit::Replace("er"));
        let xml = header_xml(&mut document);
        let typed = run_properties_of(&xml, "er");
        assert!(!typed.contains("<w:b"), "{xml}");
        assert_eq!(
            typed.contains(r#"<w:w w:val="50"/>"#),
            scale.is_some(),
            "{xml}"
        );
    }
}

#[test]
fn an_empty_run_of_the_file_does_not_take_the_format_off_what_is_typed() {
    let mut document = document_with_header(
        "<w:p><w:r><w:rPr><w:b/></w:rPr><w:t>Header</w:t></w:r><w:r><w:rPr></w:rPr></w:r></w:p>",
    );
    edit(
        &mut document,
        at(0, 6),
        at(0, 6),
        StoryTextEdit::Replace("x"),
    );
    let xml = header_xml(&mut document);
    assert!(run_properties_of(&xml, "x").contains("<w:b/>"), "{xml}");
}

#[test]
fn without_recording_typing_beside_a_change_leaves_the_change() {
    let mut document = document_with_header(
        r#"<w:p><w:r><w:t>Hea</w:t></w:r><w:del w:id="9" w:author="A"><w:r><w:delText>der</w:delText></w:r></w:del></w:p>"#,
    );
    document.set_revision_session(None);
    assert!(document.hf_edit_needs_body_commands(HEADER, DEFAULT, 0..=0));
    edit(
        &mut document,
        at(0, 6),
        at(0, 6),
        StoryTextEdit::Replace("x"),
    );
    let xml = header_xml(&mut document);
    assert_eq!(
        accepted_and_rejected(&xml),
        ("Heax|".into(), "Headerx|".into()),
        "{xml}"
    );
    assert!(!xml.contains("<w:ins "), "{xml}");
}

const PIXEL: &[u8] = &[
    0x47, 0x49, 0x46, 0x38, 0x39, 0x61, 0x01, 0x00, 0x01, 0x00, 0x80, 0x00, 0x00, 0x00, 0x00, 0x00,
    0xff, 0xff, 0xff, 0x2c, 0x00, 0x00, 0x00, 0x00, 0x01, 0x00, 0x01, 0x00, 0x00, 0x02, 0x02, 0x44,
    0x01, 0x00, 0x3b,
];

/// A picture goes into the header's own part: the file and the screen have
/// it, and rejecting it takes it out.
#[test]
fn a_picture_goes_into_the_story_as_an_insertion() {
    let mut document = document_with_header("<w:p><w:r><w:t>Header</w:t></w:r></w:p>");
    let before = document.clone();
    let caret = document
        .edit_hf_story(
            HEADER,
            DEFAULT,
            SelectionRange::collapsed(at(0, 3)),
            |story, selection| {
                let command = crate::commands::insert_image::InsertImageCommand::new(
                    selection.unwrap(),
                    PIXEL.to_vec(),
                    "image/gif".into(),
                    10.0,
                    10.0,
                    None,
                    None,
                );
                story.run_story_command(selection, Box::new(command))
            },
        )
        .unwrap();
    assert_eq!(caret, Some(at(0, 3)));
    document.record_hf_changes(&before).unwrap();
    let xml = header_xml(&mut document);
    let insertion = xml.split("<w:ins ").nth(1).expect("an insertion");
    assert!(insertion.contains("<w:drawing"), "{xml}");
    assert_eq!(xml.matches("<w:ins ").count(), 1, "{xml}");
    let read_image = |document: &WordDocument| {
        document
            .hf_ruler_paragraph(HEADER, DEFAULT, 0)
            .unwrap()
            .runs
            .iter()
            .find_map(|run| run.image.as_ref()?.data_uri.clone())
    };
    assert!(read_image(&document).is_some());
    let mut reopened = futures::executor::block_on(WordDocument::load(
        &document.export_docx().unwrap(),
        &Options::default(),
    ))
    .unwrap();
    assert_eq!(read_image(&reopened), read_image(&document));
    reopened.reject_revisions(None, None, None, None).unwrap();
    let xml = header_xml(&mut reopened);
    assert!(!xml.contains("<w:drawing"), "{xml}");
    assert_eq!(accepted_and_rejected(&xml).0, "Header|");
}

/// A story is edited with the worked out fields as names in braces. They are
/// no text: a search finds an object there, which a replacement leaves.
#[test]
fn the_page_number_of_a_story_reads_as_an_object() {
    let mut document = document_with_header(
        r#"<w:p><w:r><w:t>第</w:t></w:r><w:fldSimple w:instr=" PAGE "><w:r><w:t>1</w:t></w:r></w:fldSimple><w:r><w:t>頁{PAGE}</w:t></w:r></w:p>"#,
    );
    let mut shown = String::new();
    document
        .edit_hf_story(
            HEADER,
            DEFAULT,
            SelectionRange::collapsed(at(0, 0)),
            |story, _| {
                shown = story.shown_paragraph_text(0, &[]).as_str().to_string();
                Ok(())
            },
        )
        .unwrap();
    assert_eq!(shown, "第\u{fffc}頁{PAGE}");
}

/// The edits that write into the part themselves are marked from what they
/// changed, beside what the same step has marked already.
#[test]
fn what_an_edit_left_unmarked_in_a_story_is_marked() {
    let mut document = document_with_header(
        r#"<w:p><w:r><w:t xml:space="preserve">one two </w:t></w:r><w:r><w:t>three</w:t></w:r></w:p>"#,
    );
    let before = document.clone();
    edit(
        &mut document,
        at(0, 4),
        at(0, 7),
        StoryTextEdit::Replace(""),
    );
    let typed = header_xml(&mut document);
    document.record_hf_changes(&before).unwrap();
    assert_eq!(header_xml(&mut document), typed);

    let part = document
        .resolve_header_footer_part_path_for(HEADER, DEFAULT)
        .unwrap();
    let xml = document.read_xml_part_content(&part).unwrap().replacen(
        "<w:del ",
        r#"<w:fldSimple w:instr=" PAGE "><w:r><w:t>9</w:t></w:r></w:fldSimple><w:del "#,
        1,
    );
    document.upsert_xml_part_content(&part, xml);
    document.record_hf_changes(&before).unwrap();
    let xml = header_xml(&mut document);
    assert!(!xml.contains("w:fldSimple"), "{xml}");
    assert_eq!(xml.matches("<w:ins ").count(), 1, "{xml}");
    assert_eq!(xml.matches("<w:del ").count(), 1, "{xml}");
    assert_eq!(
        accepted_and_rejected(&xml),
        ("one 9 three|".into(), "one two three|".into())
    );
    let marked = xml;
    document.record_hf_changes(&before).unwrap();
    assert_eq!(header_xml(&mut document), marked);
}

/// Text the view leaves out stays when what is around it is replaced or
/// deleted, as in the body.
#[test]
fn text_the_view_leaves_out_stays_in_a_replaced_selection() {
    let vanish = "<w:r><w:rPr><w:vanish/></w:rPr><w:t>隠</w:t></w:r>";
    let inserted = r#"<w:ins w:id="9" w:author="乙"><w:r><w:t>隠</w:t></w:r></w:ins>"#;
    for (kept, hidden_text, insertions) in [(vanish, true, false), (inserted, false, true)] {
        for recording in [false, true] {
            for typed in ["新", ""] {
                let mut document = document_with_header(&format!(
                    "<w:p><w:r><w:t>甲乙</w:t></w:r>{kept}<w:r><w:t>丙丁</w:t></w:r></w:p>"
                ));
                if !recording {
                    document.set_revision_session(None);
                }
                (document.left_out_of_layout()).set(hidden_text, insertions);
                assert!(document.hf_edit_needs_body_commands(HEADER, DEFAULT, 0..=0));
                let (start, end) = ("甲".len(), "甲乙隠丙".len());
                let replace = StoryTextEdit::Replace(typed);
                edit(&mut document, at(0, start), at(0, end), replace);
                let xml = header_xml(&mut document);
                let accepted = accepted_and_rejected(&xml).0;
                assert_eq!(accepted.replace('隠', ""), format!("甲{typed}丁|"), "{xml}");
                assert!(accepted.contains('隠'), "{typed} {recording}: {xml}");
            }
        }
    }
}

/// A decision made with the caret in a header finds its changes by where they
/// are, in the lines and the text the header's editor shows.
#[test]
fn a_header_range_names_the_changes_it_takes() {
    let mark = |id: usize| format!(r#"w:id="{id}" w:author="A" w:date="2026-01-01T00:00:00Z""#);
    let text = |tag: &str, text: &str| format!("<w:r><w:{tag}>{text}</w:{tag}></w:r>");
    // Each key typed while recording has a mark of its own.
    let document = document_with_header(&format!(
        "<w:p>{}<w:ins {}>{}</w:ins><w:ins {}>{}</w:ins>{}<w:del {}>{}</w:del></w:p><w:p>{}<w:ins {}>{}</w:ins></w:p>",
        text("t", "ab"),
        mark(1),
        text("t", "c"),
        mark(2),
        text("t", "d"),
        text("t", "ef"),
        mark(3),
        text("delText", "gh"),
        text("t", "line"),
        mark(4),
        text("t", "new"),
    ));
    let taken = |start: (usize, usize), end: (usize, usize), kinds: Option<Vec<String>>| {
        let range = [start, end].map(|(line, offset)| StoryLinePosition {
            line,
            segment: 0,
            offset,
        });
        let selector = RevisionSelector {
            kinds,
            ..RevisionSelector::default()
        };
        let part = "word/header1.xml#";
        document
            .hf_revision_keys_in(HEADER, DEFAULT, range, &selector)
            .iter()
            .map(|key| key.strip_prefix(part).expect(part))
            .map(|key| key.rsplit(':').next().expect("an id").to_owned())
            .collect::<Vec<_>>()
    };
    let caret = |line, offset| taken((line, offset), (line, offset), None);
    assert!(caret(0, 1).is_empty(), "text that did not change");
    assert_eq!(caret(0, 3), ["1", "2"]);
    assert_eq!(caret(0, 4), ["1", "2"], "behind the insertion");
    assert!(caret(0, 5).is_empty());
    assert!(caret(1, 2).is_empty());
    assert_eq!(caret(1, 7), ["4"]);
    assert_eq!(taken((0, 0), (1, 7), None), ["1", "2", "3", "4"]);
    assert_eq!(taken((0, 0), (1, 7), Some(vec!["deleted".into()])), ["3"]);
}

/// A table row is one line, its cells from left to right.
#[test]
fn a_caret_in_or_under_a_header_table_finds_its_change() {
    let inserted = |id: usize, text: &str| {
        format!(r#"<w:ins w:id="{id}" w:author="A"><w:r><w:t>{text}</w:t></w:r></w:ins>"#)
    };
    let text = |text: &str| format!("<w:r><w:t>{text}</w:t></w:r>");
    let cell = |content: String| format!("<w:tc>{content}</w:tc>");
    let document = document_with_header(&format!(
        "<w:tbl><w:tr>{}{}{}</w:tr></w:tbl><w:p>{}{}</w:p>",
        cell(format!("<w:p>{}{}</w:p>", text("ab"), inserted(1, "cd"))),
        cell("<w:p/>".into()),
        cell(format!(
            "<w:p>{}</w:p><w:p>{}{}</w:p>",
            text("ef"),
            text("gh"),
            inserted(2, "ij")
        )),
        text("under"),
        inserted(3, "kl"),
    ));
    let caret = |line, segment, offset| {
        let at = StoryLinePosition {
            line,
            segment,
            offset,
        };
        document
            .hf_revision_keys_in(HEADER, DEFAULT, [at, at], &RevisionSelector::default())
            .iter()
            .map(|key| key.rsplit(':').next().expect("an id").to_owned())
            .collect::<Vec<_>>()
    };
    assert!(caret(0, 0, 1).is_empty());
    assert_eq!(caret(0, 0, 3), ["1"]);
    assert!(caret(0, 2, 4).is_empty(), "the second line of the cell");
    assert_eq!(caret(0, 2, 6), ["2"]);
    assert!(caret(1, 0, 2).is_empty());
    assert_eq!(caret(1, 0, 6), ["3"]);
}
