//! What an edit does to a document whose view hides part of it, read from
//! the XML it saves.
//!
//! Each step puts a selection somewhere, makes one edit, and compares the
//! characters in the saved XML with the ones there before: the characters the
//! view shows inside the selection go (or are marked deleted), what is typed
//! is there, and every other character is as it was. Which characters a
//! selection holds is counted here from the XML as well, so nothing here
//! shares the editor's idea of an offset.

mod common;
mod saved_xml;

use common::open_bytes;
use jade_docx_editor::commands::snapshot_edit::{package_edit_command, PackageEditCaret};
use jade_docx_editor::word_document::WordDocument;
use jade_docx_editor::Options;
use jade_docx_headless_api::{HeadlessChangeCaseMode, HeadlessCommand, HeadlessFieldKind};
use jade_docx_layout::selection::{CaretMovement, SelectionRange, TextPosition};
use jade_docx_native_render::NativeDocument;
use proptest::prelude::*;
use saved_xml::{package, paragraphs, show, Atom, Kind, Paragraph, Piece, Place, State};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum View {
    All,
    Final,
    Original,
}

impl View {
    fn shows(self, atom: &Atom) -> bool {
        !atom.hidden
            && match self {
                View::All => true,
                View::Final => !atom.deleted,
                View::Original => atom.inserted.is_none() || atom.deleted,
            }
    }
}

/// One step. The numbers pick a place, whatever the document is by then.
#[derive(Clone, Copy, Debug)]
enum Step {
    /// Puts the selection's ends on two characters of one paragraph, or of
    /// two next to each other.
    Select(u16, u16, u16, bool),
    Caret(u16, u16),
    Move(CaretMovement, bool),
    Type(&'static str),
    /// Text, and with `true` a page field after it, put in the saved package
    /// by a host, which then hands the package back.
    Paste(&'static str, bool),
    Backspace,
    Delete,
    Enter,
    Bold,
    UpperCase,
    Replace(&'static str, &'static str),
    Undo,
    Redo,
    Show(View),
}

struct Editor {
    document: NativeDocument,
    view: View,
    recording: bool,
    opened: usize,
    /// Whether the last step typed.
    typing: bool,
}

/// The document of one moment: its characters in a row, and where each
/// paragraph starts.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Saved {
    atoms: Vec<Atom>,
    starts: Vec<usize>,
}

impl Saved {
    fn index(&self, at: TextPosition) -> usize {
        let start = self.starts[at.paragraph];
        let end = self
            .starts
            .get(at.paragraph + 1)
            .map_or(self.atoms.len(), |next| next - 1);
        let mut offset = 0;
        let mut index = start;
        while index < end && offset < at.offset {
            offset += self.atoms[index].len;
            index += 1;
        }
        assert_eq!(offset, at.offset, "{at:?} is inside a character");
        index
    }

    /// Whether `view` shows the story paragraph `index` is in: a note or a
    /// text box goes with its place in the text.
    fn draws(&self, index: usize, view: View) -> bool {
        let story = &self.atoms[self.starts[index]].story;
        (self.atoms.iter())
            .filter(|atom| matches!(atom.kind, Kind::Note | Kind::Object))
            .all(|atom| story.as_ref() != Some(&atom.text) || view.shows(atom))
    }

    /// The field whose result a character of `story` put at `at` is part of.
    fn field_at(&self, at: usize, story: &Option<String>) -> Option<String> {
        let of_story = |atom: &&Atom| atom.story == *story;
        field_at(
            (self.atoms.iter().filter(of_story)).map(|atom| atom.field.as_ref()),
            self.atoms[..at].iter().filter(of_story).count(),
        )
    }

    fn position(&self, index: usize) -> TextPosition {
        let paragraph = self.starts.partition_point(|&start| start <= index) - 1;
        let offset = self.atoms[self.starts[paragraph]..index]
            .iter()
            .map(|atom| atom.len)
            .sum();
        TextPosition::new(paragraph, offset)
    }
}

impl Editor {
    fn open(paragraphs: &[Paragraph], place: Place, view: View, recording: bool) -> Self {
        let mut document = open_bytes(&package(paragraphs, place));
        document.ensure_roundtrip_xml().unwrap();
        if recording {
            document.set_change_tracking(true, "B").unwrap();
        }
        document.set_formatting_marks(false).unwrap();
        let mut editor = Self {
            opened: document.history_len(),
            document,
            view: View::All,
            recording,
            typing: false,
        };
        editor.show(view);
        editor
    }

    fn show(&mut self, view: View) {
        self.document
            .set_revision_display(
                view == View::All,
                view == View::Original,
                Default::default(),
            )
            .unwrap();
        self.document.repaint_all().unwrap();
        self.view = view;
    }

    fn saved(&self) -> Saved {
        let mut atoms = Vec::new();
        let mut starts = Vec::new();
        for paragraph in paragraphs(&self.document.export_docx().unwrap()) {
            starts.push(atoms.len());
            atoms.extend(paragraph);
        }
        Saved { atoms, starts }
    }

    fn selection(&self) -> SelectionRange {
        self.document.selection_range().unwrap_or_default()
    }

    fn select(&mut self, anchor: TextPosition, focus: TextPosition) {
        self.document
            .set_selection_range(Some(SelectionRange::new(anchor, focus)));
    }

    fn press(&mut self, movement: CaretMovement, extend: bool) {
        let mut manager = self.document.renderer().selection_manager().clone();
        let before = self.selection();
        let (range, _) = manager.navigate(Some(before), movement, extend, None);
        // As the editor does with a key.
        let document = self.document.word_document();
        let range = document.navigated_outside_units(range, Some(before));
        self.document.set_selection_range(Some(range));
    }

    fn type_text(&mut self, text: &str) {
        let (start, end) = self.selection().normalized();
        self.document
            .apply_command(
                HeadlessCommand::ReplaceRange {
                    start_paragraph: start.paragraph,
                    start_offset: start.offset,
                    end_paragraph: end.paragraph,
                    end_offset: end.offset,
                    text: text.into(),
                },
                false,
            )
            .unwrap();
    }

    /// What a host does to paste: it edits the package the document saves,
    /// and gives it back with the paragraph the edit ended in. The host here
    /// is another editor of that package. `None` where a host cannot edit.
    fn paste(&mut self, text: &str, field: bool) -> Option<Result<(), String>> {
        let bytes = self.document.export_docx().unwrap();
        let mut host = Self {
            document: open_bytes(&bytes),
            view: self.view,
            recording: false,
            opened: 0,
            typing: false,
        };
        host.document.ensure_roundtrip_xml().unwrap();
        host.document.set_formatting_marks(false).unwrap();
        host.show(self.view);
        let (start, end) = self.selection().normalized();
        host.select(start, end);
        host.type_text(text);
        if field {
            let at = host.selection().focus;
            let field = HeadlessCommand::InsertField {
                start_paragraph: at.paragraph,
                start_offset: at.offset,
                end_paragraph: at.paragraph,
                end_offset: at.offset,
                kind: HeadlessFieldKind::Page,
                cached_text: "77".into(),
            };
            // The body alone takes one this way.
            if host.document.apply_command(field, false).is_ok() {
                // After it, as it shows: these documents have one page.
                let after = TextPosition::new(at.paragraph, at.offset + 1);
                host.select(after, after);
            }
        }
        let caret = host.selection();
        // Typing beside a deletion that shows goes past it. A host puts what it
        // pastes at the caret.
        let behind = |editor: &Self, at: TextPosition| {
            let document = editor.document.word_document();
            document.rendered_paragraph_len(at.paragraph) - at.offset
        };
        if behind(&host, caret.focus) != behind(self, end) {
            return None;
        }
        let edited = host.document.export_docx().unwrap();
        host.document.ensure_roundtrip_xml().unwrap();
        let place = (host.document.word_document()).package_position(caret.focus)?;
        let options = Options::default();
        let load = WordDocument::load(&edited, &options);
        let replacement = futures::executor::block_on(load).unwrap();
        let Some(place) = replacement.place_after_edit(&place, 0) else {
            return Some(Err("no place for the caret".into()));
        };
        let command = package_edit_command(
            bytes,
            (self.document.renderer()).resolved_text_box_heights_for_docx(),
            replacement.snapshot_for_replacement().unwrap(),
            Some(PackageEditCaret::Place(place)),
        );
        self.document.execute_command(command, false).unwrap();
        let at = self.document.word_document().position_of(place);
        self.select(at, at);
        Some(if self.saved() != host.saved() {
            Err("not the package given back".into())
        } else if self.selection() != caret {
            Err(format!("the caret belongs at {:?}", caret.focus))
        } else {
            Ok(())
        })
    }

