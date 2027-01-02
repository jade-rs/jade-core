//! A caret is on one laid-out line: the one it is drawn on is the one the next
//! key starts from, also where the offset that ends a wrapped line starts the
//! next one.

use super::caret_story_tests::{plain, Block, Editor, Key, Words};
use super::*;
use proptest::prelude::*;

const CLAUSE: &str =
    "甲および乙は、本契約の履行に関して知り得た相手方の秘密情報を善良なる管理者の注意をもって管理する。";

const DOWN: Key = Key::Move(CaretMovement::Down);
const UP: Key = Key::Move(CaretMovement::Up);
const HOME: Key = Key::Move(CaretMovement::LineStart);
const END: Key = Key::Move(CaretMovement::LineEnd);

/// A laid-out line, where it is drawn.
#[derive(Clone, Debug, PartialEq)]
struct Line {
    paragraph: usize,
    top: f64,
    left: f64,
    right: f64,
    text_left: f64,
    text_right: f64,
    /// The offsets its text and tabs are at.
    offsets: Vec<usize>,
}

impl Editor {
    /// The lines of the story `paragraph` is of, in its order.
    fn story_lines(&self, paragraph: usize) -> Vec<Line> {
        let manager = self.renderer.selection_manager();
        (manager.paragraphs().iter().enumerate())
            .filter(|&(index, _)| self.document.caret_moves_between(paragraph, index))
            .flat_map(|(index, paragraph)| paragraph.lines.iter().map(move |line| (index, line)))
            .map(|(paragraph, line)| {
                let mut edges: Vec<_> = (line.fragments.iter())
                    .flat_map(|fragment| [fragment.x, fragment.x + fragment.width])
                    .chain((line.tab_stops.iter()).flat_map(|tab| [tab.start_x, tab.end_x]))
                    .collect();
                edges.sort_by(f64::total_cmp);
                let text_left = edges.first().copied().unwrap_or(line.start_x);
                let paragraph_layout = manager.laid_out(paragraph).expect("laid out");
                let offsets = (line.fragments.iter().map(|it| (it.start, it.end)))
                    .chain((line.tab_stops.iter()).map(|it| (it.start_offset, it.end_offset)))
                    .map(|(start, end)| paragraph_layout.document_span(start, end))
                    .flat_map(|span| [span.start, span.end])
                    .collect();
                Line {
                    paragraph,
                    offsets,
                    top: line.absolute_content_top,
                    left: line.start_x,
                    right: line.cursor_end_x.max(edges.last().copied().unwrap_or(0.0)),
                    text_left,
                    text_right: edges.last().copied().unwrap_or(text_left),
                }
            })
            .collect()
    }

    /// Where the caret is drawn.
    fn drawn(&self) -> (f64, f64) {
        let caret = self.renderer.caret_metrics().expect("a drawn caret");
        (caret.x, caret.absolute_top)
    }

    /// The line of `lines` that the caret, or the end of the selection that
    /// moves, is drawn on.
    fn line(&self, lines: &[Line]) -> usize {
        let at = self.caret();
        let caret = self.renderer.caret_metrics_at(at).expect("a drawn caret");
        let mut on: Vec<_> = (lines.iter().enumerate())
            .filter(|(_, line)| {
                line.paragraph == at.paragraph
                    && (line.top - caret.absolute_top).abs() < 0.01
                    && (line.left - 1.0..=line.right + 10.0).contains(&caret.x)
            })
            .map(|(index, _)| index)
            .collect();
        // Tabs can go on into the next column, over the lines there.
        if on.len() > 1 {
            on.retain(|&index| {
                let offsets = &lines[index].offsets;
                offsets.is_empty()
                    || offsets.iter().any(|&offset| offset <= at.offset)
                        && offsets.iter().any(|&offset| offset >= at.offset)
            });
        }
        assert_eq!(on.len(), 1, "the caret at {at:?} is on one line: {on:?}");
        on[0]
    }

