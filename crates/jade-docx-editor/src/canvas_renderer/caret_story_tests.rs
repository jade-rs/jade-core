//! The caret keys keep to the story the caret is in, whatever other stories
//! are laid out between its paragraphs.

use super::recording_host::RecordingHost;
use super::*;
use crate::word_document::WordDocument;
use jade_painter::recording::RecordingPainter;
use proptest::prelude::*;
use std::io::Write;

/// What a body or cell paragraph is made of.
#[derive(Clone, Debug)]
pub(super) struct Words {
    pub text: String,
    pub footnotes: usize,
    pub endnote: bool,
    pub text_box: bool,
}

#[derive(Clone, Debug)]
pub(super) enum Block {
    Paragraph(Words),
    /// Rows of two cells.
    Table(Vec<[Words; 2]>),
    /// The same, of vertical text.
    VerticalTable(Vec<[Words; 2]>),
}

#[derive(Clone, Copy, Debug)]
pub(super) enum Key {
    Move(CaretMovement),
    /// Page Down, or Page Up, over this many pixels.
    Page(f64),
}

#[derive(Default)]
struct Package {
    footnotes: usize,
    endnotes: usize,
    boxes: usize,
}

impl Package {
    fn paragraph(&mut self, words: &Words) -> String {
        let run = |text: &str| {
            let text = ["\t", "\n", "\u{c}", "\u{e}"]
                .into_iter()
                .zip([
                    "<w:tab/>",
                    "<w:br/>",
                    r#"<w:br w:type="page"/>"#,
                    r#"<w:br w:type="column"/>"#,
                ])
                .fold(text.to_string(), |text, (character, element)| {
                    let element = format!(r#"</w:t>{element}<w:t xml:space="preserve">"#);
                    text.replace(character, &element)
                });
            format!(r#"<w:r><w:t xml:space="preserve">{text}</w:t></w:r>"#)
        };
        let middle = words.text.chars().count() / 2;
        let head: String = words.text.chars().take(middle).collect();
        let tail: String = words.text.chars().skip(middle).collect();
        let mut xml = run(&head);
        for _ in 0..words.footnotes {
            self.footnotes += 1;
            xml += &format!(
                r#"<w:r><w:footnoteReference w:id="{}"/></w:r>"#,
                self.footnotes
            );
        }
        if words.text_box {
            self.boxes += 1;
            xml += &format!(
                r#"<w:r><mc:AlternateContent><mc:Choice Requires="wps"><w:drawing><wp:inline distT="0" distB="0" distL="0" distR="0"><wp:extent cx="1905000" cy="762000"/><wp:docPr id="{}" name="box"/><a:graphic><a:graphicData uri="http://schemas.microsoft.com/office/word/2010/wordprocessingShape"><wps:wsp><wps:cNvSpPr txBox="1"/><wps:spPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="1905000" cy="762000"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom></wps:spPr><wps:txbx><w:txbxContent><w:p>{}</w:p><w:p>{}</w:p></w:txbxContent></wps:txbx><wps:bodyPr/></wps:wsp></a:graphicData></a:graphic></wp:inline></w:drawing></mc:Choice></mc:AlternateContent></w:r>"#,
                self.boxes,
                run("box one"),
                run("two"),
            );
        }
        if words.endnote {
            self.endnotes += 1;
            xml += &format!(
                r#"<w:r><w:endnoteReference w:id="{}"/></w:r>"#,
                self.endnotes
            );
        }
        format!("<w:p>{xml}{}</w:p>", run(&tail))
    }

    fn block(&mut self, block: &Block) -> String {
        match block {
            Block::Paragraph(words) => self.paragraph(words),
            Block::Table(rows) | Block::VerticalTable(rows) => {
                let (direction, height) = match block {
                    Block::VerticalTable(_) => (
                        r#"<w:textDirection w:val="tbRlV"/>"#,
                        r#"<w:trPr><w:trHeight w:val="1800" w:hRule="exact"/></w:trPr>"#,
                    ),
                    _ => ("", ""),
                };
                let rows: String = rows
                    .iter()
                    .map(|cells| {
                        let cells: String = cells
                            .iter()
                            .map(|words| {
                                format!(
                                    r#"<w:tc><w:tcPr><w:tcW w:w="4000" w:type="dxa"/>{direction}</w:tcPr>{}</w:tc>"#,
                                    self.paragraph(words)
                                )
                            })
                            .collect();
                        format!("<w:tr>{height}{cells}</w:tr>")
                    })
                    .collect();
                format!(
                    r#"<w:tbl><w:tblPr><w:tblW w:w="8000" w:type="dxa"/></w:tblPr><w:tblGrid><w:gridCol w:w="4000"/><w:gridCol w:w="4000"/></w:tblGrid>{rows}</w:tbl>"#
                )
            }
        }
    }
}

fn load(blocks: &[Block], columns: usize, vertical: bool) -> WordDocument {
    let ns = r#"xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" xmlns:wp="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:wps="http://schemas.microsoft.com/office/word/2010/wordprocessingShape" xmlns:mc="http://schemas.openxmlformats.org/markup-compatibility/2006""#;
    let package = "http://schemas.openxmlformats.org/package/2006";
    let office = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
    let main = "application/vnd.openxmlformats-officedocument.wordprocessingml";
    let mut used = Package::default();
    let direction = if vertical {
        r#"<w:textDirection w:val="tbRl"/>"#
    } else {
        ""
    };
    // A document ends with a paragraph.
    let body: String = blocks
        .iter()
        .map(|block| used.block(block))
        .collect::<String>()
        + r#"<w:p><w:r><w:t>end</w:t></w:r></w:p>"#;
    let notes = |tag: &str, count: usize| {
        let notes: String = (1..=count)
            .map(|id| {
                format!(
                    r#"<w:{tag} w:id="{id}"><w:p><w:r><w:{tag}Ref/></w:r><w:r><w:t xml:space="preserve"> note {id}</w:t></w:r></w:p><w:p><w:r><w:t>more</w:t></w:r></w:p></w:{tag}>"#
                )
            })
            .collect();
        format!("<w:{tag}s {ns}>{notes}</w:{tag}s>")
    };
    let part = |name: &str, kind: &str| {
        format!(r#"<Override PartName="/word/{name}.xml" ContentType="{main}.{kind}+xml"/>"#)
    };
    let relationship = |id: &str, kind: &str, target: &str| {
        format!(r#"<Relationship Id="{id}" Type="{office}/{kind}" Target="{target}.xml"/>"#)
    };
    let mut cursor = std::io::Cursor::new(Vec::new());
    let mut zip = zip::ZipWriter::new(&mut cursor);
    for (path, content) in [
        (
            "[Content_Types].xml",
            format!(
                r#"<Types xmlns="{package}/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/>{}{}{}{}</Types>"#,
                part("document", "document.main"),
                part("header1", "header"),
                part("footnotes", "footnotes"),
                part("endnotes", "endnotes"),
            ),
        ),
        (
            "_rels/.rels",
            format!(
                r#"<Relationships xmlns="{package}/relationships">{}</Relationships>"#,
                relationship("rId1", "officeDocument", "word/document")
            ),
        ),
        (
            "word/_rels/document.xml.rels",
            format!(
                r#"<Relationships xmlns="{package}/relationships">{}{}{}</Relationships>"#,
                relationship("rId1", "header", "header1"),
                relationship("rId2", "footnotes", "footnotes"),
                relationship("rId3", "endnotes", "endnotes"),
            ),
        ),
        (
            "word/header1.xml",
            format!("<w:hdr {ns}><w:p><w:r><w:t>header</w:t></w:r></w:p></w:hdr>"),
        ),
        ("word/footnotes.xml", notes("footnote", used.footnotes)),
        ("word/endnotes.xml", notes("endnote", used.endnotes)),
        (
            "word/document.xml",
            format!(
                r#"<w:document {ns}><w:body>{body}<w:sectPr><w:headerReference w:type="default" r:id="rId1"/><w:pgSz w:w="12240" w:h="7920"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440" w:header="720" w:footer="720"/><w:cols w:num="{columns}" w:space="720"/>{direction}</w:sectPr></w:body></w:document>"#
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

pub(super) struct Editor {
    pub document: WordDocument,
    pub renderer: CanvasRenderer<RecordingPainter>,
    goal: Option<f64>,
}

impl Editor {
    pub fn open(blocks: &[Block], columns: usize) -> Self {
        Self::open_directed(blocks, columns, false)
    }

    /// [`Self::open`], of vertical text if `vertical`.
    pub fn open_directed(blocks: &[Block], columns: usize, vertical: bool) -> Self {
        let document = load(blocks, columns, vertical);
        let host = RecordingHost {
            painter: RecordingPainter::new(),
        };
        let mut renderer =
            CanvasRenderer::with_host(Box::new(host), false).expect("recording renderer");
        renderer.sync_word_document(&document);
        renderer
            .render_with_numbering_rc(
                Rc::clone(document.document.as_ref().expect("document")),
                &Options::default(),
                None,
                document.header_lines.as_deref(),
                document.footer_lines.as_deref(),
                None,
            )
            .expect("render");
        Self {
            document,
            renderer,
            goal: None,
        }
    }

    pub fn place(&mut self, paragraph: usize, offset: usize) {
        let caret = SelectionRange::collapsed(TextPosition::new(paragraph, offset));
        self.renderer.set_selection_range(Some(caret));
        self.goal = None;
    }

    pub fn caret(&self) -> TextPosition {
        self.renderer.selection_range().expect("a caret").focus
    }

    pub fn press(&mut self, key: Key, extend: bool) -> TextPosition {
        let range = self.renderer.selection_range();
        let range = match key {
            Key::Move(movement) => {
                let (range, goal) = self.renderer.navigate_selection(
                    &self.document,
                    range,
                    movement,
                    extend,
                    self.goal,
                );
                self.goal = goal;
                range
            }
            Key::Page(distance) => {
                let Some(caret) = self.renderer.caret_metrics_at(self.caret()) else {
                    return self.caret();
                };
                let (range, goal) = self.renderer.navigate_selection_to_point(
                    &self.document,
                    range,
                    (caret.x, caret.absolute_top + distance),
                    extend,
                    self.goal,
                );
                self.goal = goal;
                range
            }
        };
        self.renderer.set_selection_range(Some(range));
        self.caret()
    }

    /// The paragraphs Up ends in: the first of `story`, or the cells of the
    /// first row where that is in a table.
    pub fn top_of(&self, story: &[usize]) -> Vec<usize> {
        let layout = self.renderer.selection_manager();
        let row = |paragraph: usize| {
            let cell = layout.cell_layout(layout.cell_id_for_paragraph(paragraph)?)?;
            Some((cell.table_id, cell.row))
        };
        let first = row(story[0]);
        (story.iter().copied())
            .filter(|&index| index == story[0] || first.is_some() && row(index) == first)
            .collect()
    }

    /// The paragraphs the caret goes through from `paragraph` by `key` alone.
    fn walk(&mut self, paragraph: usize, key: Key) -> Vec<usize> {
        self.place(paragraph, 0);
        let mut paragraphs = vec![paragraph];
        loop {
            let from = (self.caret(), self.renderer.caret_affinity());
            let to = self.press(key, false);
            if (to, self.renderer.caret_affinity()) == from {
                return paragraphs;
            }
            if paragraphs.last() != Some(&to.paragraph) {
                paragraphs.push(to.paragraph);
            }
        }
    }
}

pub(super) fn plain(text: &str) -> Words {
    Words {
        text: text.into(),
        footnotes: 0,
        endnote: false,
        text_box: false,
    }
}

const NEXT: [Key; 8] = [
    Key::Move(CaretMovement::Right),
    Key::Move(CaretMovement::Down),
    Key::Move(CaretMovement::WordRight),
    Key::Move(CaretMovement::ParagraphNext),
    Key::Move(CaretMovement::ParagraphEnd),
    Key::Move(CaretMovement::LineEnd),
    Key::Move(CaretMovement::DocumentEnd),
    Key::Page(300.0),
];

const PREVIOUS: [Key; 8] = [
    Key::Move(CaretMovement::Left),
    Key::Move(CaretMovement::Up),
    Key::Move(CaretMovement::WordLeft),
    Key::Move(CaretMovement::ParagraphPrevious),
    Key::Move(CaretMovement::ParagraphStart),
    Key::Move(CaretMovement::LineStart),
    Key::Move(CaretMovement::DocumentStart),
    Key::Page(-300.0),
];

fn words() -> impl Strategy<Value = Words> {
    (
        prop_oneof![
            Just(String::new()),
            "[a-c ]{1,12}",
            "[a-c]{3,8}( [a-c]{3,8}){20,60}"
        ],
        prop_oneof![3 => Just(0usize), 1 => Just(1), 1 => Just(2)],
        prop::bool::weighted(0.3),
        prop::bool::weighted(0.2),
    )
        .prop_map(|(text, footnotes, endnote, text_box)| Words {
            text,
            footnotes,
            endnote,
            text_box,
        })
}

fn block() -> impl Strategy<Value = Block> {
    prop_oneof![
        3 => words().prop_map(Block::Paragraph),
        1 => prop::collection::vec([words(), words()], 1..3).prop_map(Block::Table),
    ]
}

/// The line with the note mark is followed by the next line of the text, not
/// by the note laid out after it.
#[test]
fn down_from_a_line_with_a_note_goes_to_the_next_paragraph() {
    let mut noted = plain("甲乙丙丁");
    noted.footnotes = 1;
    let mut editor = Editor::open(&[Block::Paragraph(noted), Block::Paragraph(plain("後"))], 1);
    // The surfaces are the first line, its note's two, the next and the end.
    assert!(editor.document.is_note_paragraph_surface(1));
    for key in NEXT {
        let end = matches!(
            key,
            Key::Move(CaretMovement::LineEnd | CaretMovement::ParagraphEnd)
        );
        editor.place(0, if end { 0 } else { "甲乙丙丁".len() + 1 });
        let expected = match key {
            Key::Move(CaretMovement::DocumentEnd) | Key::Page(_) => 4,
            _ if end => 0,
            _ => 3,
        };
        assert_eq!(editor.press(key, false).paragraph, expected, "{key:?}");
    }
    editor.place(3, 0);
    for key in [CaretMovement::Left, CaretMovement::Up] {
        editor.place(3, 0);
        assert_eq!(editor.press(Key::Move(key), false).paragraph, 0, "{key:?}");
    }
}

/// Notes of one kind follow one another; their area ends with the last.
#[test]
fn a_caret_in_the_notes_goes_from_note_to_note_and_no_further() {
    let mut first = plain("one");
    first.footnotes = 1;
    let mut second = plain("two");
    second.footnotes = 1;
    second.endnote = true;
    let mut editor = Editor::open(&[Block::Paragraph(first), Block::Paragraph(second)], 1);
    let notes = [1, 2, 4, 5];
    let last = *notes.last().unwrap();
    assert!(notes
        .iter()
        .all(|&index| editor.document.is_note_paragraph_surface(index)));
    for key in [CaretMovement::Down, CaretMovement::Right] {
        assert_eq!(editor.walk(1, Key::Move(key)), notes, "{key:?}");
    }
    for key in [CaretMovement::Up, CaretMovement::Left] {
        let back: Vec<_> = notes.iter().rev().copied().collect();
        assert_eq!(editor.walk(last, Key::Move(key)), back, "{key:?}");
    }
    // Selecting all of the text selects the note the caret is in.
    editor.place(2, 1);
    editor.press(Key::Move(CaretMovement::DocumentStart), false);
    assert_eq!(editor.caret(), TextPosition::new(1, 0));
    editor.press(Key::Move(CaretMovement::DocumentEnd), true);
    assert_eq!(editor.caret(), TextPosition::new(2, "more".len()));
}

/// A text box alone in a cell has a caret before it and one behind it.
#[test]
fn a_caret_stands_on_either_side_of_a_text_box_alone_in_a_cell() {
    let mut boxed = plain("");
    boxed.text_box = true;
    let mut editor = Editor::open(&[Block::Table(vec![[boxed, plain("後")]])], 1);
    let end = editor.document.rendered_paragraph_text(0).len();
    assert!(end > 0);
    for (from, key, to) in [
        (0, CaretMovement::LineStart, 0),
        (0, CaretMovement::LineEnd, end),
        (end, CaretMovement::LineStart, 0),
        (0, CaretMovement::Right, end),
        (end, CaretMovement::Left, 0),
    ] {
        editor.place(0, from);
        let caret = editor.press(Key::Move(key), false);
        assert_eq!(caret, TextPosition::new(0, to), "{key:?} from {from}");
    }
    let x = |offset| {
        let place = TextPosition::new(0, offset);
        editor.renderer.caret_metrics_at(place).expect("a caret").x
    };
    assert!(x(end) - x(0) >= 199.0, "the box is 200 px wide");
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(48))]

    /// Whatever stories lie between the lines, a key keeps the caret in its
    /// own and moves it the way the key says.
    #[test]
    fn a_caret_key_never_leaves_the_story(
        blocks in prop::collection::vec(block(), 1..6),
        columns in 1usize..3,
        starts in prop::collection::vec((any::<prop::sample::Index>(), any::<prop::sample::Index>()), 4),
        keys in prop::collection::vec((prop::sample::select(vec![true, false]), 0usize..8, prop::bool::weighted(0.3)), 12),
    ) {
        let mut editor = Editor::open(&blocks, columns);
        let count = editor.document.paragraph_count();
        for (paragraph, offset) in &starts {
            let paragraph = paragraph.index(count);
            let text = editor.document.rendered_paragraph_text(paragraph);
            let offsets: Vec<_> = text.char_indices().map(|(at, _)| at).chain([text.len()]).collect();
            editor.place(paragraph, offsets[offset.index(offsets.len())]);
            for &(forward, key, extend) in &keys {
                let key = if forward { NEXT[key] } else { PREVIOUS[key] };
                let from = editor.caret();
                let to = editor.press(key, extend);
                let same = if extend {
                    editor.document.paragraphs_share_a_story(from.paragraph, to.paragraph)
                } else {
                    editor.document.caret_moves_between(from.paragraph, to.paragraph)
                };
                prop_assert!(same, "{key:?} (extend {extend}) went {from:?} -> {to:?}");
                prop_assert!(
                    if forward { to >= from } else { to <= from },
                    "{key:?} (extend {extend}) went {from:?} -> {to:?}"
                );
            }
        }
    }

    /// The keys that step over the text go through every paragraph of the
    /// story in the document's order, from its first to its last.
    #[test]
    fn stepping_goes_through_every_paragraph_of_the_story(
        blocks in prop::collection::vec(block(), 1..6),
        columns in 1usize..3,
    ) {
        let mut editor = Editor::open(&blocks, columns);
        let count = editor.document.paragraph_count();
        let mut seen = vec![false; count];
        for first in 0..count {
            if seen[first] {
                continue;
            }
            let story: Vec<_> = (first..count)
                .filter(|&index| editor.document.caret_moves_between(first, index))
                .collect();
            for &index in &story {
                seen[index] = true;
            }
            let back: Vec<_> = story.iter().rev().copied().collect();
            for (on, off) in [
                (CaretMovement::ParagraphNext, CaretMovement::ParagraphPrevious),
                (CaretMovement::WordRight, CaretMovement::WordLeft),
            ] {
                prop_assert_eq!(&editor.walk(first, Key::Move(on)), &story);
                prop_assert_eq!(&editor.walk(back[0], Key::Move(off)), &back);
            }
            // Down and Page Down pass cells by, and still come to the end. Not
            // so in a text box in a table cell, whose lines are not registered.
            let mut places = story.iter().map(|&index| TextPosition::new(index, 0));
            if places.any(|place| editor.renderer.caret_metrics_at(place).is_none()) {
                continue;
            }
            for (on, off) in [
                (Key::Page(300.0), Key::Page(-300.0)),
                (Key::Move(CaretMovement::Down), Key::Move(CaretMovement::Up)),
            ] {
                let (forth, back) = (editor.walk(first, on), editor.walk(back[0], off));
                prop_assert_eq!(forth.last(), story.last(), "{:?}", on);
                prop_assert!(
                    editor.top_of(&story).contains(back.last().unwrap()),
                    "{:?} came to {:?}", off, back.last()
                );
            }
        }
    }
}
