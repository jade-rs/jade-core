//! What an edit does to the fields around it, in every story: a field nobody
//! touched is saved as it was, a deleted part of a result is deleted from the
//! file, and undo gives the document back.

use std::io::Write;

use jade_docx_editor::word_document::WordDocument;
use proptest::prelude::*;
use serde_json::json;

mod common;
use common::Session;

fn run(content: &str) -> String {
    format!("<w:r>{content}</w:r>")
}

fn text(content: &str) -> String {
    run(&format!(r#"<w:t xml:space="preserve">{content}</w:t>"#))
}

fn bold(content: &str) -> String {
    run(&format!(
        r#"<w:rPr><w:b/></w:rPr><w:t xml:space="preserve">{content}</w:t>"#
    ))
}

fn paragraph(content: &str) -> String {
    format!("<w:p>{content}</w:p>")
}

fn simple(code: &str, result: &str) -> String {
    format!(r#"<w:fldSimple w:instr=" {code} ">{result}</w:fldSimple>"#)
}

/// A field in `w:fldChar` runs with `result` runs, which may be anything.
fn complex(code: &str, result: &str) -> String {
    [
        run(r#"<w:fldChar w:fldCharType="begin"/>"#),
        run(&format!(
            r#"<w:instrText xml:space="preserve"> {code} </w:instrText>"#
        )),
        run(r#"<w:fldChar w:fldCharType="separate"/>"#),
        result.to_string(),
        run(r#"<w:fldChar w:fldCharType="end"/>"#),
    ]
    .concat()
}

const MARK: &str = r#"w:id="91" w:author="A" w:date="2026-01-01T00:00:00Z""#;

/// The field shapes documents hold: how each is saved.
fn shapes() -> Vec<(&'static str, String)> {
    let two = [text("第"), bold("2条")].concat();
    vec![
        ("simple REF", simple(r"REF Q \h", &text("対象"))),
        ("simple REF of two runs", simple(r"REF Q \h", &two)),
        ("REF of two runs", complex(r"REF Q \r \h", &two)),
        ("STYLEREF of two runs", simple("STYLEREF 1", &two)),
        ("SEQ of two runs", complex("SEQ 図", &[text("1"), bold("2")].concat())),
        ("PAGE", simple("PAGE", &text("1"))),
        ("DATE", complex("DATE", &[text("2020"), bold("/01/01")].concat())),
        ("CITATION", complex(r"CITATION S \l 1041", &[text("(Smith, "), bold("2020)")].concat())),
        ("ADDIN", complex("ADDIN X.Y {payload}", &[text("[1]"), bold("[2]")].concat())),
        ("ADDIN with data", [
            run(r#"<w:fldChar w:fldCharType="begin"><w:fldData xml:space="preserve">AAAA</w:fldData></w:fldChar>"#),
            run(r#"<w:instrText xml:space="preserve"> ADDIN X </w:instrText>"#),
            run(r#"<w:fldChar w:fldCharType="separate"/>"#),
            text("[1]"),
            run(r#"<w:fldChar w:fldCharType="end"/>"#),
        ].concat()),
        ("empty result", complex("REF Q", "")),
        ("no separator", [
            run(r#"<w:fldChar w:fldCharType="begin"/>"#),
            run(r#"<w:instrText xml:space="preserve"> SEQ x \h </w:instrText>"#),
            run(r#"<w:fldChar w:fldCharType="end"/>"#),
        ].concat()),
        ("nested in the code", [
            run(r#"<w:fldChar w:fldCharType="begin"/>"#),
            run(r#"<w:instrText xml:space="preserve"> IF </w:instrText>"#),
            complex("PAGE", &text("3")),
            run(r#"<w:instrText xml:space="preserve"> = 3 "はい" "いいえ" </w:instrText>"#),
            run(r#"<w:fldChar w:fldCharType="separate"/>"#),
            text("はい"),
            run(r#"<w:fldChar w:fldCharType="end"/>"#),
        ].concat()),
        ("nested in the result", complex("ADDIN Y", &[text("a"), complex("AUTHOR", &text("山田")), text("b")].concat())),
        ("tab, break and symbol", complex("QUOTE x", &run(
            r#"<w:t>a</w:t><w:tab/><w:t>b</w:t><w:br/><w:sym w:font="Symbol" w:char="F061"/><w:t>c</w:t>"#))),
        ("symbol in a reference", complex(r"REF Q \h", &[
            text("対"),
            run(r#"<w:sym w:font="Symbol" w:char="F061"/>"#),
        ].concat())),
        ("inserted result", complex("REF Q", &format!("<w:ins {MARK}>{}</w:ins>", text("新")))),
        ("deleted result", complex("REF Q", &format!(
            r#"<w:del {MARK}><w:r><w:delText>旧</w:delText></w:r></w:del>{}"#, text("新")))),
        ("in a link", format!(r#"<w:hyperlink w:anchor="Q" w:history="1">{}</w:hyperlink>"#, complex(r"PAGEREF Q \h", &text("5")))),
        ("in a content control", format!(
            r#"<w:sdt><w:sdtPr><w:alias w:val="s"/><w:id w:val="77"/></w:sdtPr><w:sdtContent>{}</w:sdtContent></w:sdt>"#,
            complex("REF Q", &text("対象")))),
        ("bookmark in the result", complex("REF Q", &format!(
            r#"{}<w:bookmarkStart w:id="31" w:name="Inner"/>{}<w:bookmarkEnd w:id="31"/>"#, text("対"), text("象")))),
        ("proof marks in the result", complex("REF Q", &format!(
            r#"<w:proofErr w:type="spellStart"/>{}<w:proofErr w:type="spellEnd"/>"#, text("対象")))),
        ("EQ", complex(r"EQ \f(1,2)", "")),
        ("SYMBOL", complex(r#"SYMBOL 97 \f "Symbol""#, &text("α"))),
        ("HYPERLINK", complex(r#"HYPERLINK "https://example.com""#, &[text("例"), bold("示")].concat())),
        ("check box", [
            run(r#"<w:fldChar w:fldCharType="begin"><w:ffData><w:name w:val="c"/><w:enabled/><w:checkBox><w:sizeAuto/><w:default w:val="0"/></w:checkBox></w:ffData></w:fldChar>"#),
            run(r#"<w:instrText xml:space="preserve"> FORMCHECKBOX </w:instrText>"#),
            run(r#"<w:fldChar w:fldCharType="end"/>"#),
        ].concat()),
        ("not a field: symbol", run(r#"<w:sym w:font="Wingdings" w:char="F0FC"/>"#)),
        ("not a field: rsid runs", 
            r#"<w:r w:rsidR="00AB12CD"><w:t>甲</w:t></w:r><w:proofErr w:type="gramStart"/><w:r w:rsidR="00EF3456"><w:t>乙</w:t></w:r>"#.to_string()),
    ]
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Story {
    Body,
    Cell,
    TextBox,
    Footnote,
    Endnote,
}

const STORIES: [Story; 5] = [
    Story::Body,
    Story::Cell,
    Story::TextBox,
    Story::Footnote,
    Story::Endnote,
];

impl Story {
    fn part(self) -> &'static str {
        match self {
            Story::Footnote => "word/footnotes.xml",
            Story::Endnote => "word/endnotes.xml",
            _ => "word/document.xml",
        }
    }
}

/// A package with `content` as the paragraphs of `story`, the target
/// paragraph `Q`, and one paragraph in every other story.
fn package(story: Story, content: &str) -> Vec<u8> {
    let ns = common::NAMESPACES;
    let own = |wanted: Story, otherwise: &str| {
        if story == wanted {
            content.to_string()
        } else {
            paragraph(&text(otherwise))
        }
    };
    let body = [
        own(Story::Body, "本文"),
        paragraph(&format!(
            r#"<w:bookmarkStart w:id="8" w:name="Q"/>{}<w:bookmarkEnd w:id="8"/>"#,
            text("対象")
        )),
        format!(
            r#"<w:tbl><w:tblPr><w:tblW w:w="5000" w:type="dxa"/></w:tblPr><w:tblGrid><w:gridCol w:w="5000"/></w:tblGrid><w:tr><w:tc><w:tcPr><w:tcW w:w="5000" w:type="dxa"/></w:tcPr>{}</w:tc></w:tr></w:tbl>"#,
            own(Story::Cell, "欄")
        ),
        paragraph(&run(&format!(
            r#"<w:drawing><wp:inline distT="0" distB="0" distL="0" distR="0"><wp:extent cx="1905000" cy="952500"/><wp:docPr id="1" name="Box"/><a:graphic><a:graphicData uri="http://schemas.microsoft.com/office/word/2010/wordprocessingShape"><wps:wsp><wps:cNvSpPr txBox="1"/><wps:spPr><a:prstGeom prst="rect"><a:avLst/></a:prstGeom></wps:spPr><wps:txbx><w:txbxContent>{}</w:txbxContent></wps:txbx><wps:bodyPr/></wps:wsp></a:graphicData></a:graphic></wp:inline></w:drawing>"#,
            own(Story::TextBox, "枠")
        ))),
        paragraph(&[
            text("注"),
            run(r#"<w:footnoteReference w:id="1"/>"#),
            run(r#"<w:endnoteReference w:id="1"/>"#),
        ].concat()),
    ]
    .concat();
    let notes = |kind: &str, content: String| {
        format!(
            r#"<w:{kind}s {ns}><w:{kind} w:type="separator" w:id="-1"><w:p><w:r><w:separator/></w:r></w:p></w:{kind}><w:{kind} w:type="continuationSeparator" w:id="0"><w:p><w:r><w:continuationSeparator/></w:r></w:p></w:{kind}><w:{kind} w:id="1">{content}</w:{kind}></w:{kind}s>"#
        )
    };
    let word = "application/vnd.openxmlformats-officedocument.wordprocessingml";
    let relation = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    for (name, content) in [
        (
            "[Content_Types].xml",
            format!(
                r#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="xml" ContentType="application/xml"/><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Override PartName="/word/document.xml" ContentType="{word}.document.main+xml"/><Override PartName="/word/styles.xml" ContentType="{word}.styles+xml"/><Override PartName="/word/footnotes.xml" ContentType="{word}.footnotes+xml"/><Override PartName="/word/endnotes.xml" ContentType="{word}.endnotes+xml"/></Types>"#
            ),
        ),
        (
            "_rels/.rels",
            format!(
                r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="{relation}/officeDocument" Target="word/document.xml"/></Relationships>"#
            ),
        ),
        (
            "word/_rels/document.xml.rels",
            format!(
                r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="{relation}/styles" Target="styles.xml"/><Relationship Id="rId2" Type="{relation}/footnotes" Target="footnotes.xml"/><Relationship Id="rId3" Type="{relation}/endnotes" Target="endnotes.xml"/></Relationships>"#
            ),
        ),
        (
            "word/styles.xml",
            format!(
                r#"<w:styles {ns}><w:style w:type="paragraph" w:default="1" w:styleId="a"><w:name w:val="Normal"/></w:style><w:style w:type="paragraph" w:styleId="1"><w:name w:val="heading 1"/><w:basedOn w:val="a"/><w:pPr><w:outlineLvl w:val="0"/></w:pPr></w:style></w:styles>"#
            ),
        ),
        (
            "word/document.xml",
            format!(
                r#"<w:document {ns}><w:body>{body}<w:sectPr><w:pgSz w:w="11906" w:h="16838"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440" w:header="720" w:footer="720" w:gutter="0"/></w:sectPr></w:body></w:document>"#
            ),
        ),
        (
            "word/footnotes.xml",
            notes("footnote", own(Story::Footnote, "脚注")),
        ),
        (
            "word/endnotes.xml",
            notes("endnote", own(Story::Endnote, "文末")),
        ),
    ] {
        zip.start_file(name, zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.write_all(content.as_bytes()).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

/// The stories' saved XML, without what a save may write either way: the
/// attribute that keeps spaces, and the declaration.
fn saved(document: &WordDocument) -> Vec<String> {
    let bytes = document.export_docx().expect("export");
    [
        "word/document.xml",
        "word/footnotes.xml",
        "word/endnotes.xml",
    ]
    .iter()
    .map(|name| {
        let xml = common::part(&bytes, name).replace(r#" xml:space="preserve""#, "");
        match xml.find("<w:") {
            Some(at) => xml[at..].to_string(),
            None => xml,
        }
    })
    .collect()
}

struct Editor(Session);

impl Editor {
    fn open(story: Story, content: &str) -> Self {
        Self(Session::new(common::load(&package(story, content))))
    }

    fn part(&self, story: Story) -> String {
        common::part(&self.0.document.export_docx().unwrap(), story.part())
            .replace(r#" xml:space="preserve""#, "")
    }

    /// The surface whose text starts with `prefix`, after any note mark.
    fn surface(&self, needle: &str) -> usize {
        (0..self.0.document.paragraph_count())
            .find(|&index| {
                self.0
                    .document
                    .rendered_paragraph_text(index)
                    .contains(needle)
            })
            .unwrap_or_else(|| panic!("no paragraph with {needle}"))
    }

    fn text(&self, index: usize) -> String {
        self.0.document.rendered_paragraph_text(index)
    }

    fn send(&mut self, commands: serde_json::Value) -> Result<(), String> {
        let request = serde_json::from_value(json!({ "commands": commands })).unwrap();
        jade_docx_editor::headless_api::apply_headless_commands_with_executor_to_document(
            &mut self.0.document,
            &mut self.0.executor,
            None,
            &request,
        )
        .map(|_| ())
        .map_err(|error| format!("{error:?}"))
    }

    fn insert(&mut self, paragraph: usize, offset: usize, text: &str) {
        self.send(json!([{ "type": "insert_text", "paragraph": paragraph, "offset": offset, "text": text }])).unwrap();
    }

    fn delete(&mut self, paragraph: usize, start: usize, end: usize) {
        self.send(json!([{ "type": "replace_range", "start_paragraph": paragraph, "start_offset": start, "end_paragraph": paragraph, "end_offset": end, "text": "" }])).unwrap();
    }
}

/// One character typed far from a field changes that character alone, and
/// undo gives every story back byte for byte.
#[test]
fn typing_beside_a_field_leaves_it_as_it_was() {
    let mut failures = Vec::new();
    for story in STORIES {
        for (name, shape) in shapes() {
            let mut editor = Editor::open(
                story,
                &paragraph(&[text("頭部"), shape, text("後文")].concat()),
            );
            let original = saved(&editor.0.document);
            let index = editor.surface("頭部");
            let at = editor.text(index).rfind("文").unwrap();
            editor.insert(index, at, "★");
            let expected: Vec<_> = original
                .iter()
                .map(|xml| xml.replace("後文", "後★文"))
                .collect();
            let actual = saved(&editor.0.document);
            if actual != expected {
                failures.push(format!(
                    "{story:?} / {name}: typing\n{}",
                    difference(&expected, &actual)
                ));
            }
            editor.0.undo();
            let undone = saved(&editor.0.document);
            if undone != original {
                failures.push(format!(
                    "{story:?} / {name}: undo\n{}",
                    difference(&original, &undone)
                ));
            }
        }
    }
    assert!(
        failures.is_empty(),
        "{} failures\n{}",
        failures.len(),
        failures.join("\n")
    );
}

fn difference(expected: &[String], actual: &[String]) -> String {
    expected
        .iter()
        .zip(actual)
        .filter(|(expected, actual)| expected != actual)
        .map(|(expected, actual)| {
            let same = expected
                .char_indices()
                .zip(actual.chars())
                .find(|((_, a), b)| a != b)
                .map_or(expected.len().min(actual.len()), |((at, _), _)| at);
            let from = (0..=same.saturating_sub(60))
                .rev()
                .find(|&at| expected.is_char_boundary(at))
                .unwrap_or(0);
            let shown = |xml: &str| {
                xml.get(from..)
                    .unwrap_or("")
                    .chars()
                    .take(400)
                    .collect::<String>()
            };
            format!(
                "  expected …{}\n  actual   …{}",
                shown(expected),
                shown(actual)
            )
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// Formatting the text beside a field changes that text alone.
#[test]
fn formatting_beside_a_field_leaves_it_as_it_was() {
    let mut failures = Vec::new();
    for story in STORIES {
        for (name, shape) in shapes() {
            let mut editor = Editor::open(
                story,
                &paragraph(&[text("頭部"), shape, text("後文")].concat()),
            );
            let original = saved(&editor.0.document);
            let index = editor.surface("頭部");
            let at = editor.text(index).rfind("後文").unwrap();
            editor
                .send(json!([{ "type": "set_run_format", "start_paragraph": index, "start_offset": at, "end_paragraph": index, "end_offset": at + 6, "format": { "italic": true } }]))
                .unwrap();
            let plain = |xml: &String| {
                xml.replace("<w:rPr><w:i/><w:iCs/></w:rPr>", "")
                    .replace("<w:rPr><w:i/></w:rPr>", "")
            };
            let actual: Vec<_> = saved(&editor.0.document).iter().map(plain).collect();
            if actual != original {
                failures.push(format!(
                    "{story:?} / {name}: formatting\n{}",
                    difference(&original, &actual)
                ));
            }
            editor.0.undo();
            let undone = saved(&editor.0.document);
            if undone != original {
                failures.push(format!(
                    "{story:?} / {name}: undo\n{}",
                    difference(&original, &undone)
                ));
            }
        }
    }
    assert!(
        failures.is_empty(),
        "{} failures\n{}",
        failures.len(),
        failures.join("\n")
    );
}

/// Backspace over a field, whole or in part, and undo.
#[test]
fn undoing_a_deletion_in_a_field_restores_the_field() {
    let mut failures = Vec::new();
    for story in STORIES {
        for (name, shape) in shapes() {
            let content = paragraph(&[text("頭部"), shape, text("後文")].concat());
            let start = "頭部".len();
            let editor = Editor::open(story, &content);
            let index = editor.surface("頭部");
            let shown = editor.text(index);
            let start = shown.find("頭部").unwrap() + start;
            let end = shown.rfind("後文").unwrap();
            let cuts: Vec<usize> = shown[start..end]
                .char_indices()
                .map(|(at, _)| start + at)
                .chain([end])
                .collect();
            for from in 0..cuts.len() {
                for to in from + 1..cuts.len() {
                    let mut editor = Editor::open(story, &content);
                    let original = saved(&editor.0.document);
                    let range = format!("{story:?} / {name} {:?}", &shown[cuts[from]..cuts[to]]);
                    editor.delete(index, cuts[from], cuts[to]);
                    let after = saved(&editor.0.document);
                    editor.0.undo();
                    let undone = saved(&editor.0.document);
                    if undone != original {
                        failures.push(format!("{range}: undo\n{}", difference(&original, &undone)));
                    }
                    editor.0.redo();
                    let redone = saved(&editor.0.document);
                    if redone != after {
                        failures.push(format!("{range}: redo\n{}", difference(&after, &redone)));
                    }
                }
            }
        }
    }
    assert!(
        failures.is_empty(),
        "{} failures\n{}",
        failures.len(),
        failures.join("\n")
    );
}

/// The saved text of `story`'s paragraph with 頭部, without field codes.
fn saved_text(editor: &Editor, story: Story) -> String {
    let xml = editor.part(story);
    let parsed = roxmltree::Document::parse(&xml).unwrap();
    let paragraph = parsed
        .descendants()
        .filter(|node| node.tag_name().name() == "p")
        .filter(|node| {
            !node
                .descendants()
                .any(|child| child.tag_name().name() == "txbxContent")
        })
        .find(|node| node.descendants().any(|child| child.text() == Some("頭部")))
        .unwrap();
    paragraph
        .descendants()
        .filter(|node| node.tag_name().name() == "t")
        .filter_map(|node| node.text())
        .collect()
}

/// A part of a result deleted in the editor is deleted from the file.
#[test]
fn a_deleted_part_of_a_result_is_not_saved() {
    for story in STORIES {
        for (code, first, second) in [
            (r"REF Q \r \h", "第2", "条"),
            (r"REF Q \h", "対", "象"),
            ("STYLEREF 1", "総", "則"),
            (r"CITATION S \l 1041", "(Smith, ", "2020)"),
            ("ADDIN X.Y", "[1]", "[2]"),
            ("DOCPROPERTY Title", "題", "名"),
        ] {
            for write in [simple, complex] {
                let content = paragraph(
                    &[
                        text("頭部"),
                        write(code, &[text(first), bold(second)].concat()),
                        text("後文"),
                    ]
                    .concat(),
                );
                for (cut, left) in [(first, second), (second, first)] {
                    let mut editor = Editor::open(story, &content);
                    let index = editor.surface("頭部");
                    let shown = editor.text(index);
                    // A live value in place of the saved one has no part to cut.
                    let Some(whole) = shown.find(&[first, second].concat()) else {
                        continue;
                    };
                    let at = if cut == first {
                        whole
                    } else {
                        whole + first.len()
                    };
                    editor.delete(index, at, at + cut.len());
                    assert_eq!(
                        saved_text(&editor, story),
                        format!("頭部{left}後文"),
                        "{story:?} {code}: {}",
                        editor.part(story)
                    );
                }
            }
        }
    }
}

/// What is typed after a cross-reference is plain text beside it.
#[test]
fn text_typed_after_a_linked_reference_is_not_part_of_the_link() {
    for story in STORIES {
        for write in [simple, complex] {
            let reference = write(r"REF Q \h", &text("対象"));
            for after in ["後文", ""] {
                let tail = if after.is_empty() {
                    String::new()
                } else {
                    text(after)
                };
                let mut editor = Editor::open(
                    story,
                    &paragraph(&[text("頭部"), reference.clone(), tail].concat()),
                );
                let index = editor.surface("頭部");
                let end = editor.text(index).find("頭部対象").unwrap() + "頭部対象".len();
                editor.insert(index, end, "★");
                let xml = editor.part(story);
                assert!(!xml.contains("<w:hyperlink"), "{story:?}: {xml}");
                let kept = reference.replace(r#" xml:space="preserve""#, "");
                assert!(xml.contains(&kept), "{story:?}: {xml}");
                assert!(xml.contains("<w:r><w:t>★"), "{story:?}: {xml}");
            }
            for (cut, replaced) in [("対象", "頭部★後文"), ("象", "頭部対★後文")] {
                let mut editor = Editor::open(
                    story,
                    &paragraph(&[text("頭部"), reference.clone(), text("後文")].concat()),
                );
                let index = editor.surface("頭部");
                let shown = editor.text(index);
                let at = shown.find("頭部対象").unwrap() + "頭部対象".len() - cut.len();
                editor
                    .send(json!([{ "type": "replace_range", "start_paragraph": index, "start_offset": at, "end_paragraph": index, "end_offset": at + cut.len(), "text": "★" }]))
                    .unwrap();
                let xml = editor.part(story);
                assert_eq!(saved_text(&editor, story), replaced, "{story:?}: {xml}");
                assert!(!xml.contains("<w:hyperlink"), "{story:?}: {xml}");
            }
        }
    }
}

/// An edited paragraph, saved and opened again, shows the same text, and an
/// offset in it is the same place.
#[test]
fn offsets_are_the_same_places_after_a_reload() {
    let mut failures = Vec::new();
    for story in STORIES {
        for (name, shape) in shapes() {
            let mut editor = Editor::open(
                story,
                &paragraph(&[text("頭部"), shape, text("後文")].concat()),
            );
            let index = editor.surface("頭部");
            let start = editor.text(index).find("頭部").unwrap() + "頭部".len();
            editor.insert(index, start, "★");
            let bytes = editor.0.document.export_docx().unwrap();
            let mut reloaded = Editor(Session::new(common::load(&bytes)));
            let shown = editor.text(index);
            if reloaded.text(index) != shown {
                failures.push(format!(
                    "{story:?} / {name}: {shown:?} is {:?} after a reload",
                    reloaded.text(index)
                ));
                continue;
            }
            for editor in [&mut editor, &mut reloaded] {
                editor.insert(index, shown.rfind("文").unwrap(), "☆");
                let xml = editor.part(story);
                if !xml.contains("後☆文") {
                    failures.push(format!("{story:?} / {name}: typed elsewhere: {xml}"));
                }
            }
        }
    }
    assert!(
        failures.is_empty(),
        "{} failures\n{}",
        failures.len(),
        failures.join("\n")
    );
}

#[derive(Clone, Debug)]
enum Edit {
    Insert { at: usize, text: &'static str },
    Delete { at: usize, len: usize },
    Bold { at: usize, len: usize },
    Undo,
    Redo,
}

fn edits() -> impl Strategy<Value = Vec<Edit>> {
    let edit = prop_oneof![
        4 => (any::<usize>(), prop::sample::select(vec!["★", "a", "字句", "\t"])).prop_map(|(at, text)| Edit::Insert { at, text }),
        4 => (any::<usize>(), 1usize..4).prop_map(|(at, len)| Edit::Delete { at, len }),
        2 => (any::<usize>(), 1usize..4).prop_map(|(at, len)| Edit::Bold { at, len }),
        1 => Just(Edit::Undo),
        1 => Just(Edit::Redo),
    ];
    prop::collection::vec(edit, 1..8)
}

/// `w:p` elements of `xml` that hold none of the others.
fn paragraphs(xml: &str) -> Vec<String> {
    let parsed = roxmltree::Document::parse(xml).unwrap();
    parsed
        .descendants()
        .filter(|node| node.tag_name().name() == "p")
        .filter(|node| {
            !node
                .descendants()
                .skip(1)
                .any(|child| child.tag_name().name() == "p")
        })
        .map(|node| xml[node.range()].to_string())
        .collect()
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 256, ..ProptestConfig::default() })]

    /// Edits anywhere in one paragraph leave the paragraphs around it, in its
    /// own story and in the others, as they were, and undoing them all gives
    /// the file back.
    #[test]
    fn random_edits_change_their_own_paragraph_and_undo_exactly(
        story in prop::sample::select(STORIES.to_vec()),
        picks in prop::collection::vec(0..shapes().len(), 3),
        edits in edits(),
    ) {
        let shapes = shapes();
        // An id is one thing's: a second use of a shape has its own.
        let uses = std::cell::Cell::new(0);
        let own_ids = |shape: &str| {
            uses.set(uses.get() + 1);
            let id = |own: u32| format!(r#"w:id="{own}"#);
            [91, 31].iter().fold(shape.to_string(), |shape, &own| {
                shape.replace(&format!("{}\"", id(own)), &format!("{}\"", id(own + uses.get() * 100)))
            })
            .replace(r#"w:val="77""#, &format!(r#"w:val="{}""#, 77 + uses.get()))
            .replace("Inner", &format!("Inner{}", uses.get()))
        };
        let around = |tag: &str, picks: &[usize]| {
            let mut content = text(tag);
            for &pick in picks {
                content.push_str(&own_ids(&shapes[pick].1));
                content.push_str(&text("間"));
            }
            paragraph(&content)
        };
        let content = [around("前段", &picks[1..2]), around("頭部", &picks), around("次段", &picks[2..])].concat();
        let mut editor = Editor::open(story, &content);
        let original = saved(&editor.0.document);
        let index = editor.surface("頭部");
        let mut done = 0usize;
        let mut undone = 0usize;
        for edit in &edits {
            let shown = editor.text(index);
            // A note's own number is not part of the text.
            let from = shown.find("頭部").map_or(0, |at| if at < 8 { at } else { 0 });
            let places: Vec<usize> = shown.char_indices().map(|(at, _)| at).chain([shown.len()]).filter(|&at| at >= from).collect();
            let place = |at: usize| places[at % places.len()];
            let span = |at: usize, len: usize| {
                let first = at % places.len();
                (places[first], places[(first + len).min(places.len() - 1)])
            };
            let before = saved(&editor.0.document);
            let result = match *edit {
                Edit::Insert { at, text } => editor.send(json!([{ "type": "insert_text", "paragraph": index, "offset": place(at), "text": text }])),
                Edit::Delete { at, len } => {
                    let (start, end) = span(at, len);
                    if start == end { continue; }
                    editor.send(json!([{ "type": "replace_range", "start_paragraph": index, "start_offset": start, "end_paragraph": index, "end_offset": end, "text": "" }]))
                }
                Edit::Bold { at, len } => {
                    let (start, end) = span(at, len);
                    if start == end { continue; }
                    editor.send(json!([{ "type": "set_run_format", "start_paragraph": index, "start_offset": start, "end_paragraph": index, "end_offset": end, "format": { "bold": true } }]))
                }
                Edit::Undo => {
                    if done > 0 { editor.0.undo(); done -= 1; undone += 1; }
                    continue;
                }
                Edit::Redo => {
                    if undone > 0 { editor.0.redo(); done += 1; undone -= 1; }
                    continue;
                }
            };
            match result {
                Ok(()) => { done += 1; undone = 0; }
                Err(error) => {
                    prop_assert_eq!(saved(&editor.0.document), before, "a refused edit changed the file: {}", error);
                    // A live value the file has no text for cannot be cut.
                    let in_a_value = matches!(edit, Edit::Bold { .. }) && error.contains("InvalidSelection");
                    prop_assert!(in_a_value, "{:?} refused in {:?}: {}", edit, shown, error);
                }
            }
            for (old, new) in original.iter().zip(saved(&editor.0.document)) {
                let kept = |xml: &str| paragraphs(xml).into_iter().filter(|p| p.contains("前段") || p.contains("次段") || p.contains("対象</w:t></w:r><w:bookmarkEnd w:id=\"8\"")).collect::<Vec<_>>();
                prop_assert_eq!(kept(old), kept(&new), "after {:?}", edit);
            }
        }
        while editor.0.executor.can_undo() && done > 0 {
            editor.0.undo();
            done -= 1;
        }
        let end = saved(&editor.0.document);
        prop_assert!(end == original, "undo all\n{}", difference(&original, &end));
    }
}