    /// `count` is the code points in the character to delete.
    fn delete(&mut self, backwards: bool, count: usize) {
        let range = self.selection();
        if !range.is_collapsed() {
            return self.type_text("");
        }
        self.document
            .delete_text(
                range.focus.paragraph,
                range.focus.offset,
                backwards,
                count,
                usize::MAX,
            )
            .unwrap();
    }
}

/// Whether an edit of a selection around `atom` leaves it as it is.
fn stays(atom: &Atom, view: View) -> bool {
    atom.deleted || !view.shows(atom) || atom.kind == Kind::Number
}

/// What deleting `from..to` leaves.
fn without(saved: &Saved, from: usize, to: usize, view: View, recording: bool) -> Vec<Atom> {
    let mut atoms = saved.atoms.clone();
    let mut index = to;
    while index > from {
        index -= 1;
        let atom = &mut atoms[index];
        if stays(atom, view) {
            continue;
        }
        if recording && atom.inserted.as_deref() != Some("B") {
            atom.deleted = true;
        } else {
            // What is in a note or a text box goes with it.
            let gone = atoms.remove(index);
            if matches!(gone.kind, Kind::Note | Kind::Object) {
                atoms.retain(|atom| atom.story.as_ref() != Some(&gone.text));
            }
        }
    }
    atoms
}

type Key = (
    Kind,
    String,
    bool,
    Option<String>,
    bool,
    Option<String>,
    Option<String>,
);

/// What to compare of a character. The offsets of a note's mark change with
/// its number; a hidden or deleted mark between paragraphs that a deletion
/// joined goes with the paragraphs it was between, so only the others count.
/// Joining paragraphs moves the notes listed between them: story by story.
fn key(atoms: &[Atom], marks: bool) -> Vec<Key> {
    let mut atoms: Vec<&Atom> = atoms.iter().collect();
    atoms.sort_by(|a, b| a.story.cmp(&b.story));
    let results: Vec<String> = (atoms.iter())
        .filter(|atom| atom.kind != Kind::Mark)
        .filter_map(|atom| atom.field.clone())
        .collect();
    atoms
        .into_iter()
        .filter(|atom| marks || atom.kind != Kind::Mark || !atom.deleted && atom.inserted.is_none())
        .map(|atom| {
            (
                atom.kind.clone(),
                atom.text.clone(),
                atom.deleted,
                atom.inserted.clone(),
                atom.hidden,
                atom.ruby.clone(),
                // A result with no character left goes with its codes.
                (atom.field.clone()).filter(|field| results.contains(field)),
            )
        })
        .collect()
}

/// `atoms` with every change accepted, or rejected.
fn decided(atoms: &[Atom], accept: bool) -> Vec<Atom> {
    let stays = |atom: &&Atom| {
        if accept {
            !atom.deleted
        } else {
            atom.inserted.is_none()
        }
    };
    atoms
        .iter()
        .filter(stays)
        .cloned()
        .map(|atom| Atom {
            deleted: false,
            inserted: None,
            ..atom
        })
        .collect()
}

/// The field whose result a character put at `at` is part of. Beside a
/// result it is not in it.
fn field_at<'a>(mut fields: impl Iterator<Item = Option<&'a String>>, at: usize) -> Option<String> {
    let before = fields.nth(at.checked_sub(1)?)??;
    let after = fields.next()??;
    (before == after).then(|| after.clone())
}

/// Checks that `now` is `kept` with `typed` somewhere in it at or after
/// `from`, by `B` when recording, and no later than `to`.
fn assert_typed(
    kept: &[Atom],
    typed: &str,
    now: &[Atom],
    recording: bool,
    marks: bool,
    fields: &[Option<String>],
) -> Result<(), String> {
    use unicode_segmentation::UnicodeSegmentation;
    let typed: Vec<&str> = typed.graphemes(true).collect();
    let (kept, now) = (key(kept, marks), key(now, marks));
    if now.len() != kept.len() + typed.len() {
        return Err("another number of characters".into());
    }
    let author = recording.then(|| "B".to_string());
    for at in 0..=kept.len() {
        let new = &now[at..at + typed.len()];
        let beside = field_at(kept.iter().map(|key| key.6.as_ref()), at);
        if now[..at] == kept[..at]
            && now[at + typed.len()..] == kept[at..]
            && new.iter().zip(&typed).all(|(new, text)| {
                new.1 == *text
                    && !new.2
                    && new.3 == author
                    && !new.4
                    && new.5.is_none()
                    && (new.6 == beside || fields.contains(&new.6))
            })
        {
            return Ok(());
        }
    }
    Err("the characters kept, or those typed, are not as they should be".into())
}

fn run(paragraphs: &[Paragraph], place: Place, view: View, recording: bool, steps: &[Step]) {
    let mut editor = Editor::open(paragraphs, place, view, recording);
    let original = editor.saved();
    let count = editor.document.word_document().paragraph_count();
    assert_eq!(count, original.starts.len(), "{}", show(&original.atoms));
    let first = original.position(original.index(TextPosition::new(1, 0)));
    editor.select(first, first);
    let mut done = Vec::new();
    for &step in steps {
        let before = editor.saved();
        let selected = editor.selection();
        done.push(step);
        if let Err(problem) = take(&mut editor, &before, step) {
            panic!(
                "{problem}\nin {:?}, recording {recording}, {place:?}, after {done:?}\nbefore {}\nnow    {}\ncaret {:?}",
                editor.view,
                show(&before.atoms),
                show(&editor.saved().atoms),
                editor.selection(),
            );
        }
        editor.typing = match step {
            Step::Type(_) => true,
            // Typing goes on where Backspace leaves the caret.
            Step::Show(_) | Step::Backspace => editor.typing,
            // A step that does nothing leaves the typing going on.
            _ => editor.typing && editor.selection() == selected && editor.saved() == before,
        };
    }
    while editor.document.history_len() > editor.opened {
        editor.document.undo().unwrap();
    }
    let undone = editor.saved();
    assert!(
        undone == original,
        "undo of {done:?} in {view:?}, recording {recording}, {place:?}\nopened {}\nundone {}",
        show(&original.atoms),
        show(&undone.atoms)
    );
}

