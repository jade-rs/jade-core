//! Text typed behind a footnote or endnote mark goes on with the formatting
//! of the text in front of the mark, as in Word; the mark's raised style is
//! the mark's own.

use jade_docx_editor::commands::insert_endnote::InsertEndnoteCommand;
use jade_docx_editor::commands::insert_footnote::InsertFootnoteCommand;
use jade_docx_editor::commands::insert_text::InsertTextCommand;
use jade_docx_editor::commands::Command;
use jade_docx_layout::selection::{SelectionRange, TextPosition};

mod common;
use common::Session;

const BOLD: &str = r#"<w:r><w:rPr><w:b/></w:rPr><w:t>甲乙</w:t></w:r>"#;
const PLAIN: &str = r#"<w:r><w:t>丙丁</w:t></w:r>"#;
const RAISED: &str = r#"<w:r><w:rPr><w:vertAlign w:val="superscript"/></w:rPr><w:t>2</w:t></w:r>"#;
const LINK: &str =
    r#"<w:hyperlink w:anchor="here"><w:r><w:rPr><w:i/></w:rPr><w:t>甲乙</w:t></w:r></w:hyperlink>"#;

fn at(paragraph: usize, offset: usize) -> SelectionRange {
    SelectionRange::collapsed(TextPosition::new(paragraph, offset))
}

/// The run `text` is typed into, or its neighbour's if it joined one.
fn run_of(xml: &str, text: &str) -> String {
    let at = xml.find(text).unwrap_or_else(|| panic!("{text} in {xml}"));
    let start = ["<w:r>", "<w:r "]
        .iter()
        .filter_map(|tag| xml[..at].rfind(tag))
        .max()
        .expect("a run");
    xml[start..at].to_owned()
}

/// Types behind the mark of a note inserted at `offset` of `body`.
fn typed_behind_a_note(body: &str, offset: usize, endnote: bool) -> String {
    let mut session = Session::open(&format!("<w:p>{body}</w:p><w:p/>"), &[]);
    let note: Box<dyn Command> = if endnote {
        Box::new(InsertEndnoteCommand::new(at(0, offset), "note".into()))
    } else {
        Box::new(InsertFootnoteCommand::new(at(0, offset), "note".into()))
    };
    session.run(note);
    let before = session.xml();
    // The mark is one digit long where the caret is concerned.
    session.run(Box::new(InsertTextCommand::new(
        at(0, offset + 1),
        "typed".into(),
        None,
    )));
    let xml = session.xml();
    let mark = xml.find("noteReference ").expect("the mark");
    assert!(mark < xml.find("typed").unwrap(), "{xml}");
    session.undo();
    assert_eq!(session.xml(), before);
    xml
}

#[test]
fn typing_behind_a_mark_takes_the_formatting_of_the_text_before_it() {
    for endnote in [false, true] {
        for (body, offset, bold, raised) in [
            // In the middle, at the end and at the start of the paragraph.
            (format!("{BOLD}{PLAIN}"), 6, true, false),
            (format!("{PLAIN}{BOLD}"), 6, false, false),
            (BOLD.to_owned(), 6, true, false),
            (BOLD.to_owned(), 0, true, false),
            (String::new(), 0, false, false),
            // Text the author raised goes on being raised.
            (format!("{RAISED}{PLAIN}"), 1, false, true),
        ] {
            let xml = typed_behind_a_note(&body, offset, endnote);
            let run = run_of(&xml, "typed");
            let context = format!("{body} at {offset}: {run}");
            assert!(!run.contains("w:rStyle"), "{context}");
            assert_eq!(run.contains("<w:b/>"), bold, "{context}");
            assert_eq!(run.contains("superscript"), raised, "{context}");
        }
    }
}

/// The mark behind a link is not in it, nor is what is typed behind the mark.
#[test]
fn typing_behind_the_mark_of_a_linked_word_does_not_extend_the_link() {
    let mut session = Session::open(&format!("<w:p>{LINK}</w:p><w:p/>"), &[]);
    session.run(Box::new(InsertFootnoteCommand::new(
        at(0, 6),
        "note".into(),
    )));
    let marked = session.xml();
    let in_link =
        marked.find("<w:footnoteReference").unwrap() < marked.find("</w:hyperlink>").unwrap();
    session.run(Box::new(InsertTextCommand::new(
        at(0, 7),
        "typed".into(),
        None,
    )));
    let xml = session.xml();
    assert_eq!(
        xml.find("typed").unwrap() < xml.find("</w:hyperlink>").unwrap(),
        in_link,
        "{xml}"
    );
    assert!(run_of(&xml, "typed").contains("<w:i/>"), "{xml}");
}