    fn offsets(&self, paragraph: usize) -> Vec<usize> {
        let text = self.document.rendered_paragraph_text(paragraph);
        (text.char_indices().map(|(at, _)| at))
            .chain([text.len()])
            .collect()
    }
}

fn paragraphs(texts: &[&str]) -> Vec<Block> {
    texts
        .iter()
        .map(|text| Block::Paragraph(plain(text)))
        .collect()
}

/// Three lines and a paragraph behind them, as in the report: the caret has to
/// come to every line, at its left edge.
#[test]
fn down_and_up_along_the_left_edge_of_a_wrapped_paragraph() {
    let mut editor = Editor::open(&paragraphs(&[&CLAUSE.repeat(3), "次の段落"]), 1);
    let lines = editor.story_lines(0);
    assert!(lines.len() >= 5, "{lines:?}");
    editor.place(0, 0);
    for line in &lines[1..] {
        editor.press(DOWN, false);
        assert_eq!(editor.drawn(), (line.text_left, line.top));
    }
    assert_eq!(editor.caret(), TextPosition::new(2, 0));
    for line in lines.iter().rev().skip(1) {
        editor.press(UP, false);
        assert_eq!(editor.drawn(), (line.text_left, line.top));
    }
    assert_eq!(editor.caret(), TextPosition::new(0, 0));
}

/// End stays on the line it is pressed on; Down goes from end to end.
#[test]
fn end_draws_the_caret_at_the_end_of_its_line_and_down_keeps_to_the_ends() {
    let mut editor = Editor::open(&paragraphs(&[&CLAUSE.repeat(3), "次"]), 1);
    let lines = editor.story_lines(0);
    for extend in [false, true] {
        editor.place(0, 0);
        let wrap = editor.press(END, extend);
        assert_eq!(editor.line(&lines), 0);
        // Pressed again, it stays. The next offset on is the next line's
        // second.
        assert_eq!(editor.press(END, extend), wrap);
        assert_eq!(editor.line(&lines), 0);
        editor.press(DOWN, extend);
        assert_eq!(editor.line(&lines), 1);
        assert_eq!(
            editor.renderer.caret_metrics_at(editor.caret()).unwrap().x,
            lines[1].text_right
        );
        editor.press(UP, extend);
        assert_eq!((editor.caret(), editor.line(&lines)), (wrap, 0));
        // Home from there is this line's start, not the next one's.
        editor.press(HOME, extend);
        assert_eq!(editor.caret(), TextPosition::new(0, 0));
        // Down to the line that starts at the same offset: its start.
        editor.press(DOWN, extend);
        assert_eq!((editor.caret(), editor.line(&lines)), (wrap, 1));
        editor.press(HOME, extend);
        assert_eq!((editor.caret(), editor.line(&lines)), (wrap, 1));
        editor.press(END, extend);
        assert_eq!(editor.line(&lines), 1);
    }
}

/// Shift+Down on the last line of a story selects the rest of it; without
/// Shift the caret stays. The one line of a text box is such a last line.
#[test]
fn shift_down_on_the_last_line_selects_to_its_end() {
    let words = Words {
        text: "甲乙".into(),
        footnotes: 0,
        endnote: false,
        text_box: true,
    };
    let mut editor = Editor::open(&[Block::Paragraph(words)], 1);
    // The second paragraph of the box, then the last of the body.
    for (paragraph, text) in [(2, "two"), (3, "end")] {
        editor.place(paragraph, 1);
        assert_eq!(editor.press(DOWN, false), TextPosition::new(paragraph, 1));
        let end = TextPosition::new(paragraph, text.len());
        assert_eq!(editor.press(DOWN, true), end);
        assert_eq!(editor.press(DOWN, true), end);
    }
}