fn take(editor: &mut Editor, before: &Saved, step: Step) -> Result<(), String> {
    let (view, recording) = (editor.view, editor.recording);
    let range = editor.selection();
    let (start, end) = range.normalized();
    let (from, to) = (before.index(start), before.index(end));
    // The first and the last paragraph hold the story edited in; a selection
    // that runs out of it is another matter.
    let last = before.starts.len() - 1;
    let pick = |at: u16, of: usize| usize::from(at) % of.max(1);
    let unchanged = |editor: &Editor| {
        let now = editor.saved();
        (now == *before)
            .then_some(())
            .ok_or_else(|| "the document changed".to_string())
    };
    match step {
        // Nothing is left between the first and the last.
        Step::Select(..) | Step::Caret(..) if last < 2 => Ok(()),
        Step::Select(paragraph, a, b, on) => {
            let paragraph = 1 + pick(paragraph, last - 1);
            let next = if on && paragraph + 1 < last {
                paragraph + 1
            } else {
                paragraph
            };
            if !same_story(editor, paragraph, next) || !before.draws(paragraph, view) {
                return Ok(());
            }
            let bounds = |index: usize| {
                let start = before.starts[index];
                let end = before.starts[index + 1] - 1;
                (start, end - start + 1)
            };
            let ((start, len), (other, other_len)) = (bounds(paragraph), bounds(next));
            let at = before.position(start + pick(a, len));
            let to = before.position(other + pick(b, other_len));
            editor.select(at, to);
            check_selection(editor, before, view)
        }
        Step::Caret(paragraph, at) => {
            let paragraph = 1 + pick(paragraph, last - 1);
            if !before.draws(paragraph, view) {
                return Ok(());
            }
            let start = before.starts[paragraph];
            let len = before.starts[paragraph + 1] - start;
            let at = before.position(start + pick(at, len));
            editor.select(at, at);
            Ok(())
        }
        Step::Move(movement, extend) => {
            editor.press(movement, extend);
            let (start, end) = editor.selection().normalized();
            // Back into the story when it left it.
            if start.paragraph == 0
                || end.paragraph >= last
                || !same_story(editor, start.paragraph, end.paragraph)
            {
                let back = range.focus;
                editor.select(back, back);
            }
            check_selection(editor, before, view)
        }
        Step::Show(view) => {
            if !before.draws(start.paragraph, view) {
                return Ok(());
            }
            editor.show(view);
            unchanged(editor)
        }
        Step::Bold => {
            if from == to {
                return Ok(());
            }
            let bold = editor.document.apply_command(
                HeadlessCommand::ApplyBold {
                    start_paragraph: start.paragraph,
                    start_offset: start.offset,
                    end_paragraph: end.paragraph,
                    end_offset: end.offset,
                    enabled: true,
                },
                true,
            );
            // Marks and a note's own number alone are refused.
            if before.atoms[from..to]
                .iter()
                .any(|atom| !matches!(atom.kind, Kind::Mark | Kind::Number))
            {
                bold?;
            }
            unchanged(editor)
        }
        Step::UpperCase => {
            if from == to {
                return Ok(());
            }
            editor
                .document
                .apply_command(
                    HeadlessCommand::ChangeCase {
                        start_paragraph: start.paragraph,
                        start_offset: start.offset,
                        end_paragraph: end.paragraph,
                        end_offset: end.offset,
                        mode: HeadlessChangeCaseMode::Upper,
                    },
                    false,
                )
                .unwrap();
            let mut atoms = before.atoms.clone();
            for atom in &mut atoms[from..to] {
                if atom.kind == Kind::Text && !stays(atom, view) {
                    atom.text = atom.text.to_uppercase();
                }
            }
            let now = editor.saved();
            // Recorded, the text as it was is struck and the new text is put
            // in: accepting gives the one, and rejecting the other.
            let changed = key(&atoms, true) != key(&before.atoms, true);
            if recording && changed {
                for (accept, wanted) in [(true, &atoms), (false, &before.atoms)] {
                    if key(&decided(wanted, accept), true)
                        != key(&decided(&now.atoms, accept), true)
                    {
                        return Err(format!(
                            "not the case of the text shown, accepted {accept}\nwanted {}",
                            show(wanted)
                        ));
                    }
                }
                return Ok(());
            }
            if key(&atoms, true) != key(&now.atoms, true) {
                return Err(format!(
                    "not the case of the text shown\nwanted {}",
                    show(&atoms)
                ));
            }
            // The same characters stay selected.
            if editor.selection().normalized() != (start, end) {
                return Err(format!("{range:?} was selected"));
            }
            Ok(())
        }
        Step::Undo | Step::Redo => {
            let len = editor.document.history_len();
            if step_back(editor, step) {
                let back = if matches!(step, Step::Undo) {
                    Step::Redo
                } else {
                    Step::Undo
                };
                step_back(editor, back);
                assert_eq!(editor.document.history_len(), len);
                unchanged(editor)?;
                step_back(editor, step);
            }
            Ok(())
        }
        Step::Enter => {
            if from != to {
                return Ok(());
            }
            editor
                .document
                .insert_paragraph_break(start.paragraph, start.offset)
                .unwrap();
            let now = editor.saved();
            // The first half keeps no change of the mark it is split from.
            let text = |atoms: &[Atom]| {
                let mut atoms = atoms.to_vec();
                for atom in atoms.iter_mut().filter(|atom| atom.kind == Kind::Mark) {
                    atom.inserted = None;
                    atom.deleted = false;
                }
                key(&atoms, true)
            };
            // One more mark, and it shows where the caret was; a note's own
            // number stays in front of it. Recorded behind text that is struck
            // from the start of a field's result, it goes in front of the
            // field: an update of the field would take it out of the result.
            for at in 0..=before.atoms.len() {
                let mut with = before.atoms.clone();
                let mut mark = before.atoms[before.atoms.len() - 1].clone();
                mark.story.clone_from(&before.atoms[from].story);
                mark.field = before.field_at(at, &mark.story);
                let field = mark.field.clone();
                let is_struck_start = |atom: &Atom| {
                    recording
                        && at < from
                        && atom.deleted
                        && atom.field.is_some()
                        && atom.field != field
                };
                with.insert(at, mark);
                if text(&with) == text(&now.atoms)
                    && before.atoms[at.min(from)..at.max(from)].iter().all(|atom| {
                        !view.shows(atom)
                            || atom.len == 0
                            || atom.kind == Kind::Number
                            || is_struck_start(atom)
                    })
                {
                    return Ok(());
                }
            }
            Err("not one paragraph more".into())
        }
        Step::Type(text) => {
            editor.type_text(text);
            let kept = without(before, from, to, view, recording);
            let now = editor.saved();
            // It takes the place of the first or the last character selected,
            // in the result of a field that one is in.
            let first = before.field_at(from, &before.atoms[from].story);
            let last = (before.atoms[from..to].last()).and_then(|atom| atom.field.clone());
            // Text typed on, letter by letter, stays where it began.
            let typed_on = (from == to && editor.typing)
                .then(|| before.atoms[from.checked_sub(1)?].field.clone())
                .flatten();
            let fields = [first, last, typed_on];
            let marks = start.paragraph == end.paragraph;
            // Characters typed over themselves at either end may stay.
            let same = |held: &[Atom], typed: &str| {
                (held.iter()).all(|atom| atom.kind == Kind::Text && !stays(atom, view))
                    && held
                        .iter()
                        .map(|atom| atom.text.as_str())
                        .collect::<String>()
                        == typed
            };
            let ends = || (from..=to).flat_map(|a| (a..=to).map(move |b| (a, b)));
            let kept_ends = ends().any(|(a, b)| {
                let len = |held: &[Atom]| held.iter().map(|atom| atom.text.len()).sum::<usize>();
                let (head, tail) = (&before.atoms[from..a], &before.atoms[b..to]);
                let (head_len, tail_len) = (len(head), len(tail));
                let Some(end) = text
                    .len()
                    .checked_sub(tail_len)
                    .filter(|&end| end >= head_len)
                else {
                    return false;
                };
                let (Some(first), Some(typed), Some(last)) = (
                    text.get(..head_len),
                    text.get(head_len..end),
                    text.get(end..),
                ) else {
                    return false;
                };
                same(head, first) && same(tail, last) && {
                    let kept = without(before, a, b, view, recording);
                    assert_typed(&kept, typed, &now.atoms, recording, marks, &fields).is_ok()
                }
            });
            if !kept_ends {
                assert_typed(&kept, text, &now.atoms, recording, marks, &fields)
                    .map_err(|problem| format!("{problem}\nkept   {}", show(&kept)))?;
            }
            check_selection(editor, &now, view)
        }
        // A host does not paste into a document that records changes.
        Step::Paste(..) if recording => Ok(()),
        Step::Paste(text, field) => editor.paste(text, field).unwrap_or(Ok(())),
        Step::Backspace | Step::Delete => {
            let backwards = matches!(step, Step::Backspace);
            let (from, to) = if from == to {
                // The next character shown, past those the view hides and,
                // recording, those already deleted.
                let story = &before.atoms[from].story;
                let passed = |atom: &Atom| {
                    atom.story != *story
                        || !view.shows(atom)
                        || (recording && atom.deleted)
                        || (atom.len == 0 && atom.kind != Kind::Mark)
                        // A note's text starts after its own number.
                        || (atom.kind == Kind::Number && !backwards)
                };
                let mut at = from;
                loop {
                    let next = if backwards {
                        at.checked_sub(1)
                    } else {
                        Some(at)
                    };
                    let Some(atom) = next.and_then(|next| before.atoms.get(next)) else {
                        break (at, at);
                    };
                    let next = next.unwrap();
                    if !passed(atom) {
                        break (next, next + 1);
                    }
                    at = if backwards { next } else { next + 1 };
                }
            } else {
                (from, to)
            };
            let count = match before.atoms.get(from) {
                Some(atom) if from < to && atom.kind == Kind::Text => atom.text.chars().count(),
                _ => 1,
            };
            editor.delete(backwards, count);
            let now = editor.saved();
            let kept = without(before, from, to, view, recording);
            let marks = start.paragraph == end.paragraph;
            if key(&now.atoms, marks) == key(&kept, marks) {
                return check_selection(editor, &now, view);
            }
            let one = range.is_collapsed();
            // Right at a picture or a paragraph mark struck out as deleted,
            // the key takes it.
            if one && !recording {
                let mut without = before.atoms.clone();
                if matches!(without[from].kind, Kind::Object | Kind::Mark) && without[from].deleted
                {
                    without.remove(from);
                    if key(&now.atoms, true) == key(&without, true) {
                        return Ok(());
                    }
                }
            }
            // At the edge of its story, or on a field, which takes a first
            // press to select it.
            let edge = |atom: &Atom| {
                matches!(atom.kind, Kind::Mark | Kind::Field | Kind::Number) || atom.deleted
            };
            if one && before.atoms.get(from).is_none_or(edge) && now == *before {
                return Ok(());
            }
            Err(format!(
                "not the characters shown in {from}..{to}\nwanted {}\nnow    {}",
                show(&kept),
                show(&now.atoms)
            ))
        }
        Step::Replace(find, with) => {
            // Text the view shows in one paragraph, hidden text between.
            let mut kept = before.atoms.clone();
            let mut spans = Vec::new();
            for (paragraph, &start) in before.starts.iter().enumerate() {
                if !before.draws(paragraph, view) {
                    continue;
                }
                let end = before
                    .starts
                    .get(paragraph + 1)
                    .map_or(kept.len(), |&next| next)
                    - 1;
                let shown: Vec<usize> = (start..end).filter(|&at| view.shows(&kept[at])).collect();
                let mut at = 0;
                while at + find.chars().count() <= shown.len() {
                    let hit = &shown[at..at + find.chars().count()];
                    let text: String = hit
                        .iter()
                        .map(|&at| match kept[at].kind {
                            Kind::Text => kept[at].text.as_str(),
                            _ => "\u{fffc}",
                        })
                        .collect();
                    if text == find && hit.iter().any(|&at| !kept[at].deleted) {
                        spans.push((hit[0], hit[hit.len() - 1] + 1));
                        at += hit.len();
                    } else {
                        at += 1;
                    }
                }
            }
            let found = editor.document.replace_all(find, with, usize::MAX).unwrap();
            if found != spans.len() {
                return Err(format!("{found} replaced, not {}", spans.len()));
            }
            let now = editor.saved();
            for &(from, to) in spans.iter().rev() {
                let saved = Saved {
                    atoms: kept,
                    starts: before.starts.clone(),
                };
                let mut atoms = without(&saved, from, to, view, recording);
                let removed = saved.atoms.len() - atoms.len();
                let mut new = saved.atoms[from].clone();
                new.text = with.into();
                new.inserted = recording.then(|| "B".into());
                new.deleted = false;
                new.ruby = None;
                atoms.insert(to - removed, new);
                kept = atoms;
            }
            // Where in what is hidden the new text goes is not looked at.
            let visible = |atoms: &[Atom], shown: bool| {
                let atoms: Vec<Atom> = (atoms.iter())
                    .filter(|atom| {
                        (view.shows(atom) && !atom.deleted) == shown || atom.kind == Kind::Mark
                    })
                    .cloned()
                    .collect();
                key(&atoms, true)
            };
            if visible(&kept, true) != visible(&now.atoms, true)
                || visible(&kept, false) != visible(&now.atoms, false)
            {
                return Err(format!("replaced something else\nwanted {}", show(&kept)));
            }
            Ok(())
        }
    }
}

