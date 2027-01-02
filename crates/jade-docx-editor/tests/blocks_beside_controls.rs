//! A table of contents, a caption, an index or a list of authorities put in
//! with the caret in a block-level content control: only an unlocked rich-text
//! control takes them, as with an inline one. Any other keeps its content, and
//! the new block goes after the outermost control that refuses it.

use jade_docx_editor::commands::document_edit::DocumentEditCommand;
use jade_docx_editor::document::{SeqNumberFormat, TocOptions};
use jade_docx_editor::word_document::{
    BuiltInToc, CaptionOptions, FieldBlockLine, RevisionSession, WordDocument,
};
use jade_selection::TextPosition;

mod common;

const REFUSING: [&str; 9] = [
    r#"<w:lock w:val="contentLocked"/>"#,
    r#"<w:lock w:val="sdtContentLocked"/>"#,
    "<w:text/>",
    "<w:date/>",
    "<w:dropDownList/>",
    "<w:comboBox/>",
    r#"<w:dataBinding w:xpath="/a" w:storeItemID="{0}"/>"#,
    "<w:picture/>",
    "<w:group/>",
];
const ACCEPTING: [&str; 2] = ["", r#"<w:lock w:val="sdtLocked"/>"#];

fn plain(text: &str) -> String {
    format!("<w:p><w:r><w:t>{text}</w:t></w:r></w:p>")
}

fn control(properties: &str, content: &str) -> String {
    format!("<w:sdt><w:sdtPr>{properties}</w:sdtPr><w:sdtContent>{content}</w:sdtContent></w:sdt>")
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Block {
    Contents,
    Figures,
    BuiltIn,
    Manual,
    Index,
    Lines,
    Caption,
    CaptionAbove,
}

const BLOCKS: [Block; 8] = [
    Block::Contents,
    Block::Figures,
    Block::BuiltIn,
    Block::Manual,
    Block::Index,
    Block::Lines,
    Block::Caption,
    Block::CaptionAbove,
];

fn insert(document: &mut WordDocument, block: Block, at: TextPosition) -> Result<(), String> {
    let line = |text: &str| FieldBlockLine {
        text: text.to_string(),
        ..FieldBlockLine::default()
    };
    let caption = |above| CaptionOptions {
        label: "図".into(),
        description: "新".into(),
        above,
        exclude_label: false,
        number_format: SeqNumberFormat::Arabic,
        chapter: None,
    };
    let paragraph = at.paragraph;
    match block {
        Block::Contents => document
            .insert_table_of_contents_at(at, &TocOptions::headings(1, 3), "dot")
            .map(|_| ()),
        Block::Figures => {
            let options = TocOptions {
                caption_label: Some("図".into()),
                ..TocOptions::headings(1, 3)
            };
            (document.insert_table_of_contents_at(at, &options, "dot")).map(|_| ())
        }
        Block::BuiltIn => {
            (document.insert_built_in_table_of_contents(at, BuiltInToc::Automatic1)).map(|_| ())
        }
        Block::Manual => {
            let lines = [(1, "新".to_string(), "1".to_string())];
            (document.insert_manual_table_of_contents(paragraph, "目次", &lines, "dot")).map(|_| ())
        }
        Block::Index => {
            (document.insert_field_block(paragraph, r#"INDEX \c "2""#, &[line("新")])).map(|_| ())
        }
        Block::Lines => document.insert_lines(paragraph, &[line("新")]).map(|_| ()),
        Block::Caption | Block::CaptionAbove => {
            let above = block == Block::CaptionAbove;
            (document.insert_caption_with(paragraph, &caption(above))).map(|_| ())
        }
    }
}

/// The body's blocks in order: an old paragraph by its text, a control as
/// `[…]`, a table as `(…)`, and `+` for new paragraphs side by side.
fn outline(xml: &str) -> String {
    fn walk(node: roxmltree::Node<'_, '_>, out: &mut String) {
        for child in node.children().filter(roxmltree::Node::is_element) {
            let text = |node: roxmltree::Node<'_, '_>| -> String {
                (node.descendants())
                    .filter(|node| node.tag_name().name() == "t")
                    .filter_map(|node| node.text())
                    .collect()
            };
            match child.tag_name().name() {
                "p" => {
                    let text = text(child);
                    if ["始", "欄外", "欄内", "終"].contains(&text.as_str()) {
                        out.push_str(&text);
                    } else if !out.ends_with('+') {
                        out.push('+');
                    }
                }
                "sdt" if text(child).contains("欄") => {
                    out.push('[');
                    walk(child, out);
                    out.push(']');
                }
                "sdt" => {
                    if !out.ends_with('+') {
                        out.push('+');
                    }
                }
                "tbl" => {
                    out.push('(');
                    walk(child, out);
                    out.push(')');
                }
                "sdtPr" | "tblPr" | "tcPr" => {}
                _ => walk(child, out),
            }
        }
    }
    let parsed = roxmltree::Document::parse(xml).expect("well-formed");
    let mut out = String::new();
    walk(parsed.root(), &mut out);
    out
}

fn texts(document: &WordDocument) -> Vec<String> {
    (0..document.paragraph_count())
        .map(|index| document.rendered_paragraph_text(index))
        .collect()
}

/// `block` put in at `offset` of paragraph `paragraph`: where it went.
fn placed(body: &str, block: Block, paragraph: usize, offset: usize, recording: bool) -> String {
    let mut session = common::Session::open(body, &[]);
    if recording {
        session.document.set_revision_session(Some(RevisionSession {
            author: Some("甲".into()),
            date: None,
            date_utc: None,
        }));
    }
    let before = session.xml();
    let at = TextPosition::new(paragraph, offset);
    let command = DocumentEditCommand::new(
        "insert_table_of_contents",
        Box::new(move |document, _| insert(document, block, at)),
    );
    if let Err(error) = session.try_run(Box::new(command)) {
        assert_eq!(session.xml(), before);
        return error;
    }
    let after = session.xml();
    // The page has the blocks in the order of the file.
    assert_eq!(
        texts(&session.document),
        texts(&session.reopened()),
        "{after}"
    );
    session.undo();
    assert_eq!(session.xml(), before);
    session.redo();
    assert_eq!(session.xml(), after);
    outline(&after)
}

#[test]
fn a_block_goes_after_a_control_that_cannot_hold_it() {
    for block in BLOCKS {
        for recording in [false, true] {
            // A caption can go above its item, and so above the control.
            let beside = match block {
                Block::CaptionAbove => "始+[欄外欄内]終",
                _ => "始[欄外欄内]+終",
            };
            for properties in REFUSING {
                let two = plain("欄外") + &plain("欄内");
                let body = plain("始") + &control(properties, &two) + &plain("終");
                for (paragraph, offset) in [(1, 0), (1, 3), (1, 6), (2, 0), (2, 6)] {
                    assert_eq!(
                        placed(&body, block, paragraph, offset, recording),
                        beside,
                        "{block:?} {properties} {paragraph}:{offset} {recording}"
                    );
                }
                // The outermost that refuses it counts, and one that takes
                // it stays around it.
                for (outer, inner, expected) in [
                    (properties, "", "始[[欄内]]+終"),
                    ("", properties, "始[[欄内]+]終"),
                    (properties, properties, "始[[欄内]]+終"),
                ] {
                    let inside = control(inner, &plain("欄内"));
                    let body = plain("始") + &control(outer, &inside) + &plain("終");
                    let expected = match (block, outer) {
                        (Block::CaptionAbove, "") => "始[+[欄内]]終",
                        (Block::CaptionAbove, _) => "始+[[欄内]]終",
                        _ => expected,
                    };
                    assert_eq!(
                        placed(&body, block, 1, 6, recording),
                        expected,
                        "{block:?} {outer} {inner} {recording}"
                    );
                }
            }
        }
    }
}

#[test]
fn an_unlocked_rich_text_control_takes_a_block() {
    for block in BLOCKS {
        let expected = match block {
            Block::CaptionAbove => "始[欄外+欄内]終",
            _ => "始[欄外欄内+]終",
        };
        for properties in ACCEPTING {
            let two = plain("欄外") + &plain("欄内");
            let body = plain("始") + &control(properties, &two) + &plain("終");
            for recording in [false, true] {
                assert_eq!(placed(&body, block, 2, 6, recording), expected, "{block:?}");
            }
        }
        // Blocks behind a control go where the caret is, not further up.
        let two = plain("欄外") + &plain("欄内");
        let body = plain("始") + &control("", &two) + &plain("終");
        let expected = match block {
            Block::CaptionAbove => "始[欄外欄内]+終",
            _ => "始[欄外欄内]終+",
        };
        assert_eq!(placed(&body, block, 3, 3, false), expected, "{block:?}");
    }
}

/// A caption goes beside the whole table its caret is in; the others have no
/// place in a cell.
#[test]
fn a_control_in_a_table_or_around_it_keeps_its_content() {
    let cell = |content: &str| {
        format!(r#"<w:tc><w:tcPr><w:tcW w:w="3000" w:type="dxa"/></w:tcPr>{content}</w:tc>"#)
    };
    let table = |rows: &str| {
        format!(r#"<w:tbl><w:tblPr/><w:tblGrid><w:gridCol w:w="3000"/></w:tblGrid>{rows}</w:tbl>"#)
    };
    let locked = REFUSING[0];
    let row = |content: &str| format!("<w:tr>{}</w:tr>", cell(content));
    let inside = control(locked, &plain("欄内"));
    let around_row = control(locked, &row(&plain("欄内")));
    let around_table = control(locked, &table(&row(&plain("欄内"))));
    for (content, old) in [
        (table(&row(&inside)), "([欄内])"),
        (table(&around_row), "([欄内])"),
        (around_table, "[(欄内)]"),
    ] {
        let body = plain("始") + &content + &plain("終");
        for block in BLOCKS {
            let actual = placed(&body, block, 1, 3, false);
            match block {
                Block::Caption => assert_eq!(actual, format!("始{old}+終")),
                Block::CaptionAbove => assert_eq!(actual, format!("始+{old}終")),
                _ => assert!(actual.contains("top-level"), "{block:?}: {actual}"),
            }
        }
    }
}