#[test]
fn left_and_right_come_to_a_wrap_at_the_start_of_the_lower_line() {
    let mut editor = Editor::open(&paragraphs(&[&CLAUSE.repeat(2)]), 1);
    let lines = editor.story_lines(0);
    editor.place(0, 0);
    let wrap = editor.press(END, false);
    let (before, after) = (wrap.offset - "甲".len(), wrap.offset + "甲".len());
    for (from, key) in [(before, CaretMovement::Right), (after, CaretMovement::Left)] {
        editor.place(0, from);
        editor.press(Key::Move(key), false);
        assert_eq!((editor.caret(), editor.line(&lines)), (wrap, 1), "{key:?}");
    }
    // From the end of the upper line both go over a character of the text.
    for (key, offset) in [(CaretMovement::Left, before), (CaretMovement::Right, after)] {
        editor.place(0, 0);
        editor.press(END, false);
        assert_eq!(editor.press(Key::Move(key), false).offset, offset);
    }
}

/// A click past the end of a wrapped line and one at the start of the next
/// give one offset and two places.
#[test]
fn a_click_puts_the_caret_on_the_line_clicked() {
    let mut editor = Editor::open(&paragraphs(&[&CLAUSE.repeat(2), "ab\ncd", "e\u{c}f"]), 1);
    let lines = editor.story_lines(0);
    for (index, line) in lines.iter().enumerate() {
        for x in [line.text_left - 5.0, line.text_right + 40.0] {
            let place = (editor.renderer)
                .caret_at_point(x, line.top + 3.0)
                .expect("a place");
            editor.place(place.position.paragraph, place.position.offset);
            editor.renderer.set_caret_affinity(place.affinity);
            assert_eq!(editor.line(&lines), index, "at {x} of {line:?}");
        }
    }
}

/// The place at a line's end is where the caret was put, not a state of the
/// editor: any other way there leads to the start of the line below.
#[test]
fn the_end_of_a_line_is_forgotten_with_the_caret() {
    let mut editor = Editor::open(&paragraphs(&[&CLAUSE.repeat(2)]), 1);
    let lines = editor.story_lines(0);
    editor.place(0, 0);
    let wrap = editor.press(END, false);
    assert_eq!(editor.line(&lines), 0);
    editor.place(0, 3);
    editor.place(wrap.paragraph, wrap.offset);
    assert_eq!(editor.line(&lines), 1);
}

/// In vertical text a line is a column. Up and Down go along it, Left and
/// Right from column to column, and what they keep is the height.
#[test]
fn the_arrows_go_where_they_point_in_vertical_text() {
    let mut editor = Editor::open_directed(&paragraphs(&[&CLAUSE.repeat(3), "次の段落"]), 1, true);
    let column = |editor: &Editor| editor.drawn().0;
    editor.place(0, 0);
    let first = column(&editor);
    for offset in [3, 6, 9] {
        assert_eq!(editor.press(DOWN, false).offset, offset);
    }
    let (_, height) = editor.drawn();
    let mut columns = vec![first];
    loop {
        let from = column(&editor);
        editor.press(Key::Move(CaretMovement::Left), false);
        if column(&editor) == from {
            break;
        }
        assert!(column(&editor) < from);
        assert_eq!(editor.drawn().1, height);
        columns.push(column(&editor));
    }
    assert!(columns.len() >= 4, "{columns:?}");
    for from in columns.iter().rev().skip(1) {
        editor.press(Key::Move(CaretMovement::Right), false);
        assert_eq!((column(&editor), editor.drawn().1), (*from, height));
    }
    // End and Home are those of the column, also where the next one goes on.
    let top = {
        editor.press(HOME, false);
        assert_eq!(editor.caret(), TextPosition::new(0, 0));
        editor.drawn().1
    };
    let wrap = editor.press(END, false);
    assert_eq!(column(&editor), columns[0]);
    assert!(editor.drawn().1 > height);
    editor.press(Key::Move(CaretMovement::Left), false);
    editor.press(HOME, false);
    assert_eq!(editor.caret(), wrap);
    assert_eq!(editor.drawn(), (columns[1], top));
}