fn step_back(editor: &mut Editor, step: Step) -> bool {
    match step {
        Step::Undo if editor.document.history_len() > editor.opened => {
            editor.document.undo().unwrap();
            true
        }
        Step::Redo if editor.document.can_redo() => {
            editor.document.redo().unwrap();
            true
        }
        _ => false,
    }
}

fn same_story(editor: &Editor, a: usize, b: usize) -> bool {
    let model = editor.document.word_document();
    a == b || model.paragraph_story(a) == model.paragraph_story(b)
}

/// The text a selection copies is the text it shows.
fn check_selection(editor: &Editor, saved: &Saved, view: View) -> Result<(), String> {
    let (start, end) = editor.selection().normalized();
    let (from, to) = (saved.index(start), saved.index(end));
    if from == to {
        return Ok(());
    }
    let held = &saved.atoms[from..to];
    if held
        .iter()
        .any(|atom| !matches!(atom.kind, Kind::Text | Kind::Mark))
    {
        return Ok(());
    }
    let shown: String = (held.iter())
        .filter(|atom| view.shows(atom) && atom.kind == Kind::Text)
        .map(|atom| atom.text.as_str())
        .collect();
    let copied = editor.document.selected_text().unwrap_or_default();
    let plain = |text: &str| text.replace(['\n', '\r', '\u{b}'], "");
    (plain(&copied) == plain(&shown))
        .then_some(())
        .ok_or_else(|| format!("{copied:?} is selected, not {shown:?}"))
}

// ---- random documents and steps --------------------------------------------

fn text() -> impl Strategy<Value = &'static str> {
    prop::sample::select(vec![
        "甲",
        "乙丙",
        "ab",
        "c d",
        "one two",
        "丁。",
        "𠮷",
        "x",
        "東京 都",
        "e🙂f",
        "e\u{301}",
        "葛\u{e0100}",
    ])
}

fn piece(place: Place) -> impl Strategy<Value = (Piece, State)> {
    let state = prop::sample::select(vec![
        State::Plain,
        State::Plain,
        State::Plain,
        State::Deleted,
        State::Deleted,
        State::Inserted,
        State::InsertedThenDeleted,
    ]);
    let reference = prop::sample::select(vec!["第１条", "見o出", "別紙"]);
    let piece = prop_oneof![
        12 => text().prop_map(Piece::Text),
        2 => text().prop_map(Piece::Hidden),
        1 => Just(Piece::Tab),
        1 => Just(Piece::Break),
        2 => Just(match place {
            // A note's text cannot record the deletion of a ruby.
            Place::Footnote => Piece::Break,
            _ => Piece::Ruby("漢", "かん"),
        }),
        2 => Just(Piece::Picture),
        3 => Just(Piece::Page),
        1 => Just(Piece::SimplePage),
        1 => Just(Piece::NewPage),
        2 => Just(Piece::Date),
        // The others show the result it was saved with.
        1 => Just(match place {
            Place::Body | Place::Footnote => Piece::Equation,
            Place::Cell | Place::TextBox => Piece::Page,
        }),
        3 => reference.clone().prop_map(Piece::Reference),
        2 => reference.clone().prop_map(Piece::CutReference),
        1 => reference.prop_map(Piece::SimpleReference),
        2 => Just(match place {
            Place::Body | Place::Cell => Piece::Note,
            Place::TextBox | Place::Footnote => Piece::Tab,
        }),
    ];
    (piece, state)
}

fn document() -> impl Strategy<Value = (Vec<Paragraph>, Place)> {
    let place = prop::sample::select(vec![
        Place::Body,
        Place::Body,
        Place::Body,
        Place::Cell,
        Place::TextBox,
        Place::Footnote,
    ]);
    place.prop_flat_map(|place| {
        let mark = prop::sample::select(vec![
            State::Plain,
            State::Plain,
            State::Plain,
            State::Deleted,
            State::Inserted,
        ]);
        let paragraph = (prop::collection::vec(piece(place), 0..6), mark)
            .prop_map(|(pieces, mark)| Paragraph { pieces, mark });
        prop::collection::vec(paragraph, 1..5).prop_map(move |mut paragraphs| {
            // The last mark of a story ends it.
            paragraphs.last_mut().unwrap().mark = State::Plain;
            (paragraphs, place)
        })
    })
}

fn step() -> impl Strategy<Value = Step> {
    use CaretMovement::*;
    let movement = prop::sample::select(vec![
        Left, Right, Left, Right, WordLeft, WordRight, LineStart, LineEnd, Up, Down,
    ]);
    let view = prop::sample::select(vec![View::All, View::Final, View::Original]);
    prop_oneof![
        8 => (any::<u16>(), any::<u16>(), any::<u16>(), prop::bool::weighted(0.3))
            .prop_map(|(paragraph, a, b, on)| Step::Select(paragraph, a, b, on)),
        3 => (any::<u16>(), any::<u16>()).prop_map(|(paragraph, at)| Step::Caret(paragraph, at)),
        4 => (movement, prop::bool::weighted(0.4))
            .prop_map(|(movement, extend)| Step::Move(movement, extend)),
        4 => prop::sample::select(vec!["X", "日", "𠮷", "貼付𠮷", "yz "]).prop_map(Step::Type),
        2 => (text(), any::<bool>()).prop_map(|(text, field)| Step::Paste(text, field)),
        4 => Just(Step::Backspace),
        3 => Just(Step::Delete),
        1 => Just(Step::Enter),
        1 => Just(Step::Bold),
        1 => Just(Step::UpperCase),
        1 => prop::sample::select(vec![("ab", "R"), ("甲", "乙"), ("丙", "𠮷"), ("o", "0")])
            .prop_map(|(find, with)| Step::Replace(find, with)),
        1 => Just(Step::Undo),
        1 => Just(Step::Redo),
        1 => view.prop_map(Step::Show),
    ]
}

proptest! {
    #![proptest_config(ProptestConfig {
        cases: std::env::var("CASES").ok().and_then(|cases| cases.parse().ok()).unwrap_or(96),
        failure_persistence: None,
        ..ProptestConfig::default()
    })]

    #[test]
    fn an_edit_changes_the_characters_it_shows_and_no_others(
        (paragraphs, place) in document(),
        view in prop::sample::select(vec![View::All, View::Final, View::Original]),
        recording in any::<bool>(),
        steps in prop::collection::vec(step(), 1..14),
    ) {
        within_time_limit(move || run(&paragraphs, place, view, recording, &steps));
    }
}

