//! Editing a paragraph while the view hides part of it.
//!
//! No Markup (the final view) leaves tracked deletions out of the layout and
//! Original leaves insertions out. The caret, a click and a selection are
//! made on what is shown, and an edit has to land on the same characters it
//! would with everything shown. Each test makes one edit twice, with the text
//! hidden and in All Markup at the corresponding place, and compares the
//! documents.

mod common;

use common::{open_bytes, with_document, with_part};
use jade_docx_editor::commands::hyperlink::InsertHyperlinkCommand;
use jade_docx_headless_api::HeadlessCommand;
use jade_docx_layout::selection::{CaretMovement, HiddenEdge, SelectionRange, TextPosition};
use jade_docx_native_render::NativeDocument;
use jade_docx_reader::document::RevisionKind;
use proptest::prelude::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum View {
    All,
    Final,
    Original,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Plain,
    Deleted,
    Inserted,
}
use Kind::{Deleted, Inserted, Plain};

impl View {
    fn hides(self, kind: Kind) -> bool {
        matches!(
            (self, kind),
            (View::Final, Deleted) | (View::Original, Inserted)
        )
    }
}

type Piece = (&'static str, Kind);

/// A paragraph: its text, and the kind of change its mark is part of.
#[derive(Clone, Debug)]
struct Para {
    pieces: Vec<Piece>,
    mark: Kind,
}

fn para(pieces: &[Piece]) -> Para {
    Para {
        pieces: pieces.to_vec(),
        mark: Plain,
    }
}

fn paragraph_xml(paragraph: &Para, id: &mut u32) -> String {
    let mut attrs = || {
        *id += 1;
        format!(r#"w:id="{id}" w:author="A" w:date="2026-01-01T00:00:00Z""#)
    };
    let mut xml = String::from("<w:p>");
    match paragraph.mark {
        Plain => {}
        Deleted => xml.push_str(&format!(
            "<w:pPr><w:rPr><w:del {}/></w:rPr></w:pPr>",
            attrs()
        )),
        Inserted => xml.push_str(&format!(
            "<w:pPr><w:rPr><w:ins {}/></w:rPr></w:pPr>",
            attrs()
        )),
    }
    for (text, kind) in &paragraph.pieces {
        let tag = if *kind == Deleted { "delText" } else { "t" };
        let run = format!(r#"<w:r><w:{tag} xml:space="preserve">{text}</w:{tag}></w:r>"#);
        xml.push_str(&match kind {
            Plain => run,
            Deleted => format!("<w:del {}>{run}</w:del>", attrs()),
            Inserted => format!("<w:ins {}>{run}</w:ins>", attrs()),
        });
    }
    xml.push_str("</w:p>");
    xml
}

fn body_xml(paragraphs: &[Para]) -> String {
    let mut id = 100;
    paragraphs
        .iter()
        .map(|paragraph| paragraph_xml(paragraph, &mut id))
        .collect()
}

/// A package whose body is `body`.
fn package(body: &str) -> Vec<u8> {
    package_like("review-kinds", body)
}

fn package_like(fixture: &str, body: &str) -> Vec<u8> {
    let path = common::repo_path(&format!("public/fixtures/{fixture}.docx"));
    let source = std::fs::read(path).unwrap();
    with_document(&source, |xml| {
        let start = xml.find("<w:body>").unwrap() + "<w:body>".len();
        let end = xml.rfind("<w:sectPr").unwrap();
        format!("{}{body}{}", &xml[..start], &xml[end..])
    })
}

/// The keys a person presses, on a document in one view.
struct Editor(NativeDocument, usize);

impl Editor {
    fn open(body: &str, view: View, recording: bool) -> Self {
        Self::open_package(&package(body), view, recording)
    }

    fn open_package(package: &[u8], view: View, recording: bool) -> Self {
        let mut document = open_bytes(package);
        document.ensure_roundtrip_xml().unwrap();
        if recording {
            document.set_change_tracking(true, "B").unwrap();
        }
        document
            .set_revision_display(
                view == View::All,
                view == View::Original,
                Default::default(),
            )
            .unwrap();
        document.repaint_all().unwrap();
        let opened = document.history_len();
        Self(document, opened)
    }

    fn selection(&self) -> SelectionRange {
        self.0.selection_range().unwrap_or_default()
    }

    fn at(&mut self, position: TextPosition) {
        self.0
            .set_selection_range(Some(SelectionRange::collapsed(position)));
    }

    fn press(&mut self, movement: CaretMovement, extend: bool) {
        let mut manager = self.0.renderer().selection_manager().clone();
        let (range, _) = manager.navigate(Some(self.selection()), movement, extend, None);
        self.0.set_selection_range(Some(range));
    }

    fn apply(&mut self, command: HeadlessCommand, keep: bool) {
        self.0.apply_command(command, keep).unwrap();
    }

    fn type_text(&mut self, text: &str) {
        let (start, end) = self.selection().normalized();
        if start.paragraph == end.paragraph {
            // The incremental path typing takes.
            self.0
                .replace_range(start.paragraph, start.offset, end.offset, text, usize::MAX)
                .unwrap();
        } else {
            self.apply(
                HeadlessCommand::ReplaceRange {
                    start_paragraph: start.paragraph,
                    start_offset: start.offset,
                    end_paragraph: end.paragraph,
                    end_offset: end.offset,
                    text: text.into(),
                },
                false,
            );
        }
    }

    /// An IME: each reading replaces the one before, then the text commits.
    fn compose(&mut self, readings: &[&str]) {
        let base = self.selection();
        for (index, reading) in readings.iter().enumerate() {
            if index > 0 {
                self.0.undo().unwrap();
                self.0.set_selection_range(Some(base));
            }
            self.type_text(reading);
        }
    }

    fn delete(&mut self, backwards: bool) {
        let range = self.selection();
        if range.is_collapsed() {
            let at = range.focus;
            self.0
                .delete_text(at.paragraph, at.offset, backwards, 1, usize::MAX)
                .unwrap();
        } else {
            self.type_text("");
        }
    }

    fn delete_word(&mut self, backwards: bool) {
        self.press(
            if backwards {
                CaretMovement::WordLeft
            } else {
                CaretMovement::WordRight
            },
            true,
        );
        self.delete(backwards);
    }

    /// Over a selection, Enter deletes it first.
    fn enter(&mut self) {
        if !self.selection().is_collapsed() {
            self.delete(true);
        }
        let at = self.selection().focus;
        self.0
            .insert_paragraph_break(at.paragraph, at.offset)
            .unwrap();
    }

    fn bold(&mut self) {
        let (start, end) = self.selection().normalized();
        self.apply(
            HeadlessCommand::ApplyBold {
                start_paragraph: start.paragraph,
                start_offset: start.offset,
                end_paragraph: end.paragraph,
                end_offset: end.offset,
                enabled: true,
            },
            true,
        );
    }

    fn comment(&mut self) {
        let (start, end) = self.selection().normalized();
        self.apply(
            HeadlessCommand::AddComment {
                start_paragraph: start.paragraph,
                start_offset: Some(start.offset),
                end_paragraph: end.paragraph,
                end_offset: Some(end.offset),
                text: "note".into(),
                author: Some("B".into()),
                initials: None,
                date: Some("2026-01-01T00:00:00Z".into()),
            },
            true,
        );
    }

    fn link(&mut self) {
        let range = self.selection();
        self.0
            .execute_command(
                Box::new(InsertHyperlinkCommand::new(
                    range,
                    None,
                    "https://example.com/".into(),
                    None,
                )),
                true,
            )
            .unwrap();
    }

    /// Takes back everything since the document was opened.
    fn undo_all(&mut self) {
        while self.0.history_len() > self.1 {
            self.0.undo().unwrap();
        }
    }

    /// Redoes up to `steps` edits: an edit that changed nothing left the
    /// redo steps of the one before.
    fn redo_to(&mut self, steps: usize) {
        while self.0.history_len() < steps {
            self.0.redo().unwrap();
        }
    }

    /// The document as `甲[-消-][+足+]*太*_link_{comment}¶`, one line a
    /// paragraph.
    fn state(&self) -> String {
        state(&self.0)
    }
}

fn state(document: &NativeDocument) -> String {
    let model = document.word_document();
    let mut out = String::new();
    for index in 0..model.paragraph_count() {
        let Some(paragraph) = model.paragraph(index) else {
            continue;
        };
        let mut offset = 0;
        let mut open = String::new();
        for run in &paragraph.runs {
            let tag = |kind: &RevisionKind| match kind {
                RevisionKind::Deleted => "-",
                RevisionKind::Inserted => "+",
                _ => "~",
            };
            for (at, ch) in run.text.char_indices() {
                let at = offset + at;
                let mut mark = String::new();
                if let Some(revision) = &run.revision {
                    mark.push_str(tag(&revision.kind));
                    if revision.insertion.is_some() {
                        mark.push('+');
                    }
                    mark.push_str(revision.author.as_deref().unwrap_or(""));
                }
                if run.properties.as_ref().and_then(|p| p.bold) == Some(true) {
                    mark.push('*');
                }
                if run.hyperlink.is_some() {
                    mark.push('_');
                }
                if paragraph
                    .comment_ranges
                    .iter()
                    .any(|range| range.start <= at && at < range.end)
                {
                    mark.push('c');
                }
                if mark != open {
                    if !open.is_empty() {
                        out.push(']');
                    }
                    if !mark.is_empty() {
                        out.push('[');
                        out.push_str(&mark);
                        out.push(' ');
                    }
                    open = mark;
                }
                out.push(ch);
            }
            offset += run.text.len();
        }
        if !open.is_empty() {
            out.push(']');
        }
        let mark = paragraph
            .properties
            .as_ref()
            .and_then(|properties| properties.mark_revision.as_ref());
        out.push_str(match mark.map(|mark| &mark.kind) {
            None => "¶\n",
            Some(RevisionKind::Deleted) => "¶-\n",
            Some(_) => "¶+\n",
        });
    }
    out
}

/// The end of what the layout registered for each paragraph is the end the
/// document counts for it.
fn assert_layout_accounts_for_hidden_text(editor: &Editor, context: &str) {
    let model = editor.0.word_document();
    let manager = editor.0.renderer().selection_manager();
    for index in 0..model.paragraph_count() {
        let Some(layout) = manager.laid_out(index).filter(|p| !p.lines.is_empty()) else {
            continue;
        };
        assert_eq!(
            layout.document_offset(layout.text.end(), HiddenEdge::After),
            model.rendered_paragraph_len(index),
            "{context}: paragraph {index} {:?}",
            layout.text
        );
    }
}

/// The caret positions one paragraph has in `view`, in order: the document
/// offsets before and after the text hidden at each.
fn carets(pieces: &[Piece], view: View) -> Vec<(usize, usize)> {
    use unicode_segmentation::UnicodeSegmentation;
    let mut carets = vec![(0, 0)];
    let mut offset = 0;
    for (text, kind) in pieces {
        if view.hides(*kind) {
            offset += text.len();
            carets.last_mut().unwrap().1 = offset;
        } else {
            for grapheme in text.graphemes(true) {
                offset += grapheme.len();
                carets.push((offset, offset));
            }
        }
    }
    carets
}

const EDITS: [&str; 13] = [
    "type",
    "compose",
    "backspace",
    "delete",
    "word backspace",
    "word delete",
    "enter",
    "paste",
    "type twice",
    "backspace, type",
    "delete, type",
    "backspace twice",
    "delete twice",
];

fn edit(editor: &mut Editor, name: &str) {
    match name {
        "type" => editor.type_text("X"),
        "compose" => editor.compose(&["に", "にほ", "日本"]),
        "backspace" => editor.delete(true),
        "delete" => editor.delete(false),
        "word backspace" => editor.delete_word(true),
        "word delete" => editor.delete_word(false),
        "enter" => editor.enter(),
        "paste" => editor.type_text("貼付𠮷"),
        "type twice" => {
            editor.type_text("X");
            editor.type_text("Y");
        }
        "backspace, type" => {
            editor.delete(true);
            editor.type_text("X");
        }
        "delete, type" => {
            editor.delete(false);
            editor.type_text("X");
        }
        "backspace twice" => {
            editor.delete(true);
            editor.delete(true);
        }
        "delete twice" => {
            editor.delete(false);
            editor.delete(false);
        }
        _ => unreachable!(),
    }
}

/// The edit the hidden view has to match: the same keys in All Markup, with
/// each Backspace and Delete at the edge of the hidden text it acts from.
fn edit_as_shown(editor: &mut Editor, view: View, caret: usize, name: &str) {
    // Past text the view hides, All Markup's own Backspace would take that
    // text; the caret is put on its far side instead, by the pieces.
    let step = |editor: &mut Editor, backwards: bool| {
        let origin = far_side(editor, view, backwards);
        editor.at(origin);
        editor.delete(backwards);
    };
    editor.at(TextPosition::new(0, caret));
    match name {
        "backspace" => step(editor, true),
        "delete" => step(editor, false),
        "backspace, type" => {
            step(editor, true);
            editor.type_text("X");
        }
        "delete, type" => {
            step(editor, false);
            editor.type_text("X");
        }
        "backspace twice" => {
            step(editor, true);
            step(editor, true);
        }
        "delete twice" => {
            step(editor, false);
            step(editor, false);
        }
        _ => edit(editor, name),
    }
}

/// The caret moved over the runs `view` would hide next to it.
fn far_side(editor: &Editor, view: View, backwards: bool) -> TextPosition {
    let at = editor.selection().focus;
    let paragraph = editor.0.word_document().paragraph(at.paragraph).unwrap();
    let mut offset = at.offset;
    let mut ends = Vec::new();
    let mut end = 0;
    for run in &paragraph.runs {
        let start = end;
        end += run.text.len();
        let hidden = run.revision.as_ref().is_some_and(|mark| {
            view.hides(match mark.kind {
                RevisionKind::Deleted => Deleted,
                _ => Inserted,
            })
        });
        if hidden && end > start {
            ends.push((start, end));
        }
    }
    if backwards {
        for &(start, end) in ends.iter().rev() {
            if start < offset && offset <= end {
                offset = start;
            }
        }
    } else {
        for &(start, end) in &ends {
            if start <= offset && offset < end {
                offset = end;
            }
        }
    }
    TextPosition::new(at.paragraph, offset)
}

/// `pieces` in the document the edits of one in `view` are compared with, in
/// All Markup. An insertion Original hides stays through every edit across
/// it, where All Markup would delete it, so the reference goes without.
fn reference(pieces: &[Piece], view: View) -> Vec<Piece> {
    let kept = |piece: &&Piece| view != View::Original || !view.hides(piece.1);
    pieces.iter().filter(kept).copied().collect()
}

/// What `editor` holds beside the insertions `view` hides, and its selection
/// counted without them. Those insertions are the ones of `pieces`, whole.
fn beside_hidden(editor: &Editor, view: View, pieces: &[Piece]) -> (String, [TextPosition; 2]) {
    let state = editor.state();
    let range = editor.selection();
    if view != View::Original {
        return (state, [range.anchor, range.focus]);
    }
    let mut spans: Vec<(&str, String)> = Vec::new();
    let mut hidden = String::new();
    let mut rest = state.as_str();
    while !rest.is_empty() {
        let (mark, text) = if let Some(marked) = rest.strip_prefix('[') {
            let (span, after) = marked.split_once(']').unwrap();
            rest = after;
            span.split_once(' ').unwrap()
        } else {
            let (plain, after) = rest.split_at(rest.find('[').unwrap_or(rest.len()));
            rest = after;
            ("", plain)
        };
        if mark.starts_with("+A") {
            hidden.push_str(text);
        } else if let Some(last) = spans.last_mut().filter(|last| last.0 == mark) {
            last.1.push_str(text);
        } else {
            spans.push((mark, text.to_string()));
        }
    }
    let inserted = pieces.iter().filter(|piece| view.hides(piece.1));
    let inserted: String = inserted.map(|piece| piece.0).collect();
    assert_eq!(hidden, inserted, "the hidden insertions of {state}");
    let shown = spans.iter().map(|(mark, text)| match *mark {
        "" => text.clone(),
        mark => format!("[{mark} {text}]"),
    });
    let without = |at: TextPosition| {
        let paragraph = editor.0.word_document().paragraph(at.paragraph).unwrap();
        let mut start = 0;
        let mut before = 0;
        for run in &paragraph.runs {
            let inside = at.offset.saturating_sub(start).min(run.text.len());
            let kept = run.revision.as_ref().is_some_and(|mark| {
                mark.kind == RevisionKind::Inserted && mark.author.as_deref() == Some("A")
            });
            if kept {
                before += inside;
            }
            start += run.text.len();
        }
        TextPosition::new(at.paragraph, at.offset - before)
    };
    (
        shown.collect(),
        [without(range.anchor), without(range.focus)],
    )
}

/// Every edit at every caret of `pieces`, hidden against shown.
fn check_edits(pieces: &[Piece], view: View, recording: bool, edits: &[&str]) {
    let body = body_xml(&[para(pieces), para(&[("次の段落", Plain)])]);
    let compared = reference(pieces, view);
    let plain = body_xml(&[para(&compared), para(&[("次の段落", Plain)])]);
    let mut hidden = Editor::open(&body, view, recording);
    let mut shown = Editor::open(&plain, View::All, recording);
    let before = hidden.state();
    let there = carets(&compared, view);
    for (steps, &(_, caret)) in carets(pieces, view).iter().enumerate() {
        for name in edits {
            // Word movement stops where the shown words end, which hidden
            // text between two words changes; it has its own test.
            if name.starts_with("word") && view != View::All {
                continue;
            }
            let context =
                format!("{pieces:?} in {view:?}, recording {recording}, caret {steps}: {name}");
            hidden.at(TextPosition::default());
            hidden.press(CaretMovement::ParagraphStart, false);
            for _ in 0..steps {
                hidden.press(CaretMovement::Right, false);
            }
            assert_eq!(
                hidden.selection(),
                SelectionRange::collapsed(TextPosition::new(0, caret)),
                "{context}: caret"
            );
            assert_layout_accounts_for_hidden_text(&hidden, &context);
            edit(&mut hidden, name);
            edit_as_shown(&mut shown, view, there[steps].1, name);
            let (state, selection) = beside_hidden(&hidden, view, pieces);
            assert_eq!(state, shown.state(), "{context}");
            let range = shown.selection();
            assert_eq!(selection, [range.anchor, range.focus], "{context}: caret");
            assert_layout_accounts_for_hidden_text(&hidden, &context);
            let after = hidden.state();
            let steps = hidden.0.history_len();
            hidden.undo_all();
            assert_eq!(hidden.state(), before, "{context}: undo");
            hidden.redo_to(steps);
            assert_eq!(hidden.state(), after, "{context}: redo");
            hidden.undo_all();
            shown.undo_all();
        }
    }
}

const EXAMPLES: [&[Piece]; 8] = [
    &[("甲乙", Plain), ("消去", Deleted), ("丙丁戊", Plain)],
    &[("消去", Deleted), ("甲乙", Plain)],
    &[("甲乙", Plain), ("消去", Deleted)],
    &[
        ("甲", Plain),
        ("消", Deleted),
        ("乙", Plain),
        ("去る", Deleted),
        ("足した", Inserted),
        ("丙", Plain),
    ],
    &[("足した", Inserted), ("甲乙", Plain), ("末", Inserted)],
    &[("消去", Deleted), ("足した", Inserted)],
    &[
        ("a 𠮷e\u{301}", Plain),
        ("🇯🇵o\u{308}", Deleted),
        ("葛\u{e0100}b", Plain),
        ("👨‍👩‍👧", Inserted),
        ("c", Plain),
    ],
    &[("消去", Deleted)],
];

#[test]
fn an_edit_beside_hidden_text_is_the_edit_with_the_text_shown() {
    for pieces in EXAMPLES {
        for view in [View::All, View::Final, View::Original] {
            for recording in [false, true] {
                check_edits(pieces, view, recording, &EDITS);
            }
        }
    }
}

/// The reported steps, spelled out.
#[test]
fn typing_after_a_hidden_deletion_lands_where_the_caret_is() {
    let body = body_xml(&[para(EXAMPLES[0])]);
    let open = || {
        let mut editor = Editor::open(&body, View::Final, false);
        editor.at(TextPosition::default());
        editor.press(CaretMovement::LineEnd, false);
        editor
    };
    let mut editor = open();
    editor.type_text("X");
    assert_eq!(editor.state(), "甲乙[-A 消去]丙丁戊X¶\n");

    let mut editor = open();
    editor.press(CaretMovement::Left, false);
    editor.type_text("X");
    assert_eq!(editor.state(), "甲乙[-A 消去]丙丁X戊¶\n");

    let mut editor = open();
    editor.delete(true);
    assert_eq!(editor.state(), "甲乙[-A 消去]丙丁¶\n");

    let mut editor = open();
    editor.press(CaretMovement::Left, true);
    editor.type_text("X");
    assert_eq!(editor.state(), "甲乙[-A 消去]丙丁X¶\n");

    // Beside the deletion: typed text goes after it, Backspace takes the
    // character shown before the caret, and the deletion stays.
    let mut editor = open();
    for _ in 0..3 {
        editor.press(CaretMovement::Left, false);
    }
    editor.type_text("X");
    assert_eq!(editor.state(), "甲乙[-A 消去]X丙丁戊¶\n");
    editor.delete(true);
    editor.delete(true);
    assert_eq!(editor.state(), "甲[-A 消去]丙丁戊¶\n");
}

fn check_selections(pieces: &[Piece], view: View, recording: bool) {
    let body = body_xml(&[para(pieces)]);
    let carets = carets(pieces, view);
    let compared = reference(pieces, view);
    let there = self::carets(&compared, view);
    let mut hidden = Editor::open(&body, view, recording);
    let mut shown_as = Editor::open(&body_xml(&[para(&compared)]), View::All, recording);
    for from in 0..carets.len() {
        for to in from + 1..carets.len() {
            for backwards in [false, true] {
                for name in ["replace", "delete", "bold", "comment", "link"] {
                    let context = format!(
                        "{pieces:?} in {view:?}, recording {recording}, {from}..{to} \
                         backwards {backwards}: {name}"
                    );
                    hidden.at(TextPosition::default());
                    hidden.press(CaretMovement::ParagraphStart, false);
                    let start = if backwards { to } else { from };
                    for _ in 0..start {
                        hidden.press(CaretMovement::Right, false);
                    }
                    for _ in from..to {
                        let key = if backwards {
                            CaretMovement::Left
                        } else {
                            CaretMovement::Right
                        };
                        hidden.press(key, true);
                    }
                    // What the selection covers starts after the text hidden
                    // at its start and ends before that at its end.
                    let want = (carets[from].1, carets[to].0);
                    let (a, b) = hidden.selection().normalized();
                    assert_eq!((a.offset, b.offset), want, "{context}: selection");
                    let shown: String = {
                        let mut offset = 0;
                        pieces
                            .iter()
                            .flat_map(|(text, kind)| {
                                let start = offset;
                                offset += text.len();
                                text.char_indices()
                                    .map(move |(at, ch)| (start + at, ch, *kind))
                            })
                            .filter(|&(at, _, kind)| {
                                !view.hides(kind) && at >= want.0 && at < want.1
                            })
                            .map(|(_, ch, _)| ch)
                            .collect()
                    };
                    assert_eq!(
                        hidden.0.selected_text().as_deref(),
                        Some(shown.as_str()),
                        "{context}: copied text"
                    );
                    shown_as.0.set_selection_range(Some(SelectionRange::new(
                        TextPosition::new(0, there[from].1),
                        TextPosition::new(0, there[to].0),
                    )));
                    for editor in [&mut hidden, &mut shown_as] {
                        match name {
                            "replace" => editor.type_text("置換"),
                            "delete" => editor.delete(true),
                            "bold" => editor.bold(),
                            "comment" => editor.comment(),
                            _ => editor.link(),
                        }
                    }
                    if name == "link" && recording && view == View::Original {
                        // A link is recorded as the text struck and put in
                        // again, the hidden insertions among it with their
                        // authors: what All Markup records.
                        let mut all = Editor::open(&body, View::All, true);
                        all.0.set_selection_range(Some(SelectionRange::new(
                            TextPosition::new(0, want.0),
                            TextPosition::new(0, want.1),
                        )));
                        all.link();
                        assert_eq!(hidden.state(), all.state(), "{context}");
                    } else {
                        let (state, _) = beside_hidden(&hidden, view, pieces);
                        assert_eq!(state, shown_as.state(), "{context}");
                    }
                    hidden.undo_all();
                    shown_as.undo_all();
                }
            }
        }
    }
}

#[test]
fn a_selection_covers_what_it_shows_and_no_hidden_text_at_its_edges() {
    for pieces in [EXAMPLES[0], EXAMPLES[3], EXAMPLES[6]] {
        for view in [View::All, View::Final, View::Original] {
            for recording in [false, true] {
                check_selections(pieces, view, recording);
            }
        }
    }
}

#[test]
fn deleting_a_word_beside_hidden_text_deletes_the_shown_word() {
    let pieces: &[Piece] = &[
        ("one ", Plain),
        ("gone ", Deleted),
        ("two ", Plain),
        ("three", Inserted),
        (" four", Plain),
    ];
    let body = body_xml(&[para(pieces)]);
    for (view, end, deleted) in [
        (View::Final, "one [-A gone ]two [+A three]¶\n", " four"),
        (View::Original, "one [-A gone ]two [+A three] ¶\n", "four"),
    ] {
        let mut editor = Editor::open(&body, view, false);
        editor.at(TextPosition::default());
        editor.press(CaretMovement::ParagraphEnd, false);
        editor.delete_word(true);
        let state = editor.state();
        assert!(
            state == end || state == "one [-A gone ]two [+A three] ¶\n",
            "{view:?} {deleted}: {state}"
        );
    }
    // Delete the word after the hidden deletion; the deletion stays.
    let mut editor = Editor::open(&body, View::Final, false);
    editor.at(TextPosition::default());
    editor.press(CaretMovement::ParagraphStart, false);
    editor.press(CaretMovement::WordRight, false);
    editor.delete_word(false);
    assert_eq!(editor.state(), "one [-A gone ][+A three] four¶\n");
    // And the word before it.
    let mut editor = Editor::open(&body, View::Final, false);
    editor.at(TextPosition::new(0, "one gone ".len()));
    editor.delete_word(true);
    assert_eq!(editor.state(), "[-A gone ]two [+A three] four¶\n");
}

/// A click beside each character puts the caret in the document where the
/// character is, and the caret is drawn where the click was.
#[test]
fn a_click_lands_on_the_character_it_shows() {
    for pieces in EXAMPLES {
        for view in [View::All, View::Final, View::Original] {
            let body = body_xml(&[para(pieces)]);
            let mut editor = Editor::open(&body, view, false);
            let mut last_x = f64::MIN;
            for (before, after) in carets(pieces, view) {
                let context = format!("{pieces:?} in {view:?} at {after}");
                let rect = editor.0.position_rect(0, after).unwrap();
                let same = editor.0.position_rect(0, before).unwrap();
                assert_eq!(rect.x, same.x, "{context}: both sides draw as one");
                assert!(rect.x > last_x, "{context}: caret order");
                last_x = rect.x;
                let hit = editor
                    .0
                    .position_at(rect.x, rect.document_y + rect.height / 2.0);
                assert_eq!(hit, Some((0, after)), "{context}: click");
            }
        }
    }
}

/// The view changes; the caret and the selection stay on their characters.
#[test]
fn the_selection_keeps_its_characters_across_views() {
    let body = body_xml(&[para(EXAMPLES[3])]);
    let mut editor = Editor::open(&body, View::Final, false);
    editor.at(TextPosition::default());
    editor.press(CaretMovement::ParagraphEnd, false);
    editor.press(CaretMovement::Left, true);
    let selection = editor.selection();
    assert_eq!(editor.0.selected_text().as_deref(), Some("丙"));
    for (markup, original) in [(true, false), (false, true), (false, false)] {
        editor
            .0
            .set_revision_display(markup, original, Default::default())
            .unwrap();
        assert_eq!(editor.selection(), selection);
        assert_eq!(editor.0.selected_text().as_deref(), Some("丙"));
    }
}

#[test]
fn a_reviewer_left_out_of_the_markup_hides_deletions_alike() {
    let body = body_xml(&[para(EXAMPLES[0])]);
    let mut editor = Editor::open(&body, View::All, false);
    let view = jade_docx_editor::revision_view::RevisionView {
        hidden_authors: vec!["A".into()],
        ..Default::default()
    };
    editor.0.set_revision_display(true, false, view).unwrap();
    editor.at(TextPosition::default());
    editor.press(CaretMovement::LineEnd, false);
    editor.type_text("X");
    assert_eq!(editor.state(), "甲乙[-A 消去]丙丁戊X¶\n");
}

/// Hidden text (`w:vanish`) is left out of the layout the same way.
#[test]
fn typing_after_hidden_text_lands_where_the_caret_is() {
    let body = "<w:p><w:r><w:t>甲乙</w:t></w:r><w:r><w:rPr><w:vanish/></w:rPr><w:t>隠し</w:t></w:r><w:r><w:t>丙丁戊</w:t></w:r></w:p>";
    let mut editor = Editor::open(body, View::Final, false);
    editor.0.set_formatting_marks(false).unwrap();
    assert_layout_accounts_for_hidden_text(&editor, "w:vanish");
    editor.at(TextPosition::default());
    editor.press(CaretMovement::LineEnd, false);
    editor.press(CaretMovement::Left, false);
    editor.type_text("X");
    assert_eq!(editor.state(), "甲乙隠し丙丁X戊¶\n");
    for _ in 0..4 {
        editor.delete(true);
    }
    assert_eq!(editor.state(), "甲隠し戊¶\n");
}

/// A field the view hides stays, as hidden text does, when what is selected
/// around it runs into the next paragraph.
#[test]
fn deleting_across_paragraphs_keeps_a_hidden_field() {
    let field = |properties: &str| {
        let run = |content: &str| format!("<w:r>{properties}{content}</w:r>");
        [
            r#"<w:fldChar w:fldCharType="begin"/>"#,
            r#"<w:instrText xml:space="preserve"> PAGE </w:instrText>"#,
            r#"<w:fldChar w:fldCharType="separate"/>"#,
            "<w:t>1</w:t>",
            r#"<w:fldChar w:fldCharType="end"/>"#,
        ]
        .map(run)
        .concat()
    };
    let inserted = format!(
        r#"<w:ins w:id="1" w:author="A" w:date="2026-01-01T00:00:00Z">{}</w:ins>"#,
        field("")
    );
    for (view, hidden, codes) in [
        (View::Final, field("<w:rPr><w:vanish/></w:rPr>"), 3),
        (View::Original, inserted, 3),
        (View::Final, field(""), 0),
    ] {
        let body = format!("<w:p><w:r><w:t>甲乙</w:t></w:r>{hidden}<w:r><w:t>丙</w:t></w:r></w:p><w:p><w:r><w:t>丁戊</w:t></w:r></w:p>");
        let mut editor = Editor::open(&body, view, false);
        editor.0.set_formatting_marks(false).unwrap();
        editor.0.select((0, 3), (1, 3), usize::MAX).unwrap();
        editor.type_text("X");
        let saved = saved_body(&editor);
        assert_eq!(saved.matches("<w:fldChar").count(), codes, "{saved}");
        assert!(!saved.contains('乙') && !saved.contains('丁'), "{saved}");
    }
}

/// A field that a selection starts inside stays with the part of its result
/// before the selection. What is typed next goes behind the field, in place of
/// the text deleted.
#[test]
fn deleting_from_inside_a_field_leaves_the_caret_after_it() {
    let run = |content: &str| format!("<w:r>{content}</w:r>");
    let field = [
        r#"<w:fldChar w:fldCharType="begin"/>"#,
        r#"<w:instrText xml:space="preserve"> DOCPROPERTY Title </w:instrText>"#,
        r#"<w:fldChar w:fldCharType="separate"/>"#,
        "<w:t>ABCD</w:t>",
        r#"<w:fldChar w:fldCharType="end"/>"#,
    ]
    .map(run)
    .concat();
    let body = format!("<w:p>{field}<w:r><w:t>乙丙丁</w:t></w:r></w:p>");
    let mut editor = Editor::open(&body, View::Final, false);
    let shown = "ABCD".len();
    editor
        .0
        .select((0, 2), (0, shown + "乙丙".len()), usize::MAX)
        .unwrap();
    editor.delete(true);
    // The result is text: what of it was not selected stays in the field.
    assert_eq!(editor.selection().focus.offset, "AB".len());
    editor.type_text("X");
    let saved = saved_body(&editor);
    let place = |text: &str| saved.find(text).unwrap_or_else(|| panic!("{saved}"));
    assert!(
        place("\"end\"") < place("X") && place("X") < place("丁"),
        "{saved}"
    );
    assert!(place(">AB</w:t>") < place("\"end\""), "{saved}");
    assert!(!saved.contains('乙') && !saved.contains('丙'), "{saved}");
}

/// Find and Replace All read the text the view shows: what it hides neither
/// holds a match nor comes between the two halves of one.
#[test]
fn find_and_replace_go_by_the_text_shown() {
    let pieces: &[Piece] = &[
        ("乙と", Plain),
        ("消去", Deleted),
        ("乙", Plain),
        ("乙", Inserted),
        ("は乙", Plain),
    ];
    let body = body_xml(&[para(pieces)]);
    let found = |view: View, query: &str| {
        let mut editor = Editor::open(&body, view, false);
        let hits = editor.0.find(query, false);
        for hit in &hits {
            let start = (hit.paragraph, hit.start_offset);
            let end = (hit.paragraph, hit.end_offset);
            editor.0.select(start, end, usize::MAX).unwrap();
            assert_eq!(editor.0.selected_text().as_deref(), Some(query), "{view:?}");
        }
        hits.len()
    };
    for (query, all, last, original) in [
        ("は乙", 1, 1, 1),
        ("消去", 1, 0, 1),
        ("と乙乙", 0, 1, 0),
        ("乙乙", 1, 1, 0),
        ("去乙は", 0, 0, 1),
    ] {
        for (view, count) in [
            (View::All, all),
            (View::Final, last),
            (View::Original, original),
        ] {
            assert_eq!(found(view, query), count, "{query} in {view:?}");
        }
    }
    let replaced = |view: View, recording: bool, query: &str, with: &str| {
        let mut editor = Editor::open(&body, view, recording);
        editor.0.replace_all(query, with, usize::MAX).unwrap();
        assert_layout_accounts_for_hidden_text(&editor, "after Replace All");
        editor.state()
    };
    for recording in [false, true] {
        assert_eq!(
            replaced(View::Final, recording, "乙", "丙丁"),
            replaced(View::All, recording, "乙", "丙丁"),
            "{recording}"
        );
        for view in [View::Final, View::Original] {
            // 消去 is deleted already: replacing it would bring it back.
            let state = replaced(view, recording, "消去", "戻");
            assert_eq!(state, Editor::open(&body, view, recording).state());
        }
    }
    assert_eq!(
        replaced(View::Original, false, "乙", "丙"),
        "丙と[-A 消去]丙[+A 乙]は丙¶\n"
    );
    assert_eq!(
        replaced(View::Final, false, "と乙", "戊"),
        "乙[-A 消去]戊[+A 乙]は乙¶\n"
    );
}

// ---- paragraphs whose mark the view hides ---------------------------------

/// Accepting or rejecting one change leaves the caret on its character in
/// every view, and typing goes on there.
#[test]
fn deciding_one_change_keeps_the_caret_on_its_character() {
    let pieces: &[Piece] = &[
        ("甲", Plain),
        ("消去", Deleted),
        ("乙", Plain),
        ("挿入", Inserted),
        ("丙", Plain),
        ("削除", Deleted),
        ("丁", Plain),
    ];
    let body = body_xml(&[para(pieces)]);
    for accept in [false, true] {
        for change in ["101", "102", "103"] {
            let mut states = Vec::new();
            for view in [View::All, View::Final] {
                let mut editor = Editor::open(&body, view, false);
                editor.at(TextPosition::default());
                editor.press(CaretMovement::LineEnd, false);
                let (kind, start_paragraph, end_paragraph) = (None, None, None);
                let (revision_id, revision_ids) = (Some(change.to_string()), None);
                editor.apply(
                    if accept {
                        HeadlessCommand::AcceptRevisions {
                            kind,
                            start_paragraph,
                            end_paragraph,
                            revision_id,
                            revision_ids,
                            revision_targets: None,
                        }
                    } else {
                        HeadlessCommand::RejectRevisions {
                            kind,
                            start_paragraph,
                            end_paragraph,
                            revision_id,
                            revision_ids,
                            revision_targets: None,
                        }
                    },
                    false,
                );
                assert_layout_accounts_for_hidden_text(&editor, change);
                editor.press(CaretMovement::LineEnd, false);
                editor.press(CaretMovement::Left, false);
                editor.type_text("X");
                states.push(editor.state());
            }
            assert_eq!(states[0], states[1], "accept {accept}, change {change}");
            assert!(states[0].ends_with("X丁¶\n"), "{}", states[0]);
        }
    }
}

/// A bookmark stays around its characters through edits beside hidden text.
#[test]
fn a_bookmark_keeps_its_characters() {
    let run = |text: &str| format!("<w:r><w:t>{text}</w:t></w:r>");
    let body = format!(
        r#"<w:p>{}<w:del w:id="101" w:author="A" w:date="2026-01-01T00:00:00Z"><w:r><w:delText>消去</w:delText></w:r></w:del>{}<w:bookmarkStart w:id="7" w:name="here"/>{}<w:bookmarkEnd w:id="7"/>{}</w:p>"#,
        run("甲"),
        run("乙"),
        run("丙丁"),
        run("戊"),
    );
    // The caret in shown characters, in document offsets with all shown.
    for (steps, offset) in [(1, 9), (2, 12), (3, 15), (4, 18), (5, 21)] {
        for name in ["type", "backspace", "delete", "enter"] {
            let mut parts = Vec::new();
            for view in [View::All, View::Final] {
                let mut editor = Editor::open(&body, view, false);
                editor.at(TextPosition::default());
                if view == View::Final {
                    for _ in 0..steps {
                        editor.press(CaretMovement::Right, false);
                    }
                } else {
                    // Backspace in the final view passes the hidden text.
                    let before = name == "backspace" && offset == 9;
                    editor.at(TextPosition::new(0, if before { 3 } else { offset }));
                }
                edit(&mut editor, name);
                editor.0.ensure_roundtrip_xml().unwrap();
                let xml = std::cell::RefCell::new(String::new());
                with_document(&editor.0.export_docx().unwrap(), |part| {
                    *xml.borrow_mut() = part.to_string();
                    part.to_string()
                });
                parts.push(xml.into_inner());
            }
            assert_eq!(parts[0], parts[1], "{name} after {steps}");
        }
    }
}

fn joined(last_mark: Kind) -> Vec<Para> {
    vec![
        Para {
            pieces: vec![("甲乙", Plain), ("消", Deleted)],
            mark: Deleted,
        },
        Para {
            pieces: vec![("去", Deleted)],
            mark: Deleted,
        },
        Para {
            pieces: vec![("去る", Deleted), ("丙丁", Plain)],
            mark: last_mark,
        },
        para(&[("後", Plain)]),
    ]
}

#[test]
fn the_caret_walks_over_a_hidden_paragraph_mark_in_one_step() {
    let mut editor = Editor::open(&body_xml(&joined(Plain)), View::Final, false);
    assert_layout_accounts_for_hidden_text(&editor, "joined");
    editor.at(TextPosition::default());
    let mut xs = Vec::new();
    for _ in 0..5 {
        let at = editor.selection().focus;
        xs.push(editor.0.position_rect(at.paragraph, at.offset).unwrap().x);
        editor.press(CaretMovement::Right, false);
    }
    assert!(xs.windows(2).all(|pair| pair[0] < pair[1]), "{xs:?}");
    // 5 presses: 甲 乙 丙 丁, then the next paragraph.
    assert_eq!(editor.selection().focus, TextPosition::new(3, 0));
    let mut back = Vec::new();
    for _ in 0..5 {
        editor.press(CaretMovement::Left, false);
        let at = editor.selection().focus;
        back.push(editor.0.position_rect(at.paragraph, at.offset).unwrap().x);
    }
    back.reverse();
    assert_eq!(xs, back);
    // Home and End go to the ends of the line drawn.
    editor.press(CaretMovement::LineEnd, false);
    assert_eq!(editor.selection().focus, TextPosition::new(2, 12));
    editor.press(CaretMovement::LineStart, false);
    assert_eq!(editor.selection().focus, TextPosition::new(0, 0));
}

#[test]
fn edits_at_a_hidden_paragraph_mark_take_the_text_it_shows() {
    let body = body_xml(&joined(Plain));
    for recording in [false, true] {
        let author = if recording { "B" } else { "" };
        let gone = |text: &str| {
            if recording {
                format!("[-{author} {text}]")
            } else {
                String::new()
            }
        };
        let typed = if recording { "[+B X]" } else { "X" };
        // The caret between 乙 and 丙, from either side.
        for (presses, movement) in [(2, CaretMovement::Right), (2, CaretMovement::Left)] {
            let open = || {
                let mut editor = Editor::open(&body, View::Final, recording);
                let from = if movement == CaretMovement::Right {
                    TextPosition::default()
                } else {
                    TextPosition::new(2, 12)
                };
                editor.at(from);
                for _ in 0..presses {
                    editor.press(movement, false);
                }
                editor
            };
            let context = format!("recording {recording}, by {movement:?}");
            let mut editor = open();
            editor.delete(true);
            assert_eq!(
                editor.state(),
                format!(
                    "甲{}[-A 消]¶-\n[-A 去]¶-\n[-A 去る]丙丁¶\n後¶\n",
                    gone("乙")
                ),
                "{context}: Backspace"
            );
            let mut editor = open();
            editor.delete(false);
            assert_eq!(
                editor.state(),
                format!(
                    "甲乙[-A 消]¶-\n[-A 去]¶-\n[-A 去る]{}丁¶\n後¶\n",
                    gone("丙")
                ),
                "{context}: Delete"
            );
            let mut editor = open();
            editor.type_text("X");
            let state = editor.state();
            assert!(
                state == format!("甲乙[-A 消]{typed}¶-\n[-A 去]¶-\n[-A 去る]丙丁¶\n後¶\n")
                    || state == format!("甲乙[-A 消]¶-\n[-A 去]¶-\n[-A 去る]{typed}丙丁¶\n後¶\n"),
                "{context}: typing: {state}"
            );
            let shown = editor.0.renderer().paragraph_debug_texts().concat();
            assert_eq!(shown, "甲乙X丙丁後", "{context}: typing");
        }
    }
}

// ---- other stories --------------------------------------------------------

fn surface_of(editor: &Editor, needle: &str) -> usize {
    let model = editor.0.word_document();
    (0..model.paragraph_count())
        .find(|&index| {
            model.paragraph(index).is_some_and(|paragraph| {
                paragraph
                    .runs
                    .iter()
                    .map(|run| run.text.as_str())
                    .collect::<String>()
                    .contains(needle)
            })
        })
        .unwrap()
}

/// Edits before the last character of the paragraph that holds 消去, whose
/// text starts after `mark` bytes of a note number.
fn check_story(package: &[u8], mark: usize) {
    for view in [View::All, View::Final, View::Original] {
        for recording in [false, true] {
            for name in ["type", "compose", "backspace", "delete", "enter"] {
                let mut hidden = Editor::open_package(package, view, recording);
                assert_layout_accounts_for_hidden_text(&hidden, "story");
                let surface = surface_of(&hidden, "消去");
                hidden.at(TextPosition::new(surface, 0));
                hidden.press(CaretMovement::LineEnd, false);
                hidden.press(CaretMovement::Left, false);
                let caret = hidden.selection().focus;
                assert_eq!(
                    caret,
                    TextPosition::new(surface, mark + "甲乙消去丙丁".len()),
                    "{view:?} {name}"
                );
                let mut shown = Editor::open_package(package, View::All, recording);
                shown.at(caret);
                edit(&mut hidden, name);
                edit(&mut shown, name);
                assert_eq!(
                    hidden.state(),
                    shown.state(),
                    "{view:?}, recording {recording}: {name}"
                );
                assert_layout_accounts_for_hidden_text(&hidden, name);
            }
        }
    }
}

#[test]
fn table_cells_count_the_text_they_hide() {
    let cell = body_xml(&[para(EXAMPLES[0])]);
    let body = format!(
        r#"<w:p/><w:tbl><w:tblPr><w:tblW w:w="5000" w:type="dxa"/></w:tblPr><w:tblGrid><w:gridCol w:w="2500"/><w:gridCol w:w="2500"/></w:tblGrid><w:tr><w:tc><w:tcPr><w:tcW w:w="2500" w:type="dxa"/></w:tcPr>{cell}</w:tc><w:tc><w:tcPr><w:tcW w:w="2500" w:type="dxa"/></w:tcPr><w:p><w:r><w:t>隣</w:t></w:r></w:p></w:tc></w:tr></w:tbl><w:p/>"#
    );
    check_story(&package(&body), 0);
}

/// Text that the document defaults or a style of the table hide is left out as
/// text hidden by a setting of its own is, so the same edits do the same.
#[test]
fn cells_whose_styles_hide_text_are_edited_as_ones_with_hidden_runs() {
    let run = |properties: &str, text: &str| {
        format!("<w:r><w:rPr>{properties}</w:rPr><w:t>{text}</w:t></w:r>")
    };
    let shown = r#"<w:vanish w:val="0"/>"#;
    let hidden = "<w:vanish/>";
    let table = |style: &str, [around, inside]: [&str; 2]| {
        let cell = [
            run(around, "甲乙"),
            run(inside, "消去"),
            run(around, "丙丁戊"),
        ]
        .concat();
        // Text outside the table is shown whatever its style.
        let outside = |text| run(shown, text);
        format!(
            r#"<w:p>{}</w:p><w:tbl><w:tblPr>{style}<w:tblW w:w="5000" w:type="dxa"/></w:tblPr><w:tblGrid><w:gridCol w:w="5000"/></w:tblGrid><w:tr><w:tc><w:tcPr><w:tcW w:w="5000" w:type="dxa"/></w:tcPr><w:p>{cell}</w:p></w:tc></w:tr></w:tbl><w:p>{}</w:p>"#,
            outside("前"),
            outside("後"),
        )
    };
    let styled = |body: &str, defaults: bool| {
        with_part(&package(body), "word/styles.xml", |xml| {
            let xml = xml.replacen(
                "</w:styles>",
                r#"<w:style w:type="table" w:styleId="HidT"><w:rPr><w:vanish/></w:rPr></w:style><w:style w:type="table" w:styleId="HidRow"><w:tblStylePr w:type="firstRow"><w:rPr><w:vanish/></w:rPr></w:tblStylePr></w:style><w:style w:type="character" w:styleId="HidC"><w:rPr><w:vanish/></w:rPr></w:style></w:styles>"#,
                1,
            );
            if defaults {
                assert!(xml.contains(shown));
                return xml.replacen(shown, hidden, 1);
            }
            xml
        })
    };
    let style = |id: &str| format!(r#"<w:tblStyle w:val="{id}"/>"#);
    let toggled = r#"<w:rStyle w:val="HidC"/>"#;
    let direct = styled(&table("", ["", hidden]), false);
    for (name, table_style, around, defaults) in [
        ("defaults", String::new(), shown, true),
        ("table style", style("HidT"), shown, false),
        ("first row", style("HidRow"), shown, false),
        ("two styles", style("HidT"), toggled, false),
    ] {
        let package = styled(&table(&table_style, [around, ""]), defaults);
        for recording in [false, true] {
            for edit_name in EDITS {
                let context = format!("{name}, recording {recording}: {edit_name}");
                let [styled, direct] = [&package, &direct].map(|package| {
                    let mut editor = Editor::open_package(package, View::Final, recording);
                    editor.0.set_formatting_marks(false).unwrap();
                    assert_layout_accounts_for_hidden_text(&editor, &context);
                    editor.at(TextPosition::new(surface_of(&editor, "消去"), 0));
                    editor.press(CaretMovement::LineEnd, false);
                    for _ in 0..3 {
                        editor.press(CaretMovement::Left, false);
                    }
                    let caret = editor.selection().focus;
                    edit(&mut editor, edit_name);
                    assert_layout_accounts_for_hidden_text(&editor, &context);
                    let count = editor.0.word_document().paragraph_count();
                    let manager = editor.0.renderer().selection_manager();
                    let texts: Vec<_> = (0..count)
                        .map(|index| manager.laid_out(index).map(|it| format!("{:?}", it.text)))
                        .collect();
                    (caret, editor.state(), texts)
                });
                assert_eq!(styled, direct, "{context}");
            }
        }
    }
}

#[test]
fn text_boxes_count_the_text_they_hide() {
    let content = body_xml(&[para(EXAMPLES[0])]);
    let body = format!(
        r##"<w:p><w:r><mc:AlternateContent xmlns:mc="http://schemas.openxmlformats.org/markup-compatibility/2006"><mc:Choice xmlns:wps="http://schemas.microsoft.com/office/word/2010/wordprocessingShape" Requires="wps"><w:drawing><wp:anchor xmlns:wp="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing" distT="0" distB="0" distL="0" distR="0" simplePos="0" relativeHeight="1" behindDoc="0" locked="0" layoutInCell="1" allowOverlap="1"><wp:simplePos x="0" y="0"/><wp:positionH relativeFrom="column"><wp:posOffset>0</wp:posOffset></wp:positionH><wp:positionV relativeFrom="paragraph"><wp:posOffset>400000</wp:posOffset></wp:positionV><wp:extent cx="2400000" cy="900000"/><wp:wrapNone/><wp:docPr id="7" name="Box"/><a:graphic xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"><a:graphicData uri="http://schemas.microsoft.com/office/word/2010/wordprocessingShape"><wps:wsp><wps:cNvSpPr txBox="1"/><wps:spPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="2400000" cy="900000"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom></wps:spPr><wps:txbx><w:txbxContent>{content}</w:txbxContent></wps:txbx><wps:bodyPr/></wps:wsp></a:graphicData></a:graphic></wp:anchor></w:drawing></mc:Choice></mc:AlternateContent></w:r><w:r><w:t>本文</w:t></w:r></w:p>"##
    );
    check_story(&package(&body), 0);
}

const REFERENCE: &str = r#"<w:r><w:footnoteReference w:id="1"/></w:r>"#;

#[test]
fn footnotes_count_the_text_they_hide() {
    let body = format!("<w:p><w:r><w:t>本文</w:t></w:r>{REFERENCE}</w:p>");
    let note =
        body_xml(&[para(EXAMPLES[0])]).replacen("<w:p>", "<w:p><w:r><w:footnoteRef/></w:r>", 1);
    let package = with_part(
        &package_like("footnote", &body),
        "word/footnotes.xml",
        |xml| {
            let start = xml.find(r#"<w:footnote w:id="1""#).unwrap();
            let end = start + xml[start..].find("</w:footnote>").unwrap();
            format!(
                r#"{}<w:footnote w:id="1">{note}{}"#,
                &xml[..start],
                &xml[end..]
            )
        },
    );
    check_story(&package, 1);
}

/// A deleted reference draws no mark, but the document counts it.
#[test]
fn a_hidden_reference_mark_counts() {
    let body = format!(
        r#"<w:p><w:r><w:t>甲乙</w:t></w:r><w:del w:id="9" w:author="A">{REFERENCE}</w:del><w:r><w:t>丙丁戊</w:t></w:r></w:p>"#
    );
    let package = package_like("footnote", &body);
    let mut editor = Editor::open_package(&package, View::Final, false);
    assert_layout_accounts_for_hidden_text(&editor, "hidden mark");
    editor.at(TextPosition::default());
    editor.press(CaretMovement::LineEnd, false);
    editor.press(CaretMovement::Left, false);
    editor.type_text("X");
    let state = editor.state();
    assert!(state.starts_with("甲乙丙丁X戊¶"), "{state}");
}

// ---- random paragraphs ----------------------------------------------------

/// The endnote only a hidden reference has is not drawn; the others keep
/// their paragraphs, and the caret passes it.
#[test]
fn an_endnote_shown_after_a_hidden_one_is_the_one_edited() {
    let reference = |id: u32| format!(r#"<w:r><w:endnoteReference w:id="{id}"/></w:r>"#);
    let body = format!(
        r#"<w:p><w:r><w:t>本文</w:t></w:r><w:del w:id="9" w:author="A">{}</w:del>{}{}</w:p>"#,
        reference(91),
        reference(92),
        reference(93),
    );
    let fixture = "word-windows-edge-endnote-separator-griddefault-font0-compat15";
    let package = with_part(&package_like(fixture, &body), "word/endnotes.xml", |xml| {
        let notes: String = [(91, "いち"), (92, "二"), (93, "三番")]
            .iter()
            .map(|(id, text)| {
                format!(
                    r#"<w:endnote w:id="{id}"><w:p><w:r><w:endnoteRef/></w:r><w:r><w:t>{text}</w:t></w:r></w:p></w:endnote>"#
                )
            })
            .collect();
        xml.replace("</w:endnotes>", &format!("{notes}</w:endnotes>"))
    });
    for view in [View::All, View::Final] {
        let mut editor = Editor::open_package(&package, view, false);
        let second = surface_of(&editor, "二");
        assert_layout_accounts_for_hidden_text(&editor, "endnotes");
        let layouts = editor.0.renderer().selection_manager().paragraphs();
        assert!(layouts[second].text.as_str().ends_with('二'), "{view:?}");
        editor.at(TextPosition::new(second, usize::MAX));
        editor.press(CaretMovement::LineEnd, false);
        editor.type_text("X");
        editor.press(CaretMovement::Right, false);
        editor.press(CaretMovement::LineEnd, false);
        editor.type_text("Y");
        let state = editor.state();
        assert!(state.contains("いち¶\n二X¶\n三番Y¶\n"), "{state}");
        // Back out of the notes, past the one not shown.
        editor.at(TextPosition::new(second, 0));
        editor.press(CaretMovement::Left, false);
        let back = editor.selection().focus.paragraph;
        assert_eq!(back == second - 1, view == View::All);
        editor.press(CaretMovement::Right, false);
        assert_eq!(editor.selection().focus, TextPosition::new(second, 0));
    }
}

fn pieces() -> impl Strategy<Value = Vec<Piece>> {
    let text = prop::sample::select(vec![
        "甲乙",
        "a",
        "bc ",
        "𠮷",
        "e\u{301}",
        "葛\u{e0100}",
        "🇯🇵",
        "、",
        "かな ",
    ]);
    let kind = prop::sample::select(vec![Plain, Plain, Deleted, Inserted]);
    prop::collection::vec((text, kind), 1..7).prop_map(|mut pieces| {
        // Two flags side by side would join into other flags.
        pieces.dedup_by(|a, b| a.0 == "🇯🇵" && b.0 == "🇯🇵");
        pieces
    })
}

proptest! {
    #![proptest_config(ProptestConfig {
        cases: 24,
        failure_persistence: None,
        ..ProptestConfig::default()
    })]

    #[test]
    fn any_edit_in_any_paragraph_is_the_edit_with_the_text_shown(
        pieces in pieces(),
        original in any::<bool>(),
        recording in any::<bool>(),
        name in prop::sample::select(EDITS.to_vec()),
    ) {
        let view = if original { View::Original } else { View::Final };
        // Flags apart only by hidden text would join as shown.
        prop_assume!(pieces.iter().filter(|(text, _)| *text == "🇯🇵").count() < 2);
        check_edits(&pieces, view, recording, &[name]);
    }

    #[test]
    fn any_selection_is_the_selection_with_the_text_shown(
        pieces in prop::collection::vec(
            (
                prop::sample::select(vec!["甲", "a", "𠮷", "e\u{301}"]),
                prop::sample::select(vec![Plain, Deleted, Inserted]),
            ),
            1..5,
        ),
        original in any::<bool>(),
        recording in any::<bool>(),
    ) {
        let view = if original { View::Original } else { View::Final };
        check_selections(&pieces, view, recording);
    }
}

// ---- random documents and keys ---------------------------------------------

/// What a paragraph is made of. `true` is a part a tracked deletion holds.
#[derive(Clone, Debug)]
enum Part {
    Text(&'static str, bool),
    Note(bool),
    /// A `NUMPAGES` field that was saved as `100` and shows `1`.
    Pages(bool),
}

/// Paragraphs, and whether each one's mark is deleted.
type Story = Vec<(Vec<Part>, bool)>;

/// The body and the footnotes of `story`; without what is deleted in it when
/// `accepted`: the document the final view shows.
fn story_xml(story: &Story, accepted: bool) -> (String, String) {
    let (mut body, mut notes) = (String::new(), String::new());
    let mut open = false;
    let mut note = 0;
    let attrs = r#"w:id="900" w:author="A" w:date="2026-01-01T00:00:00Z""#;
    for (parts, mark_deleted) in story {
        if !open {
            body.push_str("<w:p>");
            open = true;
        }
        if *mark_deleted && !accepted {
            body.push_str(&format!("<w:pPr><w:rPr><w:del {attrs}/></w:rPr></w:pPr>"));
        }
        for part in parts {
            let (xml, deleted) = match part {
                Part::Text(text, deleted) => {
                    let tag = if *deleted { "delText" } else { "t" };
                    (
                        format!(r#"<w:r><w:{tag} xml:space="preserve">{text}</w:{tag}></w:r>"#),
                        *deleted,
                    )
                }
                Part::Note(deleted) => {
                    note += 1;
                    notes.push_str(&format!(
                        r#"<w:footnote w:id="{note}"><w:p><w:r><w:footnoteRef/></w:r><w:r><w:t>n</w:t></w:r></w:p></w:footnote>"#
                    ));
                    (
                        format!(r#"<w:r><w:footnoteReference w:id="{note}"/></w:r>"#),
                        *deleted,
                    )
                }
                Part::Pages(deleted) => {
                    let tag = if *deleted { "delText" } else { "t" };
                    (
                        format!(
                            r#"<w:fldSimple w:instr=" NUMPAGES "><w:r><w:{tag}>100</w:{tag}></w:r></w:fldSimple>"#
                        ),
                        *deleted,
                    )
                }
            };
            match (deleted, accepted) {
                (true, true) => {}
                (true, false) => body.push_str(&format!("<w:del {attrs}>{xml}</w:del>")),
                (false, _) => body.push_str(&xml),
            }
        }
        if !(*mark_deleted && accepted) {
            body.push_str("</w:p>");
            open = false;
        }
    }
    (body, notes)
}

fn open_story(story: &Story, accepted: bool) -> Editor {
    let (body, notes) = story_xml(story, accepted);
    let package = with_part(
        &package_like("footnote", &body),
        "word/footnotes.xml",
        |xml| {
            let start = xml.find(r#"<w:footnote w:id="1""#).unwrap();
            let end = xml.find("</w:footnotes>").unwrap();
            format!("{}{notes}{}", &xml[..start], &xml[end..])
        },
    );
    let mut editor = Editor::open_package(&package, View::Final, false);
    editor.0.set_formatting_marks(false).unwrap();
    editor
}

/// The body text shown, a note mark as `^` and a page count as `#`, a new
/// line at each shown mark, and where each end of the selection is in it;
/// `None` for one in a footnote.
fn shown_text(editor: &Editor) -> (String, Option<usize>, Option<usize>) {
    let document = &editor.0;
    let model = document.word_document();
    let selection = editor.selection();
    let mut out = String::new();
    let (mut anchor, mut focus) = (None, None);
    let count = model.paragraph_count();
    let body: Vec<usize> = (0..count)
        .filter(|&index| model.is_body_paragraph_surface(index))
        .collect();
    for (at, &index) in body.iter().enumerate() {
        let paragraph = model.paragraph(index).unwrap();
        let mut offset = 0;
        let mut marks = model.reference_marker_spans(index).into_iter();
        let mut units: Vec<(usize, String, bool)> = Vec::new();
        let fields = model.rendered_field_lengths();
        for (at, run) in paragraph.runs.iter().enumerate() {
            let hidden = run
                .revision
                .as_ref()
                .is_some_and(|mark| mark.kind == RevisionKind::Deleted);
            for _ in &run.footnote_reference_ids {
                units.push((marks.next().unwrap().rendered_len, "^".into(), hidden));
            }
            if let Some(field) = &run.field {
                let fields = fields.lock().unwrap();
                let shown = fields.value(index, at, run.node_id, &field.kind);
                units.push((shown.unwrap_or(&run.text).len(), "#".into(), hidden));
            } else {
                for ch in run.text.chars() {
                    units.push((ch.len_utf8(), ch.to_string(), hidden));
                }
            }
        }
        for (len, unit, hidden) in units {
            for (end, place) in [
                (selection.anchor, &mut anchor),
                (selection.focus, &mut focus),
            ] {
                if end.paragraph == index && end.offset <= offset && place.is_none() {
                    *place = Some(out.chars().count());
                }
            }
            offset += len;
            if !hidden {
                out.push_str(&unit);
            }
        }
        for (end, place) in [
            (selection.anchor, &mut anchor),
            (selection.focus, &mut focus),
        ] {
            if end.paragraph == index && place.is_none() {
                assert!(end.offset <= offset, "{end:?} is past {offset}");
                *place = Some(out.chars().count());
            }
        }
        let joined = paragraph
            .properties
            .as_ref()
            .and_then(|properties| properties.mark_revision.as_ref())
            .is_some_and(|mark| mark.kind == RevisionKind::Deleted);
        if !joined && at + 1 < body.len() {
            out.push('\n');
        }
    }
    (out, anchor, focus)
}

#[derive(Clone, Copy, Debug)]
enum Key {
    Move(CaretMovement, bool),
    Type(&'static str),
    Backspace,
    Delete,
    Enter,
}

fn strike(editor: &mut Editor, key: Key) {
    match key {
        Key::Move(movement, extend) => editor.press(movement, extend),
        Key::Type(text) => editor.type_text(text),
        Key::Backspace => editor.delete(true),
        Key::Delete => editor.delete(false),
        Key::Enter => editor.enter(),
    }
}

/// Whether the mark between two paragraphs, one with a note, is deleted: the
/// layout keeps those apart, so the accepted document looks different.
fn hidden_mark_beside_note(editor: &Editor) -> bool {
    let model = editor.0.word_document();
    let mut after_hidden_mark = false;
    (0..model.paragraph_count())
        .filter(|&index| model.is_body_paragraph_surface(index))
        .filter_map(|index| model.paragraph(index))
        .any(|paragraph| {
            let mark = paragraph
                .properties
                .as_ref()
                .and_then(|properties| properties.mark_revision.as_ref())
                .is_some_and(|mark| mark.kind == RevisionKind::Deleted);
            let has_note = paragraph
                .runs
                .iter()
                .any(|run| !run.footnote_reference_ids.is_empty());
            let beside = has_note && (mark || after_hidden_mark);
            after_hidden_mark = mark;
            beside
        })
}

/// The same keys in the final view of `story` and in the document it shows.
fn check_keys(story: &Story, keys: &[Key]) {
    let mut hidden = open_story(story, false);
    let mut plain = open_story(story, true);
    let original = state(&hidden.0);
    for editor in [&mut hidden, &mut plain] {
        editor.at(TextPosition::default());
        editor.press(CaretMovement::DocumentStart, false);
    }
    assert_eq!(shown_text(&hidden), shown_text(&plain), "opened");
    for (step, &key) in keys.iter().enumerate() {
        let before = (hidden.selection(), shown_text(&hidden));
        strike(&mut hidden, key);
        strike(&mut plain, key);
        assert_eq!(
            shown_text(&hidden),
            shown_text(&plain),
            "step {step} {key:?} of {keys:?} from {before:?}\nnow {:?}\n{}",
            hidden.selection(),
            hidden.state()
        );
        if shown_text(&plain).2.is_none() {
            // On into a footnote, which this does not follow.
            break;
        }
        if shown_text(&plain)
            .0
            .replace("e\u{301}", "")
            .contains('\u{301}')
        {
            // An accent left without its letter joins the character before
            // it, across what is hidden only once it is gone.
            break;
        }
        if hidden_mark_beside_note(&hidden) {
            break;
        }
        assert_layout_accounts_for_hidden_text(&hidden, &format!("step {step} {key:?}"));
    }
    hidden.undo_all();
    assert_eq!(state(&hidden.0), original, "undo of {keys:?}");
}

fn part() -> impl Strategy<Value = Part> {
    let text = prop::sample::select(vec!["甲乙", "ab ", "one two ", "𠮷", "e\u{301}x", "。"]);
    prop_oneof![
        6 => (text, prop::bool::weighted(0.4)).prop_map(|(text, gone)| Part::Text(text, gone)),
        1 => prop::bool::weighted(0.6).prop_map(Part::Pages),
        2 => prop::bool::weighted(0.6).prop_map(Part::Note),
    ]
}

fn story() -> impl Strategy<Value = Story> {
    let paragraph = (prop::collection::vec(part(), 0..5), 0u8..6);
    (prop::collection::vec(paragraph, 1..7), any::<bool>()).prop_map(|(paragraphs, many)| {
        let last = paragraphs.len() - 1;
        let mut story: Story = paragraphs
            .into_iter()
            .enumerate()
            .map(|(index, (mut parts, kind))| {
                // 0: gone with its mark. 1: its mark alone.
                if kind == 0 && index < last {
                    parts = vec![Part::Text("消えた段落", true)];
                }
                (parts, kind < 2 && index < last)
            })
            .collect();
        // The layout keeps paragraphs with notes apart whatever their marks.
        for index in 0..story.len() {
            if story[index].1 || index > 0 && story[index - 1].1 {
                story[index].0.retain(|part| !matches!(part, Part::Note(_)));
            }
        }
        if many {
            // The numbers shown and counted differ in length.
            let mut notes = vec![Part::Note(true)];
            notes.extend((0..9).flat_map(|_| [Part::Text("、", false), Part::Note(false)]));
            story.insert(0, (notes, false));
        }
        story
    })
}

fn key() -> impl Strategy<Value = Key> {
    use CaretMovement::*;
    let movement = prop::sample::select(vec![
        Left,
        Left,
        Right,
        Right,
        WordLeft,
        WordRight,
        LineStart,
        LineEnd,
        ParagraphNext,
        ParagraphPrevious,
        Up,
        Down,
    ]);
    prop_oneof![
        6 => movement.prop_map(|movement| Key::Move(movement, false)),
        3 => prop::sample::select(vec![Left, Right, WordLeft, WordRight, LineEnd])
            .prop_map(|movement| Key::Move(movement, true)),
        3 => prop::sample::select(vec!["X", "日", "yz "]).prop_map(Key::Type),
        3 => Just(Key::Backspace),
        2 => Just(Key::Delete),
        1 => Just(Key::Enter),
    ]
}

fn gone(text: &'static str) -> (Vec<Part>, bool) {
    (vec![Part::Text(text, true)], true)
}

fn line(text: &'static str) -> (Vec<Part>, bool) {
    (vec![Part::Text(text, false)], false)
}

#[test]
fn a_paragraph_gone_with_its_mark_is_stepped_over() {
    use CaretMovement::{Left, LineEnd, ParagraphNext, Right, WordLeft, WordRight};
    let story = vec![line("jkl"), gone("gone"), line("mno"), line("vwx")];
    let go = |movement| Key::Move(movement, false);
    let extend = |movement| Key::Move(movement, true);
    for keys in [
        vec![go(LineEnd), go(Right), Key::Type("X")],
        vec![go(LineEnd), go(WordRight), Key::Type("X")],
        vec![go(ParagraphNext), Key::Type("X")],
        vec![go(LineEnd), extend(Right), Key::Type("X")],
        vec![go(LineEnd), go(Right), go(Left), Key::Type("X")],
        vec![go(LineEnd), go(Right), go(WordLeft), Key::Type("X")],
        vec![go(LineEnd), go(Right), extend(Left), Key::Type("X")],
        vec![go(LineEnd), go(Right), Key::Backspace, Key::Type("Z")],
        vec![go(LineEnd), Key::Delete, Key::Type("Z")],
        vec![go(LineEnd), go(Right), Key::Backspace, Key::Backspace],
    ] {
        check_keys(&story, &keys);
    }
}

/// Enter in a paragraph whose own mark is deleted: the new break is not.
#[test]
fn enter_beside_a_deleted_mark_makes_a_break_that_shows() {
    use CaretMovement::{LineEnd, Right, Up};
    let go = |movement| Key::Move(movement, false);
    let struck = (vec![Part::Text("甲乙", false)], true);
    let story = vec![struck, line("丙丁"), line("戊")];
    check_keys(
        &story,
        &[Key::Enter, Key::Type("X"), Key::Backspace, Key::Backspace],
    );
    check_keys(
        &story,
        &[
            go(Right),
            Key::Enter,
            Key::Type("X"),
            go(LineEnd),
            Key::Enter,
        ],
    );
    // A paragraph with nothing but its deleted mark is no stop of its own.
    let story = vec![gone("gone"), line(""), line("戊")];
    check_keys(&story, &[Key::Type("X"), go(Right), go(Up), Key::Type("Y")]);
    check_keys(
        &story,
        &[Key::Type("X"), Key::Move(Right, true), Key::Backspace],
    );
}

/// Cases [`keys_in_the_final_view_do_what_they_do_in_the_document_it_shows`]
/// found, the shortest of each.
#[test]
fn keys_across_what_is_hidden_go_by_what_shows() {
    use CaretMovement::{Down, LineEnd, ParagraphNext, Right, WordLeft};
    let go = |movement| Key::Move(movement, false);
    let extend = |movement| Key::Move(movement, true);
    let joined = |text| (vec![Part::Text(text, false)], true);
    let gone_field_and_note = vec![Part::Pages(true), Part::Note(false)];
    let marks = |last| vec![Part::Text("ab", false), Part::Note(false), last];
    for (story, keys) in [
        // A word, over a hidden mark and from the end of the line it shows.
        (
            vec![gone("gone"), line("甲乙")],
            vec![go(Right), Key::Type("X"), go(WordLeft)],
        ),
        (
            vec![gone("gone"), gone("gone"), line("")],
            vec![Key::Type("yz "), extend(WordLeft)],
        ),
        // A selection of a hidden mark alone is a caret.
        (
            vec![line("ab "), gone("gone"), line(""), line("")],
            vec![
                go(ParagraphNext),
                Key::Type("X"),
                extend(Right),
                extend(WordLeft),
                Key::Backspace,
            ],
        ),
        // Down from a line whose end is another paragraph's.
        (vec![joined("ab "), line(""), line("")], vec![go(Down)]),
        // In front of a mark, after a hidden field.
        (
            vec![(gone_field_and_note, false)],
            vec![Key::Type("X"), go(LineEnd), Key::Type("Y")],
        ),
        // Over the text right after a mark.
        (
            vec![(marks(Part::Text("甲乙", false)), false)],
            vec![go(Right); 3]
                .into_iter()
                .chain([extend(Right), Key::Type("X"), Key::Type("Y")])
                .collect(),
        ),
        // Deleting it leaves the caret after the mark.
        (
            vec![(marks(Part::Text("甲乙", false)), false)],
            vec![
                go(LineEnd),
                extend(WordLeft),
                Key::Backspace,
                Key::Type("Y"),
            ],
        ),
        // Over the text on both sides of a hidden mark, before another.
        (
            vec![(
                vec![
                    Part::Text("甲", false),
                    Part::Note(true),
                    Part::Text("乙", false),
                    Part::Note(false),
                    Part::Text("丙", false),
                ],
                false,
            )],
            vec![extend(Right), extend(Right), Key::Type("X")],
        ),
        // Over the end of a paragraph with nothing but a hidden mark.
        (
            vec![
                (vec![Part::Note(true)], false),
                (vec![Part::Note(false), Part::Note(false)], false),
            ],
            vec![extend(Right), Key::Type("X")],
        ),
        // After a mark with a hidden field after it.
        (
            vec![(marks(Part::Pages(true)), false)],
            vec![go(LineEnd), Key::Type("X"), Key::Backspace, Key::Backspace],
        ),
    ] {
        check_keys(&story, &keys);
    }
    // Over the text right before a mark that opens the paragraph.
    let story = vec![(vec![Part::Text("甲", false), Part::Note(false)], false)];
    let mut editor = open_story(&story, false);
    strike(&mut editor, extend(Right));
    strike(&mut editor, Key::Type("X"));
    assert_eq!(shown_text(&editor).0, "X^");
    let story = vec![(marks(Part::Text("甲乙", false)), false)];
    let mut editor = open_story(&story, false);
    for key in [
        go(LineEnd),
        go(CaretMovement::Left),
        extend(CaretMovement::Left),
    ] {
        strike(&mut editor, key);
    }
    strike(&mut editor, Key::Type("X"));
    assert_eq!(shown_text(&editor), ("ab^X乙".into(), Some(4), Some(4)));
}

/// A field whose value the model does not hold, before a note mark: the mark
/// is found where it is drawn, in every view.
#[test]
fn a_mark_after_a_field_is_deleted() {
    use CaretMovement::{Left, LineEnd};
    for field_deleted in [false, true] {
        let story = vec![(
            vec![
                Part::Text("甲", false),
                Part::Pages(field_deleted),
                Part::Note(false),
                Part::Text("乙", false),
            ],
            false,
        )];
        let go = |movement| Key::Move(movement, false);
        let keys = [go(LineEnd), go(Left), go(Left), Key::Delete, Key::Type("X")];
        check_keys(&story, &keys);
        let mut editor = open_story(&story, false);
        for &key in &keys {
            strike(&mut editor, key);
        }
        let want = if field_deleted { "甲X乙" } else { "甲#X乙" };
        assert_eq!(shown_text(&editor).0, want);
        // All Markup, where the deleted field shows its value too.
        editor
            .0
            .set_revision_display(true, false, Default::default())
            .unwrap();
        editor.press(LineEnd, false);
        editor.type_text("Z");
        assert_eq!(shown_text(&editor).0, format!("{want}Z"));
    }
}

#[test]
fn a_mark_counts_the_same_whatever_number_it_shows() {
    use CaretMovement::{Left, LineEnd, LineStart, Right};
    let go = |movement| Key::Move(movement, false);
    let mut notes = vec![Part::Note(true), Part::Text("ab", false)];
    notes.extend((0..9).map(|_| Part::Note(false)));
    notes.push(Part::Text("cdef", false));
    let story = vec![(notes, false)];
    check_keys(
        &story,
        &[go(LineEnd), go(Left), Key::Type("X"), Key::Backspace],
    );
    let mut keys = vec![go(LineStart)];
    keys.extend([go(Right); 12]);
    keys.extend([Key::Type("X"), Key::Backspace, Key::Backspace, Key::Delete]);
    check_keys(&story, &keys);
}

/// Deleting a note after joining a page count behind it leaves the caret
/// between them, not the page count selected.
/// A key that deletes a note's mark leaves the page count beside it alone:
/// it is the next press that selects the page count.
#[test]
fn deleting_a_note_leaves_the_caret_beside_a_page_count() {
    use CaretMovement::{Left, LineEnd, LineStart};
    let (pages, note) = (Part::Pages(false), Part::Note(false));
    for (parts, moves, key) in [
        (
            [note.clone(), pages.clone()],
            vec![LineEnd, Left],
            Key::Backspace,
        ),
        ([note.clone(), pages.clone()], vec![LineStart], Key::Delete),
        ([pages, note], vec![LineEnd], Key::Backspace),
    ] {
        let story = vec![(parts.to_vec(), false)];
        let mut editor = open_story(&story, true);
        editor.at(TextPosition::default());
        for movement in moves {
            editor.press(movement, false);
        }
        strike(&mut editor, key);
        let (text, anchor, focus) = shown_text(&editor);
        assert_eq!(text, "#", "{key:?} in {story:?}");
        assert_eq!(anchor, focus, "{key:?} in {story:?}");
    }
}

/// One command with a count stops at the page number it selects, as it does
/// with the caret beside one.
#[test]
fn several_deletes_stop_at_a_page_count() {
    for recording in [false, true] {
        for count in [2, 3, 4] {
            let parts = [
                Part::Note(false),
                Part::Pages(false),
                Part::Text("ab", false),
            ];
            let mut editor = open_story(&vec![(parts.to_vec(), false)], true);
            if recording {
                editor.0.set_change_tracking(true, "B").unwrap();
            }
            editor.at(TextPosition::default());
            editor.press(CaretMovement::LineStart, false);
            let at = editor.0.selection_range().unwrap().focus;
            editor
                .0
                .delete_text(at.paragraph, at.offset, false, count, usize::MAX)
                .unwrap();
            let (text, anchor, focus) = shown_text(&editor);
            assert!(text.ends_with("#ab"), "{count} {recording}: {text}");
            assert_ne!(anchor, focus, "{count} {recording}: {text}");
        }
    }
}

proptest! {
    #![proptest_config(ProptestConfig {
        cases: 48,
        failure_persistence: None,
        ..ProptestConfig::default()
    })]

    #[test]
    fn keys_in_the_final_view_do_what_they_do_in_the_document_it_shows(
        story in story(),
        keys in prop::collection::vec(key(), 1..25),
    ) {
        check_keys(&story, &keys);
    }
}

const GONE: &str = r#"w:id="7" w:author="A" w:date="2026-01-01T00:00:00Z""#;

fn saved_body(editor: &Editor) -> String {
    let body = std::cell::RefCell::new(String::new());
    with_document(&editor.0.export_docx().unwrap(), |xml| {
        *body.borrow_mut() = xml[xml.find("<w:body>").unwrap()..].to_string();
        xml.to_string()
    });
    body.into_inner()
}

#[test]
fn a_deleted_ruby_stays_through_edits_beside_it() {
    for text in ["w:t", "w:delText"] {
        let ruby = format!(
            r#"<w:del {GONE}><w:r><w:ruby><w:rubyPr><w:rubyAlign w:val="distributeSpace"/><w:hps w:val="10"/><w:hpsRaise w:val="18"/><w:hpsBaseText w:val="21"/><w:lid w:val="ja-JP"/></w:rubyPr><w:rt><w:r><{text}>じ</{text}></w:r></w:rt><w:rubyBase><w:r><{text}>字</{text}></w:r></w:rubyBase></w:ruby></w:r></w:del>"#
        );
        let body = format!("<w:p><w:r><w:t>cde</w:t></w:r>{ruby}<w:r><w:t>丙丁</w:t></w:r></w:p>");
        for view in [View::All, View::Final] {
            for edit in ["type", "enter", "delete"] {
                // As a host opens it: the XML is not built before the edit.
                let mut editor = Editor(open_bytes(&package(&body)), 0);
                (editor.0)
                    .set_revision_display(view == View::All, false, Default::default())
                    .unwrap();
                editor.0.repaint_all().unwrap();
                editor.1 = editor.0.history_len();
                editor.at(TextPosition::new(0, 1));
                let before = saved_body(&editor);
                match edit {
                    "type" => editor.type_text("X"),
                    "enter" => editor.enter(),
                    _ => editor.delete(true),
                }
                let after = saved_body(&editor);
                assert!(
                    after.contains("<w:del w:id=\"7\"") && after.matches("<w:ruby>").count() == 1,
                    "{edit} in {view:?}: {after}"
                );
                // The deletion holds the guide as well as the base.
                let (deleted, _) = after.split_once("</w:del>").unwrap();
                for held in ["<w:ruby>", "じ", "字"] {
                    assert!(deleted.contains(held), "{edit} in {view:?}: {after}");
                }
                editor.undo_all();
                assert_eq!(saved_body(&editor), before, "undo of {edit}");
            }
        }
    }
}