/// Down from a table's last row leaves the table, and a table is entered by
/// the cell the caret is above or below.
#[test]
fn up_and_down_go_through_a_table_in_one_column() {
    let cell = |text: &str| plain(text);
    let long = CLAUSE.repeat(2);
    let rows = vec![[cell(&long), cell("b")], [cell("c"), cell(&long)]];
    let mut editor = Editor::open(
        &[
            Block::Paragraph(plain(CLAUSE)),
            Block::Table(rows),
            Block::Paragraph(plain(CLAUSE)),
        ],
        1,
    );
    // The surfaces are the paragraph, the cells row by row, the paragraph
    // behind the table and the end.
    for (offset, cells) in [(0, [1, 3]), (90, [2, 4])] {
        editor.place(0, offset);
        let mut through = Vec::new();
        while editor.caret().paragraph < 5 {
            let to = editor.press(DOWN, false).paragraph;
            if through.last() != Some(&to) {
                through.push(to);
            }
        }
        assert_eq!(through, [cells[0], cells[1], 5]);
        let mut back = Vec::new();
        while editor.caret().paragraph > 0 {
            let to = editor.press(UP, false).paragraph;
            if back.last() != Some(&to) {
                back.push(to);
            }
        }
        assert_eq!(back, [cells[1], cells[0], 0]);
    }
}

/// Text before a break inside a paragraph stays before it, also where the last
/// word is moved to a line of its own: Down comes to the line behind the break
/// from the one that holds it.
#[test]
fn text_stays_before_the_break_that_follows_it() {
    for brk in ["\u{c}", "\n"] {
        for count in 1..140 {
            let before: String = "aaa bbabbaa aa ".chars().cycle().take(count).collect();
            let text = format!("{before}{brk}after");
            let mut editor = Editor::open(&paragraphs(&[&text]), 1);
            let lines = editor.story_lines(0);
            let behind = lines.len() - 2;
            editor.place(0, before.len() + 1);
            assert_eq!(editor.line(&lines), behind, "{count}");
            editor.place(0, before.len());
            assert_eq!(editor.line(&lines), behind - 1, "{count}");
            editor.place(0, 0);
            for line in 1..lines.len() {
                editor.press(DOWN, false);
                assert_eq!(editor.line(&lines), line, "{count}");
            }
        }
    }
}

/// Text that wraps, of characters, words, tabs and the breaks inside a
/// paragraph.
fn text() -> impl Strategy<Value = String> {
    let piece = prop_oneof![
        3 => (1usize..60).prop_map(|count| CLAUSE.chars().cycle().take(count).collect()),
        3 => "[a-c]{1,9}( [a-c]{1,9}){0,30} ?",
        1 => "\t{1,18}",
        1 => Just("\n".to_string()),
        1 => Just("\u{c}".to_string()),
        1 => Just("\u{e}".to_string()),
    ];
    prop::collection::vec(piece, 0..5).prop_map(|pieces| pieces.concat())
}

fn noted_paragraph() -> impl Strategy<Value = Block> {
    (text(), 0usize..2, any::<bool>()).prop_map(|(text, footnotes, endnote)| {
        let mut words = plain(&text);
        (words.footnotes, words.endnote) = (footnotes, endnote);
        Block::Paragraph(words)
    })
}

fn table() -> impl Strategy<Value = Block> {
    let text = prop_oneof![
        Just(String::new()),
        "[a-c]{1,8}( [a-c]{1,8}){0,20}",
        Just(CLAUSE.into())
    ];
    let cell = text.prop_map(|text: String| plain(&text));
    let rows = prop::collection::vec([cell.clone(), cell], 1..4);
    (rows, any::<bool>()).prop_map(|(rows, vertical)| {
        if vertical {
            Block::VerticalTable(rows)
        } else {
            Block::Table(rows)
        }
    })
}

type Start = (prop::sample::Index, prop::sample::Index);