/// Runs `case` on a thread of its own, so that one that never ends fails.
fn within_time_limit(case: impl FnOnce() + Send + 'static) {
    let (done, ended) = std::sync::mpsc::channel::<()>();
    let case = std::thread::spawn(move || {
        // Dropped when the case ends, by a panic too.
        let _done = done;
        case();
    });
    let ended = ended.recv_timeout(std::time::Duration::from_secs(60));
    if ended == Err(std::sync::mpsc::RecvTimeoutError::Timeout) {
        panic!("still running after a minute: an edit does not end");
    }
    if let Err(panic) = case.join() {
        std::panic::resume_unwind(panic);
    }
}

/// What `steps` make of the selection of atoms `from..to` of a paragraph with
/// `pieces`.
fn edited(
    pieces: Vec<(Piece, State)>,
    view: View,
    recording: bool,
    (from, to): (usize, usize),
    steps: &[Step],
) -> String {
    edited_paragraphs(
        &[plain(pieces)],
        Place::Body,
        view,
        recording,
        (from, to),
        steps,
    )
}

fn plain(pieces: Vec<(Piece, State)>) -> Paragraph {
    Paragraph {
        pieces,
        mark: State::Plain,
    }
}

/// What `steps` make of atoms `from..to` of `paragraphs`, of those after the
/// paragraph with the note reference in a note.
fn edited_paragraphs(
    paragraphs: &[Paragraph],
    place: Place,
    view: View,
    recording: bool,
    (from, to): (usize, usize),
    steps: &[Step],
) -> String {
    let mut editor = Editor::open(paragraphs, place, view, recording);
    let saved = editor.saved();
    let first = saved.starts[if matches!(place, Place::Body) { 1 } else { 2 }];
    editor.select(saved.position(first + from), saved.position(first + to));
    for &step in steps {
        let before = editor.saved();
        take(&mut editor, &before, step).unwrap();
    }
    let shown = show(&editor.saved().atoms);
    let story = shown
        .strip_prefix("始¶")
        .and_then(|rest| rest.strip_suffix("終¶"));
    story.expect("the paragraphs around it stay").to_string()
}

/// 甲乙丙[-long deletion-]丁戊己庚 with 丙丁 selected.
fn over_a_deletion(view: View, steps: &[Step]) -> String {
    edited(
        vec![
            (Piece::Text("甲乙丙"), State::Plain),
            (Piece::Text("消された長い条文"), State::Deleted),
            (Piece::Text("丁戊己庚"), State::Plain),
        ],
        view,
        false,
        (2, 12),
        steps,
    )
}

/// With a page field before the selection and a note mark first in it.
#[test]
fn an_edit_after_a_note_is_deleted_stays_behind_the_field_before_it() {
    let pieces = [
        Piece::Text("甲"),
        Piece::Page,
        Piece::Note,
        Piece::Text("乙"),
    ];
    let pieces = pieces.map(|piece| (piece, State::Plain)).to_vec();
    for (to, left) in [(3, "乙¶"), (4, "¶")] {
        for first in [Step::Backspace, Step::Delete] {
            let steps = [first, Step::Type("X")];
            let now = edited(pieces.clone(), View::Final, false, (2, to), &steps);
            assert_eq!(now, format!("甲{{PAGE}}X{left}"), "{first:?}");
        }
    }
}

#[test]
fn an_edit_after_a_selection_is_deleted_is_where_the_selection_was() {
    for (then, want) in [
        (Step::Type("X"), "甲乙[- 消された長い条文]X戊己庚¶"),
        (Step::Backspace, "甲[- 消された長い条文]戊己庚¶"),
        (Step::Delete, "甲乙[- 消された長い条文]己庚¶"),
    ] {
        for first in [Step::Backspace, Step::Delete] {
            assert_eq!(over_a_deletion(View::Final, &[first, then]), want);
        }
    }
}

/// `piece` with `state` between "ab" and "cd".
fn between(piece: Piece, state: State) -> Vec<(Piece, State)> {
    vec![
        (Piece::Text("ab"), State::Plain),
        (piece, state),
        (Piece::Text("cd"), State::Plain),
    ]
}

#[test]
fn what_is_deleted_in_a_selection_stays_deleted() {
    for (piece, stays) in [
        (Piece::Text("x"), "a[- x]d¶"),
        (Piece::Picture, "a[- <picture 1>]d¶"),
        (Piece::Note, "a[- <note 1>]d¶#注¶"),
        (Piece::Ruby("漢", "かん"), "a[- 漢(かん)]d¶"),
        (Piece::Page, "a[- {PAGE}]d¶"),
    ] {
        for view in [View::All, View::Final] {
            for step in [Step::Backspace, Step::Delete] {
                let pieces = between(piece, State::Deleted);
                let left = edited(pieces, view, false, (1, 4), &[step]);
                assert_eq!(left, stays, "{view:?} {step:?}");
            }
        }
    }
}

/// Word's Backspace after a field selects it, and the next one deletes it.
#[test]
fn backspace_beside_a_page_field_takes_the_field() {
    for (selected, keys, left) in [
        ((2, 3), 1, "abcd¶"),
        ((3, 3), 1, "ab{PAGE}cd¶"),
        ((3, 3), 2, "abcd¶"),
        ((3, 3), 3, "acd¶"),
    ] {
        let keys = vec![Step::Backspace; keys];
        let pieces = between(Piece::Page, State::Plain);
        assert_eq!(edited(pieces, View::Final, false, selected, &keys), left);
    }
}

#[test]
fn text_typed_in_a_paragraph_made_after_hidden_text_shows() {
    let pieces = vec![(Piece::Hidden("甲"), State::Plain)];
    let steps = [Step::Enter, Step::Type("X")];
    let typed = edited(pieces, View::All, false, (1, 1), &steps);
    assert_eq!(typed, "[h 甲]¶X¶");
}

/// The text after a replaced word that has a phonetic guide does not lend the
/// typed text its formatting.
#[test]
fn text_typed_over_a_ruby_before_hidden_text_shows() {
    let pieces = vec![
        (Piece::Ruby("漢", "かん"), State::Plain),
        (Piece::Hidden("甲"), State::Plain),
        (Piece::Text("ab"), State::Plain),
    ];
    let typed = edited(pieces, View::Final, false, (0, 1), &[Step::Type("X")]);
    assert_eq!(typed, "X[h 甲]ab¶");
}

#[test]
fn deleting_the_mark_behind_a_picture_leaves_the_picture() {
    for piece in [Piece::Picture, Piece::Page] {
        let paragraphs = [
            plain(vec![(piece, State::Plain)]),
            plain(vec![(Piece::Text("ab"), State::Plain)]),
        ];
        let before = edited_paragraphs(&paragraphs, Place::Body, View::Final, false, (1, 2), &[]);
        let steps = [Step::Backspace];
        let after = edited_paragraphs(&paragraphs, Place::Body, View::Final, false, (1, 2), &steps);
        assert_eq!(after, before.replacen('¶', "", 1));
    }
}

/// Recorded, the caret stays after the picture as well.
#[test]
fn text_typed_after_striking_the_mark_behind_a_picture_goes_after_it() {
    for step in [Step::Backspace, Step::Delete] {
        let paragraphs = [
            plain(vec![(Piece::Picture, State::Plain)]),
            plain(vec![(Piece::Text("ab"), State::Plain)]),
        ];
        let steps = [step, Step::Type("X")];
        let after = edited_paragraphs(&paragraphs, Place::Body, View::All, true, (1, 2), &steps);
        assert_eq!(after, "<picture 1>[+B X][- ¶]ab¶");
    }
}

/// Struck marks alone leave a key nothing to do.
#[test]
fn a_key_on_struck_marks_alone_changes_nothing() {
    let struck = Paragraph {
        pieces: vec![(Piece::Text("ab"), State::Plain)],
        mark: State::Deleted,
    };
    let paragraphs = [struck, plain(vec![(Piece::Text("cd"), State::Plain)])];
    for (step, left) in [
        (Step::Backspace, "ab[- ¶]cd¶"),
        (Step::Delete, "ab[- ¶]cd¶"),
    ] {
        let after = edited_paragraphs(&paragraphs, Place::Body, View::All, true, (2, 3), &[step]);
        assert_eq!(after, left);
    }
}

/// What takes no offset in the model is told apart from what is beside it.
#[test]
fn text_typed_over_a_deleted_object_goes_beside_it() {
    for (piece, left) in [
        (Piece::Page, "{PAGE}[- {PAGE}]X¶"),
        (Piece::Picture, "{PAGE}[- <picture 1>]X¶"),
    ] {
        let pieces = vec![(Piece::Page, State::Plain), (piece, State::Deleted)];
        let steps = [Step::Type("X")];
        assert_eq!(edited(pieces, View::All, false, (1, 2), &steps), left);
    }
}