/// A mark of the author's own is text of its reference's run.
#[test]
fn typing_behind_a_custom_mark_is_not_part_of_the_mark() {
    let mut session = Session::open(
        &format!(
            r#"<w:p>{BOLD}<w:r><w:rPr><w:vertAlign w:val="superscript"/></w:rPr><w:footnoteReference w:customMarkFollows="1" w:id="1"/><w:t>*</w:t></w:r>{PLAIN}</w:p>"#
        ),
        &[],
    );
    let end = session
        .document
        .rendered_paragraph_text(0)
        .find('丙')
        .unwrap();
    session.run(Box::new(InsertTextCommand::new(
        at(0, end),
        "typed".into(),
        None,
    )));
    let run = run_of(&session.xml(), "typed");
    assert!(run.contains("<w:b/>"), "{run}");
    assert!(!run.contains("superscript"), "{run}");
    assert!(!run.contains("footnoteReference"), "{run}");
}

/// Hidden and deleted text in front of a mark hands nothing to the text typed
/// behind the mark, which shows in every view.
#[test]
fn typing_behind_a_mark_skips_hidden_and_deleted_text() {
    const HIDDEN: &str = r#"<w:r><w:rPr><w:vanish/></w:rPr><w:t>隠</w:t></w:r>"#;
    const SPEC_HIDDEN: &str =
        r#"<w:r><w:rPr><w:vanish/><w:specVanish/></w:rPr><w:t>隠</w:t></w:r>"#;
    const STYLED: &str = r#"<w:r><w:rPr><w:rStyle w:val="Hidden"/></w:rPr><w:t>隠</w:t></w:r>"#;
    const DELETED: &str = r#"<w:del w:id="9" w:author="A"><w:r><w:rPr><w:i/></w:rPr><w:delText>消</w:delText></w:r></w:del>"#;
    const HIDDEN_RAISED: &str = r#"<w:r><w:rPr><w:rFonts w:ascii="Arial"/><w:vanish/><w:vertAlign w:val="superscript"/></w:rPr><w:t>隠</w:t></w:r>"#;
    const STYLES: &str = concat!(
        r#"<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">"#,
        r#"<w:style w:type="character" w:styleId="Hidden"><w:name w:val="Hidden"/><w:rPr><w:vanish/></w:rPr></w:style>"#,
        r#"<w:style w:type="paragraph" w:styleId="HiddenLine"><w:name w:val="Hidden Line"/><w:rPr><w:vanish/></w:rPr></w:style>"#,
        "</w:styles>"
    );
    const IN_HIDDEN_LINE: &str = r#"<w:pPr><w:pStyle w:val="HiddenLine"/></w:pPr>"#;
    let marks = [
        r#"<w:r><w:rPr><w:vertAlign w:val="superscript"/></w:rPr><w:footnoteReference w:id="1"/></w:r>"#,
        r#"<w:r><w:rPr><w:vertAlign w:val="superscript"/></w:rPr><w:endnoteReference w:id="1"/></w:r>"#,
        r#"<w:r><w:rPr><w:vertAlign w:val="superscript"/></w:rPr><w:footnoteReference w:customMarkFollows="1" w:id="1"/><w:t>*</w:t></w:r>"#,
    ];
    for mark in marks {
        for (before, after, bold) in [
            (format!("{BOLD}{HIDDEN}"), "", true),
            (format!("{BOLD}{HIDDEN}"), PLAIN, true),
            (format!("{BOLD}{SPEC_HIDDEN}"), PLAIN, true),
            (format!("{BOLD}{STYLED}"), PLAIN, true),
            (format!("{BOLD}{DELETED}"), PLAIN, true),
            (format!("{BOLD}{HIDDEN}{DELETED}"), "", true),
            // The text after the mark is the nearest that stays.
            (HIDDEN.to_owned(), BOLD, true),
            // None does.
            (HIDDEN.to_owned(), "", false),
            (STYLED.to_owned(), "", false),
            (DELETED.to_owned(), "", false),
            (HIDDEN_RAISED.to_owned(), "", false),
            (format!("{IN_HIDDEN_LINE}{PLAIN}"), "", false),
        ] {
            let mut document = common::load(&common::package(
                &format!("<w:p>{before}{mark}{after}</w:p>"),
                &[],
            ));
            document.styles_part =
                Some(jade_docx_editor::styles::StylesPart::from_xml(STYLES).unwrap());
            let mut session = Session::new(document);
            let text = session.document.rendered_paragraph_text(0);
            let behind = match after {
                "" => text.len(),
                _ => text.rfind(['甲', '丙']).unwrap(),
            };
            session.run(Box::new(InsertTextCommand::new(
                at(0, behind),
                "typed".into(),
                None,
            )));
            let xml = session.xml();
            let context = format!("{before} | {mark} | {after}: {xml}");
            assert!(
                xml.find("Reference ").unwrap() < xml.find("typed").unwrap(),
                "{context}"
            );
            let run = run_of(&xml, "typed");
            let shown_by_hand = run.contains(r#"<w:vanish w:val="0"/>"#)
                || run.contains(r#"<w:vanish w:val="false"/>"#);
            assert!(shown_by_hand || !run.contains("anish"), "{context}");
            let style_hides = before.contains("rStyle") && !bold || before.contains("pStyle");
            assert!(shown_by_hand || !style_hides, "{context}");
            assert!(!run.contains("superscript"), "{context}");
            assert!(!run.contains("delText"), "{context}");
            assert_eq!(run.contains("<w:b/>"), bold, "{context}");
        }
    }
}