fn start(editor: &mut Editor, (paragraph, offset): Start) {
    let paragraph = paragraph.index(editor.document.paragraph_count());
    let offsets = editor.offsets(paragraph);
    editor.place(paragraph, offsets[offset.index(offsets.len())]);
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(64))]

    /// From any place Down goes on by one line at a time to the story's last,
    /// Up by one at a time to its first, with and without Shift.
    #[test]
    fn up_and_down_go_by_one_line_to_the_ends_of_the_story(
        blocks in prop::collection::vec(noted_paragraph(), 1..5),
        columns in 1usize..3,
        starts in prop::collection::vec(any::<Start>(), 3),
        prepare in prop::sample::select(vec![None, Some(HOME), Some(END)]),
        extend in any::<bool>(),
    ) {
        let mut editor = Editor::open(&blocks, columns);
        for place in starts {
            start(&mut editor, place);
            if let Some(key) = prepare {
                let lines = editor.story_lines(editor.caret().paragraph);
                let line = editor.line(&lines);
                editor.press(key, extend);
                prop_assert_eq!(editor.line(&lines), line, "{:?}", key);
            }
            let first = editor.caret().paragraph;
            let mut lines = editor.story_lines(first);
            if extend {
                // A selection is of one note.
                lines.retain(|line| editor.document.paragraphs_share_a_story(first, line.paragraph));
            }
            let mut at = editor.line(&lines);
            while at + 1 < lines.len() {
                editor.press(DOWN, extend);
                prop_assert_eq!(editor.line(&lines), at + 1);
                at += 1;
            }
            editor.press(DOWN, extend);
            prop_assert_eq!(editor.line(&lines), at, "past the last line");
            while at > 0 {
                editor.press(UP, extend);
                prop_assert_eq!(editor.line(&lines), at - 1);
                at -= 1;
            }
            editor.press(UP, extend);
            prop_assert_eq!(editor.line(&lines), 0, "past the first line");
        }
    }

    /// Whatever put the caret somewhere, the next key starts from the line it
    /// is drawn on: Home and End keep to it, and from any place, in a table or
    /// not, the arrows come to both ends of the body.
    #[test]
    fn the_next_key_starts_from_the_line_the_caret_is_drawn_on(
        blocks in prop::collection::vec(prop_oneof![2 => noted_paragraph(), 1 => table()], 1..5),
        vertical in any::<bool>(),
        place in any::<Start>(),
        keys in prop::collection::vec(prop::sample::select(vec![
            DOWN, UP, HOME, END,
            Key::Move(CaretMovement::Left), Key::Move(CaretMovement::Right),
            Key::Move(CaretMovement::WordLeft), Key::Move(CaretMovement::WordRight),
            Key::Page(200.0), Key::Page(-200.0),
        ]), 1..12),
    ) {
        let mut editor = Editor::open_directed(&blocks, 1, vertical);
        start(&mut editor, place);
        for key in keys {
            editor.press(key, false);
            // Along a line of vertical text the caret keeps its x.
            let is_vertical = |editor: &Editor| {
                let caret = editor.caret();
                let lines = &editor.renderer.selection_manager().paragraphs()[caret.paragraph].lines;
                lines.iter().any(|line| line.vertical)
            };
            let line = editor.drawn();
            let before = (editor.caret(), editor.renderer.caret_affinity());
            for edge in [END, HOME] {
                editor.press(edge, false);
                if !is_vertical(&editor) {
                    prop_assert_eq!(editor.drawn().1, line.1, "{:?} after {:?}", edge, key);
                }
                prop_assert_eq!(editor.caret().paragraph, before.0.paragraph);
            }
            editor.place(before.0.paragraph, before.0.offset);
            editor.renderer.set_caret_affinity(before.1);
        }
        let story: Vec<_> = (0..editor.document.paragraph_count())
            .filter(|&index| editor.document.caret_moves_between(editor.caret().paragraph, index))
            .collect();
        let ends = [(UP, editor.top_of(&story)), (DOWN, story[story.len() - 1..].to_vec())];
        for (key, end) in ends {
            let mut steps = 0;
            loop {
                let from = (editor.caret(), editor.renderer.caret_affinity());
                editor.press(key, false);
                if from == (editor.caret(), editor.renderer.caret_affinity()) {
                    break;
                }
                steps += 1;
                prop_assert!(steps < 4000, "{:?} goes round at {:?}", key, from);
            }
            prop_assert!(end.contains(&editor.caret().paragraph), "{:?} came to {:?}", key, editor.caret());
        }
    }
}