#[test]
fn text_typed_over_a_ruby_or_an_insertion_stays_behind_the_field_before_it() {
    let ruby = (Piece::Ruby("漢", "かん"), State::Plain);
    for replaced in [ruby, (Piece::Text("甲"), State::Inserted)] {
        let pieces = vec![
            (Piece::Note, State::Deleted),
            (Piece::Page, State::Plain),
            replaced,
            (Piece::Text("乙"), State::Plain),
        ];
        let steps = [Step::Type("X")];
        assert_eq!(
            edited(pieces, View::Final, false, (2, 3), &steps),
            "[- <note 1>]{PAGE}X乙¶#注¶"
        );
    }
}

#[test]
fn enter_after_what_opens_a_paragraph_leaves_it_there() {
    for (caret, left) in [
        (0, "¶{PAGE}<picture 1><note 1>乙¶#注¶"),
        (1, "{PAGE}¶<picture 1><note 1>乙¶#注¶"),
        (2, "{PAGE}<picture 1>¶<note 1>乙¶#注¶"),
        (3, "{PAGE}<picture 1><note 1>¶#注¶乙¶"),
    ] {
        let pieces = [Piece::Page, Piece::Picture, Piece::Note, Piece::Text("乙")];
        let pieces = pieces.map(|piece| (piece, State::Plain)).to_vec();
        let steps = [Step::Enter];
        assert_eq!(
            edited(pieces, View::Final, false, (caret, caret), &steps),
            left
        );
    }
}

#[test]
fn a_find_leaves_a_deleted_text_box_alone() {
    let boxed = plain(vec![(Piece::Text("one"), State::Plain)]);
    let mut editor = Editor::open(&[boxed], Place::TextBox, View::Final, true);
    editor.select(TextPosition::new(1, 0), TextPosition::new(1, 0));
    let before = editor.saved();
    take(&mut editor, &before, Step::Delete).unwrap();
    assert_eq!(editor.document.replace_all("o", "0", 9).unwrap(), 0);
}

#[test]
fn changing_case_leaves_hidden_text_alone() {
    let pieces = between(Piece::Text("gone"), State::Deleted);
    let changed = edited(pieces, View::Final, false, (1, 7), &[Step::UpperCase]);
    assert_eq!(changed, "aB[- gone]Cd¶");
}

/// `take` checks that the characters stay selected.
#[test]
fn changing_the_case_of_text_without_one_keeps_it_selected() {
    let pieces = vec![
        (Piece::Text("甲"), State::Inserted),
        (Piece::Page, State::InsertedThenDeleted),
    ];
    let same = edited(pieces, View::All, true, (0, 1), &[Step::UpperCase]);
    assert_eq!(same, "[+A 甲][-+A {PAGE}]¶");
}

#[test]
fn the_caret_after_a_recorded_change_of_case_is_behind_the_text() {
    let end = (Piece::Text("終。"), State::Plain);
    for beside in [
        (Piece::Ruby("漢", "かん"), State::Plain),
        (Piece::Page, State::Plain),
        (Piece::Page, State::Deleted),
    ] {
        let pieces = vec![(Piece::Text("cd"), State::Plain), beside, end];
        let paragraphs = [plain(pieces)];
        // Behind the ruby or page number, and behind the text after it.
        for to in [3, 4] {
            let mut editor = Editor::open(&paragraphs, Place::Body, View::All, true);
            let before = editor.saved();
            let first = before.starts[1];
            editor.select(before.position(first), before.position(first + to));
            take(&mut editor, &before, Step::UpperCase).unwrap();
            // The two letters as they were stay in front, struck out.
            let caret = editor.saved().index(editor.selection().focus);
            assert_eq!(caret, first + 2 + to, "{paragraphs:?}");
        }
    }
}

/// One command with a count, over `x`, which is struck already.
#[test]
fn several_deletes_over_struck_text_stop_at_a_page_number() {
    let (struck, page) = (
        (Piece::Text("x"), State::Deleted),
        (Piece::Page, State::Plain),
    );
    let text = |text| (Piece::Text(text), State::Plain);
    for (pieces, backward, left) in [
        (
            [text("a"), struck, page, text("bc")],
            false,
            "[- ax]{PAGE}bc¶",
        ),
        (
            [text("bc"), page, struck, text("a")],
            true,
            "bc{PAGE}[- xa]¶",
        ),
    ] {
        let mut editor = Editor::open(&[plain(pieces.to_vec())], Place::Body, View::All, true);
        let end = editor
            .document
            .word_document()
            .rendered_paragraph_text(1)
            .len();
        let at = TextPosition::new(1, if backward { end } else { 0 });
        editor.select(at, at);
        let document = &mut editor.document;
        document
            .delete_text(1, at.offset, backward, 3, usize::MAX)
            .unwrap();
        assert!(!editor.selection().is_collapsed());
        assert_eq!(show(&editor.saved().atoms), format!("始¶{left}終¶"));
    }
}

/// From behind the first character of one paragraph to behind the first of
/// the next.
#[test]
fn a_cut_into_a_ruby_or_reference_leaves_its_rest_as_it_was() {
    let (text, ruby) = (Piece::Text("ab"), Piece::Ruby("漢字", "かん"));
    let other_ruby = Piece::Ruby("東京", "とう");
    let reference = Piece::SimpleReference("参照");
    for (first, last, step, left) in [
        (text, ruby, Step::Backspace, "a字(かん)¶"),
        (text, ruby, Step::Type("X"), "aX字(かん)¶"),
        (other_ruby, ruby, Step::Backspace, "東(とう)字(かん)¶"),
        (text, reference, Step::Backspace, r"a{REF _Ref1 \h|照}¶"),
        (text, reference, Step::Type("X"), r"aX{REF _Ref1 \h|照}¶"),
    ] {
        let paragraphs = [first, last].map(|piece| plain(vec![(piece, State::Plain)]));
        let mut editor = Editor::open(&paragraphs, Place::Body, View::All, false);
        let before = editor.saved();
        let ends = [1, 2].map(|paragraph| before.position(before.starts[paragraph] + 1));
        editor.select(ends[0], ends[1]);
        take(&mut editor, &before, step).unwrap();
        let shown = show(&editor.saved().atoms);
        assert_eq!(shown, format!("始¶{left}終¶"));
        common::with_document(&editor.document.export_docx().unwrap(), |xml| {
            let rubies = xml.matches("<w:ruby>").count();
            assert_eq!(rubies, left.matches('(').count(), "{xml}");
            assert!(!xml.contains("w:dirty"), "{xml}");
            xml.to_string()
        });
    }
}

/// Each is more bytes in the text of a run than it counts for in the XML.
#[test]
fn the_caret_after_a_recorded_change_of_case_is_behind_a_symbol() {
    for symbol in [
        "<w:noBreakHyphen/>",
        "<w:softHyphen/>",
        r#"<w:sym w:font="Wingdings" w:char="F0E0"/>"#,
    ] {
        let pieces = ["ab", "#12"].map(|text| (Piece::Text(text), State::Plain));
        let file = package(&[plain(pieces.to_vec())], Place::Body);
        let file = common::with_document(&file, |xml| {
            let run = format!("<w:r>{symbol}<w:t>12</w:t></w:r>");
            let at = xml.find("#12").unwrap();
            let start = xml[..at].rfind("<w:r>").unwrap();
            let end = at + xml[at..].find("</w:r>").unwrap() + "</w:r>".len();
            format!("{}{run}{}", &xml[..start], &xml[end..])
        });
        let mut document = open_bytes(&file);
        document.ensure_roundtrip_xml().unwrap();
        document.set_change_tracking(true, "B").unwrap();
        document.repaint_all().unwrap();
        let text = document.word_document().rendered_paragraph_text(1);
        let end = text.find("12").unwrap();
        let ends = [TextPosition::new(1, 0), TextPosition::new(1, end)];
        document.set_selection_range(Some(SelectionRange::new(ends[0], ends[1])));
        let upper = HeadlessCommand::ChangeCase {
            start_paragraph: 1,
            start_offset: 0,
            end_paragraph: 1,
            end_offset: end,
            mode: HeadlessChangeCaseMode::Upper,
        };
        document.apply_command(upper, false).unwrap();
        let text = document.word_document().rendered_paragraph_text(1);
        let caret = document.selection_range().unwrap().focus.offset;
        assert_eq!(text.get(caret..), Some("12"), "{symbol} in {text:?}");
    }
}

#[test]
fn text_typed_over_a_note_does_not_take_the_ruby_before_it() {
    let pieces = [Piece::Ruby("漢", "かん"), Piece::Picture, Piece::Note];
    let pieces = pieces.map(|piece| (piece, State::Plain)).to_vec();
    for (recording, left) in [
        (false, "漢(かん)<picture 1>X¶"),
        (true, "漢(かん)<picture 1>[- <note 1>][+B X]¶#注¶"),
    ] {
        let steps = [Step::Type("X")];
        let typed = edited(pieces.clone(), View::All, recording, (2, 3), &steps);
        assert_eq!(typed, left);
    }
}

#[test]
fn a_selection_over_hidden_insertions_keeps_them() {
    let paragraphs = [
        plain(vec![(Piece::Text("甲"), State::Plain)]),
        plain(vec![(Piece::Text("乙丙"), State::Inserted)]),
        plain(vec![(Piece::Text("丁戊"), State::Plain)]),
    ];
    for (selected, left) in [((2, 5), "甲¶[+A 乙丙]丁戊¶"), ((0, 6), "[+A 乙丙]戊¶")] {
        let steps = [Step::Backspace];
        let kept = edited_paragraphs(
            &paragraphs,
            Place::Body,
            View::Original,
            false,
            selected,
            &steps,
        );
        assert_eq!(kept, left);
    }
}

#[test]
fn delete_at_a_notes_number_takes_what_shows_after_it() {
    let struck = Paragraph {
        pieces: vec![],
        mark: State::Deleted,
    };
    let paragraphs = [struck, plain(vec![]), plain(vec![])];
    let steps = [Step::Delete];
    let left = edited_paragraphs(
        &paragraphs,
        Place::Footnote,
        View::Final,
        false,
        (0, 0),
        &steps,
    );
    assert_eq!(left, "本文<note 1>¶#[- ¶]¶");
}

#[test]
fn formatting_keeps_a_deleted_field_and_ruby() {
    let paragraph = plain(vec![
        (Piece::Text("甲"), State::Plain),
        (Piece::Ruby("漢", "かん"), State::InsertedThenDeleted),
        (Piece::Text("乙丙"), State::Inserted),
        // Last: the text of a note counts the field as nothing.
        (Piece::Page, State::Deleted),
    ]);
    for place in [Place::Body, Place::TextBox, Place::Footnote] {
        let paragraphs = std::slice::from_ref(&paragraph);
        let mut editor = Editor::open(paragraphs, place, View::Original, true);
        let before = editor.saved();
        let first = (before.atoms.iter()).position(|atom| atom.text == "甲");
        let first = first.expect("the paragraph's text");
        editor.select(before.position(first), before.position(first + 3));
        take(&mut editor, &before, Step::Bold).unwrap();
        assert!(
            show(&editor.saved().atoms).contains("甲[-+A 漢(かん)][+A 乙丙][- {PAGE}]¶"),
            "{place:?}: {}",
            show(&editor.saved().atoms)
        );
        let selected = editor.selection();
        editor.document.undo().unwrap();
        assert_eq!(editor.selection(), selected, "{place:?}");
    }
}

#[test]
fn text_after_a_hidden_text_box_is_the_text_edited() {
    let boxed = plain(vec![(Piece::Text("甲乙"), State::Plain)]);
    let mut editor = Editor::open(&[boxed], Place::TextBox, View::Final, true);
    let host = TextPosition::new(1, 0);
    editor.select(host, host);
    let after = TextPosition::new(3, 0);
    for step in [Step::Delete, Step::Type("X"), Step::Backspace] {
        let before = editor.saved();
        take(&mut editor, &before, step).unwrap();
        if matches!(step, Step::Delete) {
            editor.select(after, after);
            editor.press(CaretMovement::Right, false);
            assert_eq!(editor.selection().focus, TextPosition::new(3, 3));
        }
    }
}
/// Enter in front of a text box moves the box, and the field in it stays one.
#[test]
fn a_page_field_in_a_moved_text_box_can_be_replaced() {
    let pieces = vec![
        (Piece::Page, State::Plain),
        (Piece::Text("甲"), State::Plain),
    ];
    let mut editor = Editor::open(&[plain(pieces)], Place::TextBox, View::All, false);
    let saved = editor.saved();
    let host = saved.position(saved.starts[1]);
    editor.select(host, host);
    take(&mut editor, &saved, Step::Enter).unwrap();
    let saved = editor.saved();
    let field = saved.starts[3];
    editor.select(saved.position(field), saved.position(field + 1));
    editor.type_text("X");
    assert_eq!(show(&editor.saved().atoms), "始¶¶<box>¶X甲¶終¶");
}

/// The runs of the saved body, a `*` before each that is bold.
fn bold_runs(bytes: &[u8]) -> String {
    let package = zip::ZipArchive::new(std::io::Cursor::new(bytes));
    let mut xml = String::new();
    std::io::Read::read_to_string(
        &mut package.unwrap().by_name("word/document.xml").unwrap(),
        &mut xml,
    )
    .unwrap();
    let mut runs = String::new();
    for run in xml.replace("<w:r ", "<w:r>").split("<w:r>").skip(1) {
        let run = run.split("</w:r>").next().unwrap();
        if run.contains("<w:b/>") {
            runs.push('*');
        }
        runs.push(match run {
            _ if run.contains("w:fldChar") => '|',
            _ if run.contains("w:instrText") => 'i',
            _ if run.contains("w:drawing") => 'P',
            _ if run.contains("w:footnoteReference") => 'N',
            _ => 't',
        });
    }
    runs
}

/// A picture, a page field and a note mark have the model's offset on both
/// sides, and only the selection tells whether they are in it.
#[test]
fn formatting_covers_the_objects_selected_and_no_others() {
    for (piece, len, alone, beside) in [
        (Piece::Picture, 3, "t*Ptt", "tP*tt"),
        (Piece::Page, 1, "t*|*i*|*t*|tt", "t|i|t|*tt"),
        (Piece::Note, 1, "t*Ntt", "tN*tt"),
    ] {
        let paragraph = plain(vec![
            (piece, State::Plain),
            (Piece::Text("ab"), State::Plain),
        ]);
        for (from, to, wanted) in [(0, len, alone), (len, len + 2, beside)] {
            let mut editor = Editor::open(
                std::slice::from_ref(&paragraph),
                Place::Body,
                View::All,
                false,
            );
            let as_opened = bold_runs(&editor.document.export_docx().unwrap());
            let bold = HeadlessCommand::ApplyBold {
                start_paragraph: 1,
                start_offset: from,
                end_paragraph: 1,
                end_offset: to,
                enabled: true,
            };
            editor.document.apply_command(bold, true).unwrap();
            let runs = bold_runs(&editor.document.export_docx().unwrap());
            assert_eq!(runs, wanted, "{piece:?} {from}..{to}");
            editor.document.undo().unwrap();
            let undone = bold_runs(&editor.document.export_docx().unwrap());
            assert_eq!(undone, as_opened, "{piece:?} {from}..{to}");
        }
    }
}

/// Enter in the empty paragraph that Enter after bold text made keeps the
/// text typed next bold.
#[test]
fn text_typed_after_two_breaks_keeps_the_formatting() {
    let pieces = vec![(Piece::Text("ab"), State::Plain)];
    let mut editor = Editor::open(&[plain(pieces)], Place::Body, View::All, false);
    let bold = HeadlessCommand::ApplyBold {
        start_paragraph: 1,
        start_offset: 0,
        end_paragraph: 1,
        end_offset: 2,
        enabled: true,
    };
    editor.document.apply_command(bold, true).unwrap();
    let end = TextPosition::new(1, 2);
    editor.select(end, end);
    for step in [Step::Enter, Step::Enter, Step::Type("X")] {
        let before = editor.saved();
        take(&mut editor, &before, step).unwrap();
    }
    assert_eq!(bold_runs(&editor.document.export_docx().unwrap()), "t*t*tt");
}

/// A paste between fields whose shown value is shorter than the saved one:
/// the caret is right after what was pasted, and the next keys act there.
#[test]
fn a_paste_beside_fields_leaves_the_caret_after_it() {
    let paragraph = plain(vec![
        (Piece::Text("本契約第"), State::Plain),
        (Piece::Page, State::Plain),
        (Piece::Text("条は"), State::Plain),
        (Piece::Page, State::Plain),
        (Piece::Text("頁"), State::Plain),
    ]);
    // In document offsets, where each field counts the one digit it shows.
    for place in [Place::Body, Place::Cell, Place::TextBox] {
        for (at, left) in [
            (0, "日X本契約第{PAGE}条は{PAGE}頁¶"),
            (9, "本契約日X第{PAGE}条は{PAGE}頁¶"),
            (13, "本契約第{PAGE}日X条は{PAGE}頁¶"),
            (16, "本契約第{PAGE}条日Xは{PAGE}頁¶"),
            (20, "本契約第{PAGE}条は{PAGE}日X頁¶"),
        ] {
            for field in [false, true] {
                if field && place == Place::TextBox {
                    continue;
                }
                let paragraphs = std::slice::from_ref(&paragraph);
                let mut editor = Editor::open(paragraphs, place, View::All, false);
                let index = if place == Place::TextBox { 2 } else { 1 };
                let caret = TextPosition::new(index, at);
                editor.select(caret, caret);
                editor.paste("日𠮷", field).unwrap().unwrap();
                editor.document.undo().unwrap();
                assert_eq!(editor.selection().focus, caret, "{place:?}");
                editor.document.redo().unwrap();
                let mut steps = vec![Step::Backspace, Step::Type("X")];
                if field {
                    // The first press selects the field.
                    steps.insert(0, Step::Backspace);
                    steps.insert(0, Step::Backspace);
                }
                for step in steps {
                    let before = editor.saved();
                    take(&mut editor, &before, step).unwrap();
                }
                let shown = show(&editor.saved().atoms);
                assert!(shown.contains(left), "{place:?} {at} {field}: {shown}");
            }
        }
    }
}

const LINK: Piece = Piece::Reference("第１条");

/// The pieces of a paragraph, the atoms selected in it, and what steps make
/// of them.
type Edit<'a> = (&'a [(Piece, State)], (usize, usize), &'a [Step], &'a str);

/// Fields beside struck or hidden text, where the characters shown, the text
/// of the model and the runs saved count differently.
#[test]
fn an_edit_beside_struck_or_hidden_text_leaves_whole_fields() {
    use State::{Deleted, Plain};
    use Step::*;
    let cases: [(bool, Edit); 7] = [
        // The rest of a result goes with its codes once all of it is struck.
        (
            true,
            (
                &[(LINK, Plain)],
                (3, 3),
                &[Backspace, Backspace, Backspace],
                "{REF _Ref1 \\h|[- 第１条}]¶",
            ),
        ),
        (
            true,
            (
                &[(LINK, Plain)],
                (0, 0),
                &[Delete, Delete, Delete],
                "{REF _Ref1 \\h|[- 第１条}]¶",
            ),
        ),
        (
            true,
            (
                &[(Piece::SimpleReference("第１条"), Plain)],
                (3, 3),
                &[Backspace, Backspace, Backspace],
                "{REF _Ref1 \\h|[- 第１条}]¶",
            ),
        ),
        // Text typed over a page number stays in front of a struck reference.
        (
            true,
            (
                &[(Piece::Page, Plain), (LINK, Deleted)],
                (0, 1),
                &[Type("X")],
                "[- {PAGE}][+B X{REF _Ref1 \\h|][- 第１条}]¶",
            ),
        ),
        // Typed over text, hidden text and the start of a result: in front of
        // the reference.
        (
            false,
            (
                &[
                    (Piece::Text("甲"), Plain),
                    (Piece::Hidden("乙"), Plain),
                    (LINK, Plain),
                ],
                (0, 3),
                &[Type("X")],
                "X[h 乙{REF _Ref1 \\h|]１条}¶",
            ),
        ),
        // Hidden text struck with a page number.
        (
            true,
            (
                &[(Piece::Hidden("乙"), Plain), (Piece::Page, Plain)],
                (0, 2),
                &[Type("X")],
                "[h 乙][+B X][- {PAGE}]¶",
            ),
        ),
        // Typed over a note's mark, behind hidden text.
        (
            false,
            (
                &[(Piece::Hidden("乙"), Plain), (Piece::Note, Plain)],
                (1, 2),
                &[Type("X")],
                "[h 乙]X¶",
            ),
        ),
    ];
    for (recording, (pieces, selected, steps, left)) in cases {
        let now = edited(pieces.to_vec(), View::Final, recording, selected, steps);
        assert_eq!(now, left, "{pieces:?} {steps:?}");
    }
}

/// A break in a result and its removal leave pieces of one field that name it
/// differently.
#[test]
fn a_reference_split_and_joined_is_one_field() {
    use Step::*;
    let edited = |steps: &[Step], recording| {
        let steps = [&[Enter, Backspace], steps].concat();
        let pieces = vec![(LINK, State::Plain)];
        edited(pieces, View::Final, recording, (2, 2), &steps)
    };
    assert_eq!(edited(&[], false), "{REF _Ref1 \\h|第１条}¶");
    assert_eq!(
        edited(&[Delete, Type("X")], false),
        "{REF _Ref1 \\h|第１}X¶"
    );
    let struck = edited(&[Delete, Backspace, Backspace], true);
    assert_eq!(struck, "{REF _Ref1 \\h|[- 第１条}]¶");
}

#[test]
fn an_edit_in_a_note_beside_a_field_keeps_the_field_and_the_number() {
    use State::{Deleted, Inserted, Plain};
    use Step::*;
    let hidden = (Piece::Hidden("甲"), Plain);
    let cases: [Edit; 4] = [
        // The number is no text to replace.
        (&[(Piece::Page, Plain)], (1, 2), &[Type("X")], "#X¶"),
        // An emptied run in the middle of the result is written as `<w:r/>`,
        // which the next edit has no run for.
        (
            &[(Piece::Reference("見o出"), Inserted)],
            (2, 3),
            &[Replace("o", "0"), Backspace, Delete, Type("X")],
            "#{REF _Ref1 \\h|[+A 見}]X¶",
        ),
        // Enter left an empty run beside the number, and joining the
        // paragraphs paired every run with its neighbour.
        (
            &[(LINK, Deleted), hidden],
            (1, 1),
            &[Enter, Backspace],
            "#{REF _Ref1 \\h|[- 第１条}][h 甲]¶",
        ),
        (
            &[(LINK, Plain), hidden],
            (1, 1),
            &[Enter, Backspace],
            "#{REF _Ref1 \\h|第１条}[h 甲]¶",
        ),
    ];
    for (pieces, selected, steps, left) in cases {
        let now = edited_paragraphs(
            &[plain(pieces.to_vec())],
            Place::Footnote,
            View::All,
            false,
            selected,
            steps,
        );
        assert_eq!(now, format!("本文<note 1>¶{left}"), "{pieces:?} {steps:?}");
    }
}

/// Redoing a deletion in a note puts a copy of the document back. The next
/// undo took the note's text from the model, without its fields.
#[test]
fn undoing_a_redone_deletion_in_a_note_keeps_its_fields() {
    let mut editor = Editor::open(
        &[plain(vec![(Piece::Page, State::Deleted)])],
        Place::Footnote,
        View::All,
        true,
    );
    let saved = editor.saved();
    let first = saved.starts[2];
    editor.select(saved.position(first), saved.position(first + 2));
    editor.delete(true, 1);
    for _ in 0..2 {
        editor.document.undo().unwrap();
        assert_eq!(editor.saved(), saved);
        editor.document.redo().unwrap();
    }
}

/// A page number stands in a reference's result when it is pasted there.
#[test]
fn backspace_behind_a_page_number_in_a_result_takes_the_page_number() {
    use Step::*;
    let steps = [Paste("X", true), Backspace, Backspace, Show(View::Final)];
    let now = edited(
        vec![(LINK, State::Plain)],
        View::Final,
        false,
        (1, 1),
        &steps,
    );
    assert_eq!(now, "{REF _Ref1 \\h|第X１条}¶");
}

/// The page number the file was saved with is not the one shown, which is no
/// change since the package was exported.
#[test]
fn a_host_can_paste_where_a_saved_page_number_is_old() {
    let pieces = vec![
        (Piece::Page, State::Plain),
        (Piece::Text("甲"), State::Plain),
    ];
    let steps = [Step::Paste("X", false), Step::Undo, Step::Redo];
    let now = edited(pieces, View::Final, false, (2, 2), &steps);
    assert_eq!(now, "{PAGE}甲X¶");
}

#[test]
fn a_break_behind_struck_text_of_a_reference_goes_in_front_of_it() {
    let paragraph = plain(vec![(Piece::CutReference("別紙"), State::Plain)]);
    let steps = [
        Step::Type("貼付𠮷"),
        Step::Move(CaretMovement::Right, false),
        Step::Type("X"),
        Step::Select(0, 3636, 24454, false),
        Step::Delete,
        Step::Enter,
    ];
    for view in [View::All, View::Final, View::Original] {
        run(
            std::slice::from_ref(&paragraph),
            Place::Body,
            view,
            true,
            &steps,
        );
    }
}
