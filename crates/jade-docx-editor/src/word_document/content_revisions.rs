//! Edits that change text and objects in ways of their own (a case change, a
//! link over a selection, a table column, a heading moved in the outline),
//! recorded as Word records them: the content taken out in a `w:del`, the
//! content put in in a `w:ins`.
//!
//! These edits run as they do with nothing recorded, and the marks are then
//! worked out by comparing the stories before and after: rejecting them gives
//! the text before the edit, accepting them the text after it. The document is
//! read back from the marked XML, as a [`super::rewrite`] is.

use super::old_places::{KnownComments, OldPlaces};
use super::rewrite::{CaretAfter, XmlRewrite};
use super::*;
use std::collections::VecDeque;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::ops::Range;
use unicode_segmentation::UnicodeSegmentation;

/// The commands recorded by comparison, by [`crate::commands::Command::name`].
const COMPARED_COMMANDS: &[&str] = &[
    "add_repeating_section_item",
    "bibliography_style",
    "change_case",
    "choose_content_control_entry",
    "choose_form_entry",
    "convert_endnote_to_footnote",
    "convert_footnote_to_endnote",
    "convert_table_to_text",
    "convert_text_to_table",
    "delete_endnote",
    "delete_footnote",
    "delete_source",
    "delete_table_cell",
    "delete_table_column",
    "edit_field_code",
    "edit_source",
    "insert_bibliography",
    "insert_blank_page",
    "insert_building_block",
    "insert_caption",
    "insert_chart",
    "insert_citation",
    "insert_content_control",
    "insert_cover_page",
    "insert_equation",
    "insert_field",
    "insert_field_code",
    "insert_form_field",
    "insert_hyperlink",
    "insert_image",
    "insert_manual_table_of_contents",
    "insert_ole_object",
    "insert_page_number",
    "insert_positional_tab",
    "insert_shape",
    "insert_signature_line",
    "insert_table",
    "insert_table_cell",
    "insert_table_column",
    "insert_table_formula",
    "insert_text_box",
    "paste_nested_table",
    "remove_content_control",
    "remove_page_numbers",
    "remove_repeating_section_item",
    "remove_table_of_contents",
    "replace_equation",
    "replace_image",
    "replace_table_of_contents",
    "set_bibliography_style",
    "set_content_control_checked",
    "set_content_control_date",
    "set_content_control_picture",
    "set_content_control_text",
    "set_form_check_box",
    "set_form_text",
    "set_ruby",
    "show_content_control_placeholder",
    "sort_paragraphs",
    "sort_table",
    "unlink_fields",
    "update_bibliography",
    "update_endnote",
    "update_fields",
    "update_footnote",
    "update_index",
    "update_page_numbers",
    "update_table_of_authorities",
    "update_table_of_contents",
];

/// The names of the view's own edits recorded the same way. These run
/// [`WordDocument::recording_by_comparison`] themselves, as they hand the
/// selection back past the command.
#[allow(dead_code)]
const COMPARED_SESSIONS: &[&str] = &[
    "word_equation_edit",
    "word_insert_building_block",
    "word_insert_freeform",
    "word_insert_picture",
    "word_insert_smartart",
    "word_mark_citation",
    "word_move_heading_section",
    "word_move_outline_paragraphs",
    "word_replace_equation",
    "word_table_of_authorities",
    "word_update_authorities",
];

/// The stories' XML before an edit.
pub(crate) struct StoriesBefore {
    main: XmlElement,
    parts: HashMap<String, String>,
    comment_ids: HashSet<String>,
    /// The comments and what the file says about them in parts beside.
    comment_parts: Vec<(String, String)>,
    /// The first comment of the thread of each reply.
    replies: BTreeMap<String, String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Change {
    Inserted,
    Deleted,
}

/// How the pieces before an edit are matched with those after it.
#[derive(Clone, Copy)]
enum Pieces {
    /// Word by word, in the paragraph this is.
    OfParagraph(XmlNodeId),
    /// The ones in common at both ends of the paragraphs and tables of
    /// [`block_tokens`], all of what `is_last` is said of
    /// [`Recorder::ends_in_common`].
    OfBlocks { is_last: bool },
}

/// Where the caret is in the story after the edit: how much of the paragraph,
/// as [`run_content_len`] counts it, is in front of it.
#[derive(Clone, Copy)]
struct Caret {
    paragraph: XmlNodeId,
    offset: usize,
    /// The same once what the edit took out is back, marked as deleted.
    marked: Option<usize>,
}

/// The path of a story beside the body, if it is one, and its markers: the
/// element and what names it.
type PartMarkers = (Option<String>, HashSet<(String, String)>);

impl WordDocument {
    pub(crate) fn records_by_comparison(name: &str) -> bool {
        COMPARED_COMMANDS.contains(&name)
    }

    #[allow(dead_code)]
    pub(crate) fn records_session_by_comparison(name: &str) -> bool {
        COMPARED_SESSIONS.contains(&name)
    }

    pub(crate) fn stories(&mut self) -> Result<StoriesBefore, String> {
        Ok(StoriesBefore {
            main: self.current_raw_document()?.root().clone(),
            parts: self
                .compared_part_paths()
                .into_iter()
                .filter_map(|path| Some((path.clone(), self.read_xml_part_content(&path)?)))
                .collect(),
            comment_ids: self.comments.keys().cloned().collect(),
            comment_parts: self.comment_parts(),
            replies: self.replies(),
        })
    }

    /// Brings back the comments an edit took out of the file with content
    /// that is still in `story`, marked as deleted. Returns the ones that are
    /// to go again once the story is written.
    fn restore_comments(&mut self, before: &StoriesBefore, story: &XmlElement) -> Vec<String> {
        let mut markers = HashSet::new();
        collect_markers(story, &mut markers);
        let lost = |id: &&String| !self.comments.contains_key(*id);
        let (back, gone): (Vec<_>, Vec<_>) =
            before.comment_ids.iter().filter(lost).partition(|id| {
                markers.contains(&("w:commentReference".to_string(), id.to_string()))
            });
        if back.is_empty() {
            return Vec::new();
        }
        for (path, content) in &before.comment_parts {
            self.upsert_xml_part_content(path, content.clone());
        }
        gone.into_iter().cloned().collect()
    }

    /// Runs `edit` with nothing recorded.
    pub(crate) fn without_recording<T>(&mut self, edit: impl FnOnce(&mut Self) -> T) -> T {
        let session = self.revision_session.take();
        let result = edit(self);
        self.revision_session = session;
        result
    }

    /// Runs `edit` with nothing recorded and marks what it changed.
    /// `selection` is then where the caret goes. A failed edit is the
    /// caller's to take back.
    pub(crate) fn recording_by_comparison<T, E: From<String>>(
        &mut self,
        selection: &mut Option<SelectionRange>,
        edit: impl FnOnce(&mut Self, &mut Option<SelectionRange>) -> Result<T, E>,
    ) -> Result<T, E> {
        let before = self.stories()?;
        let result = self.without_recording(|document| edit(document, selection))?;
        if let Some(caret) = self.record_changes_since(&before, *selection)? {
            *selection = Some(caret);
        }
        Ok(result)
    }

    /// The parts holding headers, footers and notes.
    pub(super) fn compared_part_paths(&self) -> Vec<String> {
        self.story_part_paths()
            .into_iter()
            .filter(|path| !path.ends_with("comments.xml"))
            .collect()
    }

    /// The part `new`, a header or footer, with what changed since `old`
    /// marked. `None` when every change has its mark already.
    pub(super) fn marked_story(
        &mut self,
        old: Option<&str>,
        new: &str,
    ) -> Result<Option<String>, String> {
        let Some(session) = self.recording_revision_session() else {
            return Ok(None);
        };
        let parse = |xml: &str| DocxXmlDocument::parse(xml).map_err(|error| error.to_string());
        let old = old.map(parse).transpose()?;
        let new = parse(new)?;
        let mut recorder = Recorder::new(session, self.revision_id_counter(), new.root());
        let old = old.as_ref().map(DocxXmlDocument::root);
        recorder.next_bookmark = self
            .free_bookmark_id()
            .max(old.map_or(0, last_bookmark_id).saturating_add(1));
        if old.is_some_and(|old| recorder.is_recorded(old, new.root())) {
            return Ok(None);
        }
        let merged = recorder.merge_story(old, new.root());
        if recorder.marks == 0 {
            return Ok(None);
        }
        self.written_story(&mut recorder, new, merged).map(Some)
    }

    /// The part `story` was read from with `merged` in its place.
    fn written_story(
        &mut self,
        recorder: &mut Recorder,
        mut story: DocxXmlDocument,
        mut merged: XmlElement,
    ) -> Result<String, String> {
        // Its elements come from two trees, and an id is given by the element.
        fn number(element: &mut XmlElement, next: &mut u32) {
            element.id = XmlNodeId::new(*next);
            *next += 1;
            for child in &mut element.children {
                if let XmlNode::Element(child) = child {
                    number(child, next);
                }
            }
        }
        number(&mut merged, &mut 0);
        let root = story.root().id;
        if let Some(root) = story.element_mut(root) {
            *root = merged;
        }
        self.next_revision_id = self.next_revision_id.max(recorder.next_id);
        let written = self.serialize_story_part(&story)?;
        recorder.next_id = self.next_revision_id;
        Ok(written)
    }

    /// The caret at rendered `position` by what is in front of it in the XML.
    fn caret_in_xml(&self, position: TextPosition) -> Option<Caret> {
        let paragraph = self.paragraph(position.paragraph)?;
        let id = paragraph.node_id?;
        let element = self.raw_document.as_ref()?.element(id)?;
        let last = (paragraph.runs.iter())
            .zip(self.rendered_run_ranges(position.paragraph))
            .rfind(|(_, shown)| !shown.is_empty() && shown.start < position.offset);
        let offset = match last {
            None => 0,
            Some((run, shown)) => {
                let (before, holder) = run_holding(element, run.node_id?)?;
                let len = run_content_len(holder);
                let is_text = run.field.is_none()
                    && run.node_id == Some(holder.id)
                    && shown.len() == run.text.len();
                if is_text && position.offset < shown.end {
                    before + content_before_text(holder, position.offset - shown.start).min(len)
                } else {
                    before + len
                }
            }
        };
        Some(Caret {
            paragraph: id,
            offset,
            marked: None,
        })
    }

    /// The caret behind the first `length` of what `paragraph` has in it
    /// ([`run_content_len`]).
    fn caret_after_content(&self, paragraph: usize, length: usize) -> TextPosition {
        let offset = || {
            let model = self.paragraph(paragraph)?;
            let element_of = |id| self.raw_document.as_ref()?.element(id);
            let element = element_of(model.node_id?)?;
            let (last, within) = run_after_content(element, length)?;
            let shown = self.rendered_run_ranges(paragraph);
            // What is not in the model, such as the end of a field, is right
            // behind the last run before it that is.
            let at = model.runs.iter().rposition(|run| {
                run.node_id
                    .and_then(|id| content_before(element, id))
                    .zip(content_before(element, last))
                    .is_some_and(|(run, last)| run <= last)
            })?;
            let (run, shown) = (&model.runs[at], &shown[at]);
            let last_run = element_of(last)?;
            let is_within = within < run_content_len(last_run);
            Some(
                if run.node_id == Some(last) && run.field.is_none() && is_within {
                    shown
                        .end
                        .min(shown.start + text_before_content(last_run, within))
                } else {
                    shown.end
                },
            )
        };
        TextPosition::new(paragraph, offset().unwrap_or(0))
    }

    /// Marks what changed since `before`. Returns where `selection` is now;
    /// `None` when the edit changed nothing.
    pub(crate) fn record_changes_since(
        &mut self,
        before: &StoriesBefore,
        selection: Option<SelectionRange>,
    ) -> Result<Option<SelectionRange>, String> {
        let Some(session) = self.recording_revision_session() else {
            return Ok(None);
        };
        let mut after = self.current_raw_document()?.root().clone();
        drop_ranges_without_comment(&mut after, &before.main);
        let mut recorder = Recorder::new(session, self.revision_id_counter(), &after);
        recorder.caret = selection.and_then(|selection| self.caret_in_xml(selection.focus));
        // A bookmark that the edit took out comes back with its id.
        recorder.next_bookmark = self
            .free_bookmark_id()
            .max(before.last_bookmark_id().saturating_add(1));
        recorder.comments = self.known_comments(before.comments_part(), &before.replies);
        let markers = self.markers_by_part(&after);
        recorder.elsewhere = markers_elsewhere(&markers, None);
        for path in self.compared_part_paths() {
            for notes in [
                before.parts.get(&path).cloned(),
                self.read_xml_part_content(&path),
            ] {
                let last = notes.as_deref().and_then(last_note_id).unwrap_or(0);
                recorder.next_note_id = recorder.next_note_id.max(last + 1);
            }
        }
        let mut main = recorder.merge_story(Some(&before.main), &after);
        renumber_copied_controls(&mut main, &before.main);
        renumber_copied_drawings(&mut main, &before.main);
        forget_carried_stories(&mut main, &before.main);
        // An edit that changes nothing leaves the selection as it is, also
        // when the marks already there are put together anew.
        let selects_the_same = recorder.marks == 0 && {
            let was = fingerprint(&before.main, Compared::Everything);
            fingerprint(&main, Compared::Everything) == was
                || fingerprint(&after, Compared::Everything) == was
        };
        let gone_comments = self.restore_comments(before, &main);
        let mut parts = Vec::new();
        for path in self.compared_part_paths() {
            let Some(content) = self.read_xml_part_content(&path) else {
                continue;
            };
            let old = before.parts.get(&path);
            if old == Some(&content) && recorder.copied_notes.is_empty() {
                continue;
            }
            let parse =
                |xml: &str| DocxXmlDocument::parse(xml).map_err(|error| format!("{path}: {error}"));
            let old = old.map(|xml| parse(xml)).transpose()?;
            let new = parse(&content)?;
            let marks = recorder.marks;
            recorder.elsewhere = markers_elsewhere(&markers, Some(&path));
            let old = old.as_ref().map(DocxXmlDocument::root);
            let merged = recorder.merge_story(old, new.root());
            let known = changed_rows(new.root()) + old.map_or(0, changed_rows);
            if new.root().name.ends_with("notes") && changed_rows(&merged) > known {
                return Err("a table inserted into a note cannot be tracked".into());
            }
            if recorder.marks != marks
                || std::mem::take(&mut recorder.has_new_notes)
                || merged.children.len() != new.root().children.len()
            {
                parts.push((path, self.written_story(&mut recorder, new, merged)?));
            }
        }
        parts.extend(self.comments_with_given_ids(&recorder.comments)?);
        // What others deleted comes back though nothing is to be marked.
        if recorder.marks == 0
            && fingerprint(&main, Compared::Everything) == fingerprint(&after, Compared::Everything)
        {
            return Ok(None);
        }
        let caret = recorder.caret.and_then(|caret| {
            let mut path = Vec::new();
            element_path(&main, caret.paragraph, &mut path).then_some((path, caret))
        });
        let mut main = Some(main);
        let mut rewrite: XmlRewrite = Box::new(move |xml, document| {
            let root = xml.root().id;
            let Some(root) = xml.element_mut(root) else {
                return Err("the document XML is unavailable".into());
            };
            *root = main.take().ok_or("the changes are recorded already")?;
            for (path, content) in &parts {
                document.upsert_xml_part_content(path, content.clone());
            }
            Ok(CaretAfter::Keep)
        });
        // The caret is told by what the page numbers before it take.
        let values = self.shown_field_values();
        self.rewrite_document_xml(&mut rewrite)?;
        self.carry_shown_field_values(values, None);
        #[cfg(debug_assertions)]
        if let Some(raw) = self.raw_document.as_ref() {
            Tally::of(&before.main).check(&Tally::of(raw.root()));
        }
        for id in gone_comments {
            // A reply went with the comment it answers.
            if self.comments.contains_key(&id) {
                self.delete_comment(&id)?;
            }
        }
        if selects_the_same {
            return Ok(None);
        }
        let caret = caret.and_then(|(path, caret)| {
            let raw = self.raw_document.as_ref()?;
            let id = path
                .iter()
                .try_fold(raw.root(), |parent, index| {
                    parent
                        .children
                        .iter()
                        .filter_map(|node| match node {
                            XmlNode::Element(element) => Some(element),
                            _ => None,
                        })
                        .nth(*index)
                })?
                .id;
            let paragraph = (0..self.paragraph_count()).find(|index| {
                self.paragraph(*index)
                    .and_then(|paragraph| paragraph.node_id)
                    == Some(id)
            })?;
            Some(self.caret_after_content(paragraph, caret.marked.unwrap_or(caret.offset)))
        });
        let last = self.paragraph_count().saturating_sub(1);
        Ok(caret.map(SelectionRange::collapsed).or_else(|| {
            // A note's paragraph has no id in the main story.
            selection.map(|selection| {
                let mut focus = selection.focus;
                focus.paragraph = focus.paragraph.min(last);
                SelectionRange::collapsed(focus)
            })
        }))
    }
}

/// What recording an edit may not change in a story, counted in one walk.
#[cfg(debug_assertions)]
#[derive(Default)]
struct Tally {
    /// Fields that begin less fields that end.
    open_fields: i64,
    /// The characters each change before took out, by author.
    deleted: HashMap<String, usize>,
    /// Ids of references and markers that are there twice. The pieces of a
    /// change that was split share an id until the document is exported.
    repeated: HashSet<String>,
    seen: HashSet<String>,
}

#[cfg(debug_assertions)]
impl Tally {
    fn of(story: &XmlElement) -> Self {
        let mut tally = Self::default();
        tally.add(story, None);
        tally
    }

    fn add(&mut self, element: &XmlElement, deleted_by: Option<&str>) {
        let name = element.name.as_str();
        match name {
            "w:fldChar" => match attribute(element, "w:fldCharType") {
                Some("begin") => self.open_fields += 1,
                Some("end") => self.open_fields -= 1,
                _ => {}
            },
            "w:delText" => {
                let author = deleted_by.unwrap_or_default().to_string();
                *self.deleted.entry(author).or_default() += block_text(element).chars().count();
            }
            _ => {}
        }
        let kind = match name {
            "w:commentRangeStart"
            | "w:commentRangeEnd"
            | "w:commentReference"
            | "w:footnoteReference"
            | "w:endnoteReference" => Some(name),
            _ => None,
        };
        if let Some((kind, id)) = kind.zip(attribute(element, "w:id")) {
            let id = format!("{kind} {id}");
            if !self.seen.insert(id.clone()) {
                self.repeated.insert(id);
            }
        }
        let deleted_by = if takes_out(element) {
            attribute(element, "w:author")
        } else {
            deleted_by
        };
        for child in elements(&element.children) {
            self.add(child, deleted_by);
        }
    }

    /// Whether `after`, with the edit recorded, keeps what it has to.
    fn check(&self, after: &Self) {
        debug_assert_eq!(self.open_fields, after.open_fields, "a field was cut");
        for (author, count) in &self.deleted {
            let left = after.deleted.get(author).copied().unwrap_or(0);
            debug_assert!(left >= *count, "text {author} had deleted is gone");
        }
        let repeated: Vec<_> = after.repeated.difference(&self.repeated).collect();
        debug_assert!(repeated.is_empty(), "ids given twice: {repeated:?}");
    }
}

impl StoriesBefore {
    fn comments_part(&self) -> Option<&str> {
        (self.comment_parts.iter())
            .find(|(path, _)| path.ends_with("comments.xml"))
            .map(|(_, content)| content.as_str())
    }

    fn last_bookmark_id(&self) -> u32 {
        let parts = self.parts.values();
        let parts = parts.filter_map(|content| last_id(content, &BOOKMARK_TAGS));
        parts.fold(last_bookmark_id(&self.main), u32::max)
    }
}

impl WordDocument {
    /// An id above that of every bookmark in the file.
    pub(super) fn free_bookmark_id(&self) -> u32 {
        let main = self
            .raw_document
            .as_ref()
            .map_or(0, |raw| last_bookmark_id(raw.root()));
        let parts = self.compared_part_paths();
        let parts = parts.iter().filter_map(|path| {
            let content = self.read_xml_part_content(path)?;
            last_id(&content, &BOOKMARK_TAGS)
        });
        let last = parts.max().map_or(main, |last| last.max(main));
        last.saturating_add(1).min(i32::MAX as u32)
    }

    /// The markers of `main`, the main story, and of each part that has any.
    fn markers_by_part(&self, main: &XmlElement) -> Vec<PartMarkers> {
        let mut found = HashSet::new();
        collect_markers(main, &mut found);
        let mut markers = vec![(None, found)];
        for path in self.compared_part_paths() {
            let story = self
                .read_xml_part_content(&path)
                .filter(|content| content.contains("<w:bookmark") || content.contains("<w:comment"))
                .and_then(|content| DocxXmlDocument::parse(&content).ok());
            if let Some(story) = story {
                let mut found = HashSet::new();
                collect_markers(story.root(), &mut found);
                markers.push((Some(path), found));
            }
        }
        markers
    }
}

/// Of the markers of each part those in others than `part`.
fn markers_elsewhere(markers: &[PartMarkers], part: Option<&str>) -> HashSet<(String, String)> {
    (markers.iter())
        .filter(|(path, _)| path.as_deref() != part)
        .flat_map(|(_, found)| found.iter().cloned())
        .collect()
}

/// The largest id of a note in the part `notes`.
fn last_note_id(notes: &str) -> Option<u32> {
    last_id(notes, &["<w:footnote ", "<w:endnote "])
}

/// The largest id of an element in `xml` that begins as one of `tags`.
fn last_id(xml: &str, tags: &[&str]) -> Option<u32> {
    tags.iter()
        .flat_map(|tag| xml.split(tag).skip(1))
        .filter_map(|element| {
            let tag = element.split('>').next()?;
            let id = tag.split("w:id=\"").nth(1)?;
            id.split('"').next()?.parse::<u32>().ok()
        })
        .max()
}

const BOOKMARK_TAGS: [&str; 2] = ["<w:bookmarkStart ", "<w:bookmarkEnd "];

/// The greatest id of a bookmark in `element`, 0 without one.
fn last_bookmark_id(element: &XmlElement) -> u32 {
    let own = element
        .name
        .starts_with("w:bookmark")
        .then(|| attribute(element, "w:id")?.parse::<u32>().ok())
        .flatten();
    let within = elements(&element.children).map(last_bookmark_id).max();
    own.max(within).unwrap_or(0)
}

/// How many rows are marked as inserted or deleted. No decision reaches the
/// ones in a note.
fn changed_rows(element: &XmlElement) -> usize {
    let is_changed = element.name == "w:trPr"
        && elements(&element.children)
            .any(|change| matches!(change.name.as_str(), "w:ins" | "w:del"));
    usize::from(is_changed) + elements(&element.children).map(changed_rows).sum::<usize>()
}

/// Takes out of `story` what is left of the comments that the edit since
/// `before` took the text or the reference of: they stay on the text they were
/// on, which comes back marked as deleted.
fn drop_ranges_without_comment(story: &mut XmlElement, before: &XmlElement) {
    let (mut left, mut had) = (HashSet::new(), HashSet::new());
    collect_markers(story, &mut left);
    left.retain(|(name, _)| name.starts_with("w:comment"));
    if left.is_empty() {
        return;
    }
    collect_markers(before, &mut had);
    let has_reference = |id: &str, markers: &HashSet<(String, String)>| {
        markers.contains(&("w:commentReference".into(), id.into()))
    };
    let (on_text, was_on_text) = (comments_on_content(story), comments_on_content(before));
    let (places, had_places) = (comment_places(story), comment_places(before));
    // One whose text was replaced where it was stays at its mark.
    let stays = |id: &String| {
        let Some([_, _, (_, reference)]) = places.get(id).map(Vec::as_slice) else {
            return false;
        };
        let count = |story: &XmlElement, text: &str| {
            let paragraph = with_id(story, *reference).map(block_text);
            paragraph.map_or(0, |paragraph| paragraph.matches(text).count())
        };
        let text = with_id(before, *reference)
            .map_or_else(String::new, |paragraph| commented_text(paragraph, id));
        places.get(id) == had_places.get(id)
            && !text.is_empty()
            && count(story, &text) < count(before, &text)
    };
    // One whose text was deleted before has nothing where the edit put its
    // marks. They stay where that text is.
    let (alive, was_alive) = (living_comments(story), living_comments(before));
    let is_dead = |id: &String| {
        !alive.contains(id)
            && (!was_alive.contains(id)
                || (places.get(id) != had_places.get(id) && !has_live_reference(story, id)))
    };
    let cut: HashSet<&String> = left
        .iter()
        .map(|(_, id)| id)
        .filter(|id| {
            (has_reference(id, &had) && (!has_reference(id, &left) || is_dead(id)))
                || (was_on_text.contains(*id) && !on_text.contains(*id) && !stays(id))
        })
        .collect();
    for id in cut {
        remove_comment_markers(story, id);
    }
}

fn with_id(element: &XmlElement, id: XmlNodeId) -> Option<&XmlElement> {
    if element.id == id {
        return Some(element);
    }
    elements(&element.children).find_map(|child| with_id(child, id))
}

/// The text in `paragraph` that the comment `id` is on.
fn commented_text(paragraph: &XmlElement, id: &str) -> String {
    fn collect(element: &XmlElement, id: &str, is_open: &mut bool, text: &mut String) {
        for child in elements(&element.children) {
            match child.name.as_str() {
                "w:commentRangeStart" if attribute(child, "w:id") == Some(id) => *is_open = true,
                "w:commentRangeEnd" if attribute(child, "w:id") == Some(id) => *is_open = false,
                "w:r" if *is_open => text.push_str(&block_text(child)),
                _ => collect(child, id, is_open, text),
            }
        }
    }
    let mut text = String::new();
    collect(paragraph, id, &mut false, &mut text);
    text
}

/// Whether the reference of the comment `id` is in `element` and not deleted.
fn has_live_reference(element: &XmlElement, id: &str) -> bool {
    elements(&element.children).any(|child| match child.name.as_str() {
        "w:del" | "w:moveFrom" => false,
        "w:commentReference" => attribute(child, "w:id") == Some(id),
        _ => has_live_reference(child, id),
    })
}

/// The paragraph that each marker of the comments in `story` is in.
fn comment_places(story: &XmlElement) -> HashMap<String, Vec<(String, XmlNodeId)>> {
    fn collect(
        element: &XmlElement,
        paragraph: XmlNodeId,
        places: &mut HashMap<String, Vec<(String, XmlNodeId)>>,
    ) {
        for child in elements(&element.children) {
            if child.name.starts_with("w:comment") {
                if let Some(id) = attribute(child, "w:id") {
                    let place = places.entry(id.to_string()).or_default();
                    place.push((child.name.clone(), paragraph));
                }
            }
            let paragraph = if child.name == "w:p" {
                child.id
            } else {
                paragraph
            };
            collect(child, paragraph, places);
        }
    }
    let mut places = HashMap::new();
    collect(story, story.id, &mut places);
    places
}

/// The comments whose range in `story` holds any text or object, deleted ones
/// included.
pub(super) fn comments_on_content(story: &XmlElement) -> HashSet<String> {
    fn collect(element: &XmlElement, open: &mut HashSet<String>, commented: &mut HashSet<String>) {
        for child in elements(&element.children) {
            let id = || attribute(child, "w:id").map(str::to_string);
            match child.name.as_str() {
                "w:commentRangeStart" => open.extend(id()),
                "w:commentRangeEnd" => {
                    if let Some(id) = id() {
                        open.remove(&id);
                    }
                }
                // The mark of a comment is behind what it is on.
                "w:commentReference" => {
                    if let Some(id) = id() {
                        open.remove(&id);
                    }
                }
                "w:rPr" | "w:pPr" | "w:annotationRef" => {}
                "w:t" | "w:delText" | "w:instrText" | "w:delInstrText"
                    if child.children.is_empty() => {}
                _ if element.name == "w:r" || child.name.starts_with("m:") => {
                    commented.extend(open.drain());
                }
                _ => collect(child, open, commented),
            }
        }
    }
    let mut commented = HashSet::new();
    collect(story, &mut HashSet::new(), &mut commented);
    commented
}

/// The comments in `story` with a mark that is not deleted, on something that
/// is not deleted or on nothing at all.
fn living_comments(story: &XmlElement) -> HashSet<String> {
    let mut living = story.clone();
    drop_deleted(&mut living);
    let (on_text, on_what_is_left) = (comments_on_content(story), comments_on_content(&living));
    let mut markers = HashSet::new();
    collect_markers(&living, &mut markers);
    markers
        .into_iter()
        .filter(|(name, _)| name == "w:commentReference")
        .map(|(_, id)| id)
        .filter(|id| on_what_is_left.contains(id) || !on_text.contains(id))
        .collect()
}

fn drop_deleted(element: &mut XmlElement) {
    element.children.retain_mut(|node| {
        let XmlNode::Element(child) = node else {
            return true;
        };
        drop_deleted(child);
        !matches!(child.name.as_str(), "w:del" | "w:moveFrom")
    });
}

/// The comments in `story` on nothing but text that a change replaced: their
/// mark stays, and what was put in comes right after the text taken out.
pub(super) fn comments_on_replaced(story: &XmlElement) -> HashSet<String> {
    fn collect(element: &XmlElement, replaced: &mut HashSet<String>) {
        // The marks passed, and whether more of the change is behind them.
        let mut passed: Vec<(&str, bool)> = Vec::new();
        for child in elements(&element.children) {
            let reference = self::child(child, "w:commentReference");
            match child.name.as_str() {
                "w:r" => match reference.and_then(|mark| attribute(mark, "w:id")) {
                    Some(id) => passed.push((id, false)),
                    None => passed.clear(),
                },
                "w:del" | "w:moveFrom" | "w:commentRangeStart" => {
                    passed
                        .iter_mut()
                        .for_each(|(_, is_inside)| *is_inside = true);
                }
                "w:ins" | "w:moveTo" => {
                    let inside = passed.drain(..).filter(|(_, is_inside)| *is_inside);
                    replaced.extend(inside.map(|(id, _)| id.to_string()));
                }
                _ if is_marker(child) => {}
                _ => {
                    passed.clear();
                    collect(child, replaced);
                }
            }
        }
    }
    let mut replaced = HashSet::new();
    collect(story, &mut replaced);
    replaced
}

fn remove_comment_markers(element: &mut XmlElement, id: &str) {
    element.children.retain_mut(|node| {
        let XmlNode::Element(child_element) = node else {
            return true;
        };
        let marker = child(child_element, "w:commentReference").unwrap_or(child_element);
        if marker.name.starts_with("w:comment") && attribute(marker, "w:id") == Some(id) {
            return false;
        }
        remove_comment_markers(child_element, id);
        true
    });
}

/// The element children's indices leading to the element `id`.
fn element_path(element: &XmlElement, id: XmlNodeId, path: &mut Vec<usize>) -> bool {
    if element.id == id {
        return true;
    }
    elements(&element.children)
        .enumerate()
        .any(|(index, child)| {
            path.push(index);
            element_path(child, id, path) || {
                path.pop();
                false
            }
        })
}

pub(super) fn elements(nodes: &[XmlNode]) -> impl Iterator<Item = &XmlElement> {
    nodes.iter().filter_map(|node| match node {
        XmlNode::Element(element) => Some(element),
        _ => None,
    })
}

fn child<'a>(element: &'a XmlElement, name: &str) -> Option<&'a XmlElement> {
    elements(&element.children).find(|child| child.name == name)
}

pub(super) fn attribute<'a>(element: &'a XmlElement, name: &str) -> Option<&'a str> {
    element
        .attributes
        .iter()
        .find(|attribute| attribute.name == name)
        .map(|attribute| attribute.value.as_str())
}

fn new_element(name: &str, attributes: Vec<XmlAttribute>, children: Vec<XmlNode>) -> XmlElement {
    XmlElement {
        id: XmlNodeId::new(0),
        name: name.into(),
        attributes,
        children,
    }
}

fn new_attribute(name: &str, value: &str) -> XmlAttribute {
    XmlAttribute {
        name: name.into(),
        value: value.into(),
    }
}

/// `element` without its ids, which name the elements of another tree.
fn unbound(element: &XmlElement) -> XmlElement {
    fn clear(element: &mut XmlElement) {
        element.id = XmlNodeId::new(0);
        for child in &mut element.children {
            if let XmlNode::Element(child) = child {
                clear(child);
            }
        }
    }
    let mut element = element.clone();
    clear(&mut element);
    element
}

/// `element` with other children.
fn with_children(element: &XmlElement, children: Vec<XmlNode>) -> XmlElement {
    XmlElement {
        id: element.id,
        name: element.name.clone(),
        attributes: element.attributes.clone(),
        children,
    }
}

/// `element` as it is once the changes in it are accepted. Content put in as
/// new has none but its own mark.
fn accepted(element: &XmlElement) -> XmlElement {
    fn push(nodes: &[XmlNode], out: &mut Vec<XmlNode>) {
        for node in nodes {
            match node {
                XmlNode::Element(child)
                    if takes_out(child)
                        || child.name.ends_with("PrChange")
                        || child.name.starts_with("w:moveFromRange")
                        || child.name.starts_with("w:moveToRange") => {}
                XmlNode::Element(child) if is_revision(child) => push(&child.children, out),
                XmlNode::Element(child) => out.push(XmlNode::Element(accepted(child))),
                node => out.push(node.clone()),
            }
        }
    }
    let mut children = Vec::with_capacity(element.children.len());
    push(&element.children, &mut children);
    with_children(element, children)
}

/// Writes a property the one way, of those that mean the same.
fn in_one_form(property: &mut XmlNode) {
    let XmlNode::Element(property) = property else {
        return;
    };
    if property.name == "w:vMerge" {
        property
            .attributes
            .retain(|attribute| attribute.value != "continue");
    }
    property.attributes.sort_by(|a, b| a.name.cmp(&b.name));
    property.children.iter_mut().for_each(in_one_form);
}

/// Takes out of the sections of `recorded` the headers and footers that they
/// got from one whose break is recorded as deleted: they had none of their
/// own in `before`, and get them once the deletion is accepted.
fn forget_carried_stories(recorded: &mut XmlElement, before: &XmlElement) {
    use crate::drawing_xml::child_mut;
    type Story = (String, Option<String>, Option<String>);
    struct Section {
        block: usize,
        /// The change that put its break in.
        inserted: Option<String>,
        stories: Vec<Story>,
    }
    fn story(reference: &XmlElement) -> Option<Story> {
        let value = |name| attribute(reference, name).map(str::to_string);
        matches!(&*reference.name, "w:headerReference" | "w:footerReference")
            .then(|| (reference.name.clone(), value("w:type"), value("r:id")))
    }
    fn sections(story_root: &XmlElement) -> Vec<Section> {
        let blocks = child(story_root, "w:body").map_or(&[][..], |body| &body.children);
        let section = |(block, node): (usize, &XmlNode)| {
            let XmlNode::Element(element) = node else {
                return None;
            };
            let (section, inserted) = match element.name.as_str() {
                "w:sectPr" => (element, None),
                "w:p" => {
                    let mark = paragraph_mark(element).find(|change| change.name == "w:ins");
                    (
                        child(child(element, "w:pPr")?, "w:sectPr")?,
                        mark.and_then(|mark| attribute(mark, "w:id")),
                    )
                }
                _ => return None,
            };
            Some(Section {
                block,
                inserted: inserted.map(str::to_string),
                stories: elements(&section.children).filter_map(story).collect(),
            })
        };
        blocks.iter().enumerate().filter_map(section).collect()
    }
    let had = sections(before);
    let known: HashSet<_> = had.iter().map(|section| &section.inserted).collect();
    let mut kept = sections(recorded);
    kept.retain(|section| known.contains(&section.inserted) || section.inserted.is_none());
    if kept.len() != had.len() {
        return;
    }
    let Some(body) = child_mut(recorded, "w:body") else {
        return;
    };
    for (at, section) in kept.iter().enumerate() {
        let is_carried = |story: &Story| {
            !had[at].stories.contains(story)
                && had[..at]
                    .iter()
                    .any(|before| before.stories.contains(story))
        };
        if !section.stories.iter().any(is_carried) {
            continue;
        }
        let XmlNode::Element(block) = &mut body.children[section.block] else {
            continue;
        };
        let properties = if block.name == "w:sectPr" {
            Some(block)
        } else {
            child_mut(block, "w:pPr").and_then(|properties| child_mut(properties, "w:sectPr"))
        };
        if let Some(properties) = properties {
            properties.children.retain(|node| {
                !matches!(node, XmlNode::Element(child)
                    if story(child).is_some_and(|story| is_carried(&story)))
            });
        }
    }
}

/// Gives a content control that is in `story` both as it was, taken out, and
/// as the edit has it, put in, an id of its own where it was put in.
fn renumber_copied_controls(story: &mut XmlElement, before: &XmlElement) {
    fn id(control: &XmlElement) -> Option<&str> {
        attribute(child(child(control, "w:sdtPr")?, "w:id")?, "w:val")
    }
    fn count(element: &XmlElement, counts: &mut HashMap<String, usize>) {
        if element.name == "w:sdt" {
            if let Some(id) = id(element) {
                *counts.entry(id.to_string()).or_default() += 1;
            }
        }
        elements(&element.children).for_each(|child| count(child, counts));
    }
    fn has_deletion(element: &XmlElement) -> bool {
        elements(&element.children).any(|child| takes_out(child) || has_deletion(child))
    }
    fn renumber(element: &mut XmlElement, copied: &mut HashMap<String, usize>, next: &mut i64) {
        if element.name == "w:sdt" {
            let copies = id(element).and_then(|id| copied.get_mut(id));
            if let Some(copies) = copies.filter(|copies| **copies > 0) {
                if !has_deletion(element) || *copies > 1 {
                    *copies -= 1;
                    let properties = property_element(&mut element.children, "w:sdtPr", 0);
                    let id = property_element(&mut properties.children, "w:id", 0);
                    for attribute in &mut id.attributes {
                        if attribute.name == "w:val" {
                            attribute.value = next.to_string();
                        }
                    }
                    *next += 1;
                }
            }
        }
        for node in &mut element.children {
            if let XmlNode::Element(child) = node {
                renumber(child, copied, next);
            }
        }
    }
    let mut counts = HashMap::new();
    count(story, &mut counts);
    if counts.values().all(|count| *count < 2) {
        return;
    }
    let mut old = HashMap::new();
    count(before, &mut old);
    let mut next = counts
        .keys()
        .filter_map(|id| id.parse::<i64>().ok())
        .max()
        .map_or(1, |id| id + 1);
    let mut copied: HashMap<String, usize> = counts
        .into_iter()
        .map(|(id, count)| {
            let more = count.saturating_sub(old.get(&id).copied().unwrap_or(0).max(1));
            (id, more)
        })
        .collect();
    renumber(story, &mut copied, &mut next);
}

/// Gives a drawing that is in `story` both as it was, taken out, and as the
/// edit has it, put in, an id of its own where it was put in.
fn renumber_copied_drawings(story: &mut XmlElement, before: &XmlElement) {
    fn count<'a>(element: &'a XmlElement, counts: &mut HashMap<&'a str, usize>) {
        if element.name == "wp:docPr" {
            *counts
                .entry(attribute(element, "id").unwrap_or_default())
                .or_default() += 1;
        }
        elements(&element.children).for_each(|child| count(child, counts));
    }
    fn renumber(element: &mut XmlElement, copied: &mut HashMap<String, usize>, next: &mut u64) {
        // A row says in its properties that it is taken out.
        let is_out = takes_out(element)
            || child(element, "w:trPr").is_some_and(|row| child(row, "w:del").is_some());
        if is_out {
            return;
        }
        if element.name == "wp:docPr" {
            let id = element.attributes.iter_mut().find(|it| it.name == "id");
            if let Some(id) = id {
                let copies = copied.get_mut(&id.value).filter(|copies| **copies > 0);
                if let Some(copies) = copies {
                    *copies -= 1;
                    id.value = next.to_string();
                    *next += 1;
                }
            }
        }
        for node in &mut element.children {
            if let XmlNode::Element(child) = node {
                renumber(child, copied, next);
            }
        }
    }
    let mut counts = HashMap::new();
    count(story, &mut counts);
    if counts.values().all(|count| *count < 2) {
        return;
    }
    let mut old = HashMap::new();
    count(before, &mut old);
    let ids = counts.keys().filter_map(|id| id.parse::<u64>().ok());
    let mut next = ids.max().unwrap_or(0) + 1;
    let mut copied = (counts.iter())
        .map(|(id, count)| {
            let there = old.get(id).copied().unwrap_or(0).max(1);
            (id.to_string(), count.saturating_sub(there))
        })
        .collect();
    renumber(story, &mut copied, &mut next);
}

fn is_block(element: &XmlElement) -> bool {
    matches!(
        element.name.as_str(),
        "w:p" | "w:tbl" | "w:sdt" | "w:customXml" | "m:oMathPara" | "m:oMath"
    )
}

/// Elements that mark a place and hold nothing.
fn is_marker(element: &XmlElement) -> bool {
    matches!(
        element.name.as_str(),
        "w:proofErr" | "w:permStart" | "w:permEnd" | "w:commentReference"
    ) || element.name.contains("RangeStart")
        || element.name.contains("RangeEnd")
        || element.name.starts_with("w:bookmark")
}

/// Elements around runs that a revision goes inside of, not around.
fn is_inline_container(element: &XmlElement) -> bool {
    matches!(
        element.name.as_str(),
        "w:hyperlink" | "w:sdt" | "w:smartTag" | "w:customXml" | "w:dir" | "w:bdo"
    )
}

pub(super) fn is_revision(element: &XmlElement) -> bool {
    matches!(
        element.name.as_str(),
        "w:ins" | "w:del" | "w:moveFrom" | "w:moveTo"
    )
}

pub(super) fn takes_out(element: &XmlElement) -> bool {
    matches!(element.name.as_str(), "w:del" | "w:moveFrom")
}

/// The content of an inline or block container.
fn contents(element: &XmlElement) -> &[XmlNode] {
    if element.name == "w:sdt" {
        child(element, "w:sdtContent").map_or(&[], |content| &content.children)
    } else {
        &element.children
    }
}

/// The container `element` around `children` instead.
fn containing(element: &XmlElement, children: Vec<XmlNode>) -> XmlElement {
    if element.name != "w:sdt" {
        return with_children(element, children);
    }
    let mut children = Some(children);
    let nodes = element
        .children
        .iter()
        .map(|node| match node {
            XmlNode::Element(content) if content.name == "w:sdtContent" => {
                XmlNode::Element(with_children(content, children.take().unwrap_or_default()))
            }
            node => node.clone(),
        })
        .collect();
    with_children(element, nodes)
}

/// The text element of a run once the run is deleted.
fn delete_text(element: &mut XmlElement) {
    element.name = if element.name == "w:t" {
        "w:delText".into()
    } else {
        "w:delInstrText".into()
    };
    element
        .attributes
        .retain(|attribute| attribute.name != "xml:space");
    element
        .attributes
        .push(new_attribute("xml:space", "preserve"));
}

/// [`delete_text`] for the runs inside `element`.
fn delete_texts(element: &mut XmlElement) {
    for node in &mut element.children {
        if let XmlNode::Element(child) = node {
            if matches!(child.name.as_str(), "w:t" | "w:instrText") {
                delete_text(child);
            } else {
                delete_texts(child);
            }
        }
    }
}

/// The element of the marker `token` is.
fn marker_of<'a>(token: &Token<'a>) -> Option<&'a XmlElement> {
    match token.atom {
        Atom::Child(XmlNode::Element(marker)) => Some(marker),
        Atom::Nodes([XmlNode::Element(marker)]) => Some(marker),
        _ => None,
    }
}

/// Puts the ends of ranges beside what an edit put in behind those they were
/// behind. The edit drew them together around it, and in another order what
/// was between them cannot be taken out in its place. None goes forward, over
/// what was put in: a comment that is on it would be on nothing. What was put
/// in goes on into the last ([`put_in_last_emptied_comment`]). `markers` has
/// where among the old pieces each marker was.
fn put_markers_in_order(
    tokens: &mut [Token],
    matched: &[Option<usize>],
    markers: &HashMap<u64, usize>,
) {
    let was = |token: &Token| {
        let known = token.is_marker.then(|| markers.get(&token.key));
        known.flatten().copied()
    };
    let mut end = 0;
    for gap in matched.chunk_by(|a, b| a.is_none() && b.is_none()) {
        let gap = &mut tokens[end..end + gap.len()];
        end += gap.len();
        for at in (0..gap.len()).rev() {
            let Some(place) = was(&gap[at]) else {
                continue;
            };
            let is_before = |token: &Token| was(token).is_some_and(|other| other < place);
            if let Some(behind) = gap[at..].iter().rposition(is_before) {
                gap[at..=at + behind].rotate_left(1);
            }
        }
    }
}

/// Moves what an edit put in right before comments whose text it took out
/// into the last of them, so that this one is on what replaces its text.
/// `markers` has where among the old pieces each marker was.
fn put_in_last_emptied_comment(
    tokens: &mut [Token],
    matched: &mut [Option<usize>],
    markers: &HashMap<u64, usize>,
) {
    let markers_from = |at: usize| tokens[at..].iter().take_while(|token| token.is_marker);
    let is_emptied = |&at: &usize| {
        let named = |token: &Token, name: &str| {
            let marker = marker_of(token).filter(|marker| marker.name == name)?;
            attribute(marker, "w:id").map(str::to_string)
        };
        let Some(id) = named(&tokens[at], "w:commentRangeStart") else {
            return false;
        };
        let end = markers_from(at)
            .find(|token| named(token, "w:commentRangeEnd").as_deref() == Some(id.as_str()));
        end.is_some_and(|end| {
            let was = |token: &Token| markers.get(&token.key);
            was(&tokens[at]) < was(end) && was(&tokens[at]).is_some()
        })
    };
    let Some(start) = (0..tokens.len()).rev().find(is_emptied) else {
        return;
    };
    let is_new = |at: &usize| {
        matched[*at].is_none()
            && !tokens[*at].is_marker
            && !matches!(tokens[*at].atom, Atom::End(_) | Atom::Block(_))
    };
    let first_marker = start
        - tokens[..start]
            .iter()
            .rev()
            .take_while(|token| token.is_marker)
            .count();
    let put_in = (0..first_marker).rev().take_while(is_new).count();
    let from = first_marker - put_in;
    tokens[from..=start].rotate_left(put_in);
    matched[from..=start].rotate_left(put_in);
}

/// The markers of the bookmarks among `tokens` with nothing between their ends
/// that had something there: `markers` has where among the old pieces each was.
fn emptied_bookmarks(tokens: &[Token], markers: &HashMap<u64, usize>) -> HashSet<u64> {
    let named = |token: &Token, name: &str| {
        let marker = marker_of(token).filter(|marker| marker.name == name)?;
        attribute(marker, "w:id").map(str::to_string)
    };
    let mut emptied = HashSet::new();
    for (at, start) in tokens.iter().enumerate() {
        let Some(id) = named(start, "w:bookmarkStart") else {
            continue;
        };
        let end = (tokens[at..].iter().take_while(|token| token.is_marker))
            .find(|token| named(token, "w:bookmarkEnd").as_deref() == Some(id.as_str()));
        let was = |token: &Token| markers.get(&token.key);
        if let Some(end) = end.filter(|end| was(start).is_some() && was(start) < was(end)) {
            emptied.extend([start.key, end.key]);
        }
    }
    emptied
}

fn note_reference(element: &XmlElement) -> Option<(NoteKind, &str)> {
    let kind = match element.name.as_str() {
        "w:footnoteReference" => NoteKind::Footnote,
        "w:endnoteReference" => NoteKind::Endnote,
        _ => return None,
    };
    Some((kind, attribute(element, "w:id")?))
}

fn collect_markers(element: &XmlElement, markers: &mut HashSet<(String, String)>) {
    if is_marker(element) || note_reference(element).is_some() {
        if let Some(id) = attribute(element, "w:id") {
            markers.insert((element.name.clone(), id.to_string()));
        }
    }
    for child in elements(&element.children) {
        collect_markers(child, markers);
    }
}

/// What a comparison looks at: not the ids and spacing hints a rewrite makes
/// anew, nor, for the shell of a drawing, the text in its boxes, nor, for the
/// content of a cell or row, its properties.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Compared {
    Everything,
    WithoutBoxText,
    CellContent,
    /// A cell's content, how it is merged and its mark: these tell empty
    /// cells side by side apart.
    MergedCell,
}

fn hash_attributes(element: &XmlElement, hasher: &mut DefaultHasher) {
    for attribute in &element.attributes {
        let name = attribute.name.as_str();
        if name.starts_with("w:rsid")
            || name.starts_with("xmlns")
            || matches!(name, "w14:paraId" | "w14:textId" | "xml:space" | "jrow:row")
        {
            continue;
        }
        name.hash(hasher);
        attribute.value.hash(hasher);
    }
}

fn hash_element(element: &XmlElement, compared: Compared, hasher: &mut DefaultHasher) {
    let name = element.name.as_str();
    if matches!(name, "w:proofErr" | "w:lastRenderedPageBreak")
        || (element.children.is_empty()
            && element.attributes.is_empty()
            && matches!(name, "w:pPr" | "w:rPr" | "w:tcPr" | "w:trPr"))
        || (compared == Compared::WithoutBoxText && name == "w:txbxContent")
        || (compared == Compared::CellContent && matches!(name, "w:tcPr" | "w:trPr" | "w:tblPrEx"))
    {
        return;
    }
    if compared == Compared::MergedCell && name == "w:tcPr" {
        for property in elements(&element.children) {
            match property.name.as_str() {
                "w:hMerge" | "w:vMerge" => {
                    // One without a value continues a cell.
                    property.name.hash(hasher);
                    (attribute(property, "w:val") == Some("restart")).hash(hasher);
                }
                "w:cellIns" | "w:cellDel" => hash_element(property, compared, hasher),
                _ => {}
            }
        }
        return;
    }
    match name {
        "w:delText" => "w:t",
        "w:delInstrText" => "w:instrText",
        name => name,
    }
    .hash(hasher);
    hash_attributes(element, hasher);
    let is_text = matches!(
        name,
        "w:t" | "w:delText" | "w:instrText" | "w:delInstrText" | "m:t"
    );
    for node in &element.children {
        match node {
            XmlNode::Element(child) => hash_element(child, compared, hasher),
            XmlNode::Text(text) | XmlNode::CData(text) if is_text || !text.trim().is_empty() => {
                text.hash(hasher)
            }
            _ => {}
        }
    }
    0xffu8.hash(hasher);
}

fn fingerprint(element: &XmlElement, compared: Compared) -> u64 {
    let mut hasher = DefaultHasher::default();
    hash_element(element, compared, &mut hasher);
    hasher.finish()
}

/// Whether two runs of children say the same.
pub(super) fn same_nodes(a: &[XmlNode], b: &[XmlNode]) -> bool {
    let of = |nodes: &[XmlNode]| -> Vec<u64> {
        elements(nodes)
            .map(|element| fingerprint(element, Compared::Everything))
            .collect()
    };
    of(a) == of(b)
}

/// The text of a block, for telling whether it is an edited other one.
fn block_text(element: &XmlElement) -> String {
    fn collect(element: &XmlElement, text: &mut String) {
        if matches!(element.name.as_str(), "w:t" | "w:delText" | "m:t") {
            for node in &element.children {
                if let XmlNode::Text(value) = node {
                    text.push_str(value);
                }
            }
        }
        for child in elements(&element.children) {
            collect(child, text);
        }
    }
    let mut text = String::new();
    collect(element, &mut text);
    text
}

/// How much a run, or what holds runs, has in it: the bytes of its text, and
/// one for everything else that a run holds and for an equation. The caret is found again by it
/// in a story that is written and read anew. An offset in the text cannot do
/// that: a field that is worked out has none and an object has none, and on
/// which side of one the caret is would be lost.
fn run_content_len(element: &XmlElement) -> usize {
    match element.name.as_str() {
        "w:pPr" | "w:rPr" => 0,
        "w:r" => element.children.iter().map(run_child_len).sum(),
        name if is_equation(name) => 1,
        _ => elements(&element.children).map(run_content_len).sum(),
    }
}

fn is_equation(name: &str) -> bool {
    matches!(name, "m:oMath" | "m:oMathPara")
}

fn run_child_len(node: &XmlNode) -> usize {
    let XmlNode::Element(child) = node else {
        return 0;
    };
    match child.name.as_str() {
        "w:rPr" => 0,
        "w:t" | "w:delText" => (child.children.iter())
            .map(|text| match text {
                XmlNode::Text(text) => text.len(),
                _ => 0,
            })
            .sum(),
        _ => 1,
    }
}

/// The bytes that `child` of a run has in the text of the run in the model.
fn run_child_text_len(child: &XmlElement) -> usize {
    match child.name.as_str() {
        "w:tab" | "w:ptab" | "w:br" | "w:cr" => 1,
        "w:softHyphen" => '\u{00AD}'.len_utf8(),
        "w:noBreakHyphen" => '\u{2011}'.len_utf8(),
        "w:sym" => WordDocument::symbol_char_from_element(child).map_or(0, char::len_utf8),
        _ => 0,
    }
}

/// Each child of `run` by how much it has in it ([`run_child_len`]) and how
/// many bytes that is in the text of the run.
fn run_child_lens(run: &XmlElement) -> impl Iterator<Item = (usize, usize)> + '_ {
    run.children.iter().filter_map(|node| {
        let XmlNode::Element(child) = node else {
            return None;
        };
        let content = run_child_len(node);
        let is_text = matches!(child.name.as_str(), "w:t" | "w:delText");
        Some((
            content,
            if is_text {
                content
            } else {
                run_child_text_len(child)
            },
        ))
    })
}

/// How much of `run` ([`run_content_len`]) the first `text` bytes of its text
/// are.
fn content_before_text(run: &XmlElement, text: usize) -> usize {
    same_place(
        run_child_lens(run).map(|(content, text)| (text, content)),
        text,
    )
}

/// How many bytes of its text the first `content` of `run`
/// ([`run_content_len`]) are.
fn text_before_content(run: &XmlElement, content: usize) -> usize {
    same_place(run_child_lens(run), content)
}

/// The place `at` in the first of two counts of the same `parts`, in the
/// second.
fn same_place(parts: impl Iterator<Item = (usize, usize)>, at: usize) -> usize {
    let (mut from, mut to) = (0, 0);
    for (len, other) in parts {
        if at <= from {
            break;
        }
        if at < from + len {
            return to + if len == other { at - from } else { 0 };
        }
        from += len;
        to += other;
    }
    to
}

/// How much of `element` ([`run_content_len`]) comes before the run `id` in
/// it, and that run or, for the base of a ruby, the one holding the ruby.
fn run_holding(element: &XmlElement, id: XmlNodeId) -> Option<(usize, &XmlElement)> {
    fn holds(element: &XmlElement, id: XmlNodeId) -> bool {
        element.id == id || elements(&element.children).any(|child| holds(child, id))
    }
    fn walk<'a>(
        element: &'a XmlElement,
        id: XmlNodeId,
        before: &mut usize,
    ) -> Option<&'a XmlElement> {
        if element.id == id {
            return Some(element);
        }
        if matches!(&*element.name, "w:r" | "w:pPr") || is_equation(&element.name) {
            if holds(element, id) {
                return Some(element);
            }
            *before += run_content_len(element);
            return None;
        }
        elements(&element.children).find_map(|child| walk(child, id, before))
    }
    let mut before = 0;
    walk(element, id, &mut before).map(|run| (before, run))
}

fn content_before(element: &XmlElement, id: XmlNodeId) -> Option<usize> {
    run_holding(element, id).map(|(before, _)| before)
}

/// The run with the last of the first `length` of what `element` has in it
/// ([`run_content_len`]), and how much of the run is among them.
fn run_after_content(element: &XmlElement, length: usize) -> Option<(XmlNodeId, usize)> {
    let mut before = 0;
    let mut found = None;
    let mut stack = vec![element];
    while let Some(element) = stack.pop() {
        if element.name == "w:r" || is_equation(&element.name) {
            if before >= length {
                break;
            }
            let len = run_content_len(element);
            if len > 0 {
                found = Some((element.id, (length - before).min(len)));
            }
            before += len;
        } else if element.name != "w:pPr" {
            stack.extend(elements(&element.children).collect::<Vec<_>>().iter().rev());
        }
    }
    found
}

/// Whether `new` can be the paragraph `old` with all of its text gone. An
/// equation can be left in it.
fn is_emptied(old: &XmlElement, new: &XmlElement) -> bool {
    fn has_text(element: &XmlElement) -> bool {
        elements(&element.children).any(|child| match child.name.as_str() {
            "w:t" => !child.children.is_empty(),
            _ => has_text(child),
        })
    }
    old.name == "w:p" && new.name == "w:p" && has_text(old) && !has_text(new)
}

/// Whether a bookmark begins or ends in both paragraphs.
fn share_bookmark(old: &XmlElement, new: &XmlElement) -> bool {
    let bookmarks = |paragraph: &XmlElement| {
        let mut markers = HashSet::new();
        collect_markers(paragraph, &mut markers);
        markers.retain(|(name, _)| name.starts_with("w:bookmark"));
        markers
    };
    let is_paragraph = |block: &XmlElement| block.name == "w:p";
    is_paragraph(old) && is_paragraph(new) && !bookmarks(old).is_disjoint(&bookmarks(new))
}

/// Of the complex fields with an end outside `element`, those that begin in it
/// less those that end in it.
fn open_fields(element: &XmlElement) -> i32 {
    match attribute(element, "w:fldCharType") {
        Some("begin") => 1,
        Some("end") => -1,
        _ => elements(&element.children).map(open_fields).sum(),
    }
}

/// Whether half of the longer text is at the ends of both, in whichever case.
fn is_edited(old: &str, new: &str) -> bool {
    let folded = |text: &str| -> Vec<char> { text.chars().flat_map(char::to_lowercase).collect() };
    let (old, new) = (folded(old), folded(new));
    let shorter = old.len().min(new.len());
    let prefix = old.iter().zip(&new).take_while(|(a, b)| a == b).count();
    let suffix = old
        .iter()
        .rev()
        .zip(new.iter().rev())
        .take(shorter - prefix)
        .take_while(|(a, b)| a == b)
        .count();
    (prefix + suffix) * 2 >= old.len().max(new.len())
}

/// The longest common subsequence of `0..old` and `0..new` under `same`, as
/// the old index of each new one.
pub(super) fn align(
    old: usize,
    new: usize,
    same: impl Fn(usize, usize) -> bool,
) -> Vec<Option<usize>> {
    let mut matched = vec![None; new];
    let shorter = old.min(new);
    let prefix = (0..shorter).take_while(|&at| same(at, at)).count();
    let suffix = (0..shorter - prefix)
        .take_while(|&back| same(old - 1 - back, new - 1 - back))
        .count();
    for (at, matched) in matched.iter_mut().enumerate().take(prefix) {
        *matched = Some(at);
    }
    for back in 0..suffix {
        matched[new - 1 - back] = Some(old - 1 - back);
    }
    let (rows, columns) = (old - prefix - suffix, new - prefix - suffix);
    if rows == 0 || columns == 0 || rows.saturating_mul(columns) > 4_000_000 {
        return matched;
    }
    let mut lengths = vec![0u32; (rows + 1) * (columns + 1)];
    let at = |row: usize, column: usize| row * (columns + 1) + column;
    for row in (0..rows).rev() {
        for column in (0..columns).rev() {
            lengths[at(row, column)] = if same(prefix + row, prefix + column) {
                lengths[at(row + 1, column + 1)] + 1
            } else {
                lengths[at(row + 1, column)].max(lengths[at(row, column + 1)])
            };
        }
    }
    let (mut row, mut column) = (0, 0);
    while row < rows && column < columns {
        if same(prefix + row, prefix + column) {
            matched[prefix + column] = Some(prefix + row);
            row += 1;
            column += 1;
        } else if lengths[at(row + 1, column)] >= lengths[at(row, column + 1)] {
            row += 1;
        } else {
            column += 1;
        }
    }
    matched
}

/// Of equal elements side by side, leaves the ones that were not there before
/// the edit without a match, so the mark is on the one that was put in.
fn prefer_new_nodes(
    matched: &mut [Option<usize>],
    old: &[&XmlElement],
    new: &[&XmlElement],
    compared: Compared,
) {
    let key = |at: usize| fingerprint(new[at], compared);
    let known: HashSet<XmlNodeId> = old.iter().map(|element| element.id).collect();
    let is_new = |at: usize| !known.contains(&new[at].id);
    let mut start = 0;
    while start < new.len() {
        if matched[start].is_some() {
            start += 1;
            continue;
        }
        let end = (start..new.len())
            .find(|&at| matched[at].is_some())
            .unwrap_or(new.len());
        let (mut gain, mut best, mut shift) = (0, 0, 0);
        for by in 1..=start {
            let (into, out_of) = (start - by, end - by);
            if matched[into].is_none() || key(into) != key(out_of) {
                break;
            }
            gain += i32::from(is_new(into)) - i32::from(is_new(out_of));
            if gain > best {
                (best, shift) = (gain, by);
            }
        }
        for by in 1..=shift {
            matched[end - by] = matched[start - by].take();
        }
        start = end;
    }
}

/// [`align`]s equal elements, then the ones between them that `edited` says
/// are one and the same before and after. A lone one between two others is.
fn align_elements(
    old: &[&XmlElement],
    new: &[&XmlElement],
    compared: Compared,
    edited: impl Fn(&XmlElement, &XmlElement) -> bool,
) -> Vec<Option<usize>> {
    let mut matched = align_equal(old, new, compared);
    for (old_gap, new_gap) in gaps(&matched, old.len()) {
        let lone = old_gap.len() == 1 && new_gap.len() == 1;
        align_edited(&mut matched, old, new, old_gap, new_gap, |old, new| {
            lone || edited(old, new)
        });
    }
    matched
}

/// The old and new places that nothing matches between those that do.
fn gaps(matched: &[Option<usize>], old: usize) -> Vec<(Range<usize>, Range<usize>)> {
    let mut gaps = Vec::new();
    let (mut old_start, mut start) = (0, 0);
    for at in 0..=matched.len() {
        let place = matched.get(at).copied().flatten();
        if place.is_none() && at < matched.len() {
            continue;
        }
        let old_end = place.unwrap_or(old);
        if start < at || old_start < old_end {
            gaps.push((old_start..old_end, start..at));
        }
        (old_start, start) = (old_end + 1, at + 1);
    }
    gaps
}

/// Matches what `edited` says is one and the same before and after an edit.
fn align_edited(
    matched: &mut [Option<usize>],
    old: &[&XmlElement],
    new: &[&XmlElement],
    old_gap: Range<usize>,
    new_gap: Range<usize>,
    edited: impl Fn(&XmlElement, &XmlElement) -> bool,
) {
    let found = align(old_gap.len(), new_gap.len(), |a, b| {
        let (old, new) = (old[old_gap.start + a], new[new_gap.start + b]);
        // An equation is replaced whole.
        old.name == new.name && !old.name.starts_with("m:") && edited(old, new)
    });
    for (at, old) in found.into_iter().enumerate() {
        matched[new_gap.start + at] = old.map(|old| old_gap.start + old);
    }
}

/// [`align`]s the elements that are equal before and after an edit.
fn align_equal(old: &[&XmlElement], new: &[&XmlElement], compared: Compared) -> Vec<Option<usize>> {
    // Most of a long document is as it was, and comparing two trees costs far
    // less than hashing them.
    let shorter = old.len().min(new.len());
    let prefix = (0..shorter).take_while(|&at| old[at] == new[at]).count();
    let suffix = (0..shorter - prefix)
        .take_while(|&back| old[old.len() - 1 - back] == new[new.len() - 1 - back])
        .count();
    let (old_middle, new_middle) = (prefix..old.len() - suffix, prefix..new.len() - suffix);
    let keys = |elements: &[&XmlElement]| -> Vec<u64> {
        let key = |element: &&XmlElement| fingerprint(element, compared);
        elements.iter().map(key).collect()
    };
    let old_keys = keys(&old[old_middle.clone()]);
    let new_keys = keys(&new[new_middle.clone()]);
    let middle = align(old_middle.len(), new_middle.len(), |a, b| {
        old_keys[a] == new_keys[b]
    });
    let mut matched: Vec<Option<usize>> = (0..prefix)
        .map(Some)
        .chain(middle.into_iter().map(|at| at.map(|at| prefix + at)))
        .chain((old_middle.end..old.len()).map(Some))
        .collect();
    prefer_new_nodes(&mut matched, old, new, compared);
    matched
}

/// For each new one, the end of the old ones that come before it. `places`
/// has the old ones they are known to be at.
fn old_ends(places: &[Option<usize>], old: usize) -> Vec<usize> {
    let mut end = old;
    let mut ends: Vec<usize> = places
        .iter()
        .rev()
        .map(|place| {
            end = place.map_or(end, |place| place.min(end));
            end
        })
        .collect();
    ends.reverse();
    ends
}

fn cells_of(row: &XmlElement) -> Vec<&XmlElement> {
    elements(&row.children)
        .filter(|cell| cell.name == "w:tc")
        .collect()
}

/// The grid column each cell of a row starts at.
fn cell_columns(cells: &[&XmlElement]) -> Vec<usize> {
    let mut column = 0;
    cells
        .iter()
        .map(|cell| {
            let start = column;
            column += super::table_property_revisions::cell_span(cell);
            start
        })
        .collect()
}

/// How the cells of a row match when it gained or lost the one at grid
/// column `column`, or `None` when it did not.
fn match_without_column(
    old: &[&XmlElement],
    new: &[&XmlElement],
    column: usize,
    compared: Compared,
) -> Option<Vec<Option<usize>>> {
    let inserted = new.len() == old.len() + 1;
    if !inserted && new.len() + 1 != old.len() {
        return None;
    }
    let (longer, shorter) = if inserted { (new, old) } else { (old, new) };
    let at = cell_columns(longer)
        .iter()
        .position(|&start| start == column)?;
    let rest = longer[..at].iter().chain(&longer[at + 1..]);
    if rest
        .zip(shorter)
        .any(|(a, b)| fingerprint(a, compared) != fingerprint(b, compared))
    {
        return None;
    }
    Some(
        (0..new.len())
            .map(|index| match (inserted, index.cmp(&at)) {
                (_, std::cmp::Ordering::Less) => Some(index),
                (true, std::cmp::Ordering::Equal) => None,
                (true, std::cmp::Ordering::Greater) => Some(index - 1),
                (false, _) => Some(index + 1),
            })
            .collect(),
    )
}

/// The one grid column that every row with another number of cells gained or
/// lost. Row by row, empty cells side by side could be told apart differently.
fn changed_column(rows: &[(&XmlElement, &XmlElement)]) -> Option<usize> {
    let rows: Vec<_> = rows
        .iter()
        .map(|(old, new)| (cells_of(old), cells_of(new)))
        .filter(|(old, new)| old.len() != new.len())
        .collect();
    let (old, new) = rows.first()?;
    let columns = cell_columns(if new.len() > old.len() { new } else { old });
    [Compared::Everything, Compared::MergedCell]
        .into_iter()
        .find_map(|compared| {
            columns.iter().copied().find(|&column| {
                rows.iter()
                    .all(|(old, new)| match_without_column(old, new, column, compared).is_some())
            })
        })
}

struct Recorder {
    session: RevisionSession,
    next_id: u32,
    marks: usize,
    /// The range markers and note references in the main story after the
    /// edit. A deleted copy of content that moved goes without them.
    markers: HashSet<(String, String)>,
    /// The changes and comments there were before the edit, by element and id.
    before: HashSet<(String, String)>,
    /// Whether a part has notes that were written without the changes in them.
    has_new_notes: bool,
    /// Above the id of every note, which a copied one takes.
    next_note_id: u32,
    /// Notes whose reference is there twice: once deleted, naming a copy.
    copied_notes: Vec<(NoteKind, String, String)>,
    /// The first id given to a change here, and the next one of a bookmark.
    first_id: u32,
    next_bookmark: u32,
    /// What tells each comment there was from the others.
    comments: KnownComments,
    /// The markers after the edit in the other parts of the file.
    elsewhere: HashSet<(String, String)>,
    caret: Option<Caret>,
}

impl Recorder {
    /// `after` is the main story after the edit.
    fn new(session: RevisionSession, next_id: u32, after: &XmlElement) -> Self {
        let mut markers = HashSet::new();
        collect_markers(after, &mut markers);
        Self {
            session,
            next_id,
            marks: 0,
            before: HashSet::new(),
            has_new_notes: false,
            next_note_id: markers
                .iter()
                .filter(|(name, _)| name.ends_with("noteReference"))
                .filter_map(|(_, id)| id.parse::<u32>().ok())
                .max()
                .map_or(1, |id| id + 1),
            markers,
            copied_notes: Vec::new(),
            first_id: next_id,
            next_bookmark: 1,
            comments: KnownComments::default(),
            elsewhere: HashSet::new(),
            caret: None,
        }
    }

    /// Whether the content that is not the author's own insertion is all
    /// there still, in both, so that nothing between them lacks a mark.
    fn is_recorded(&self, old: &XmlElement, new: &XmlElement) -> bool {
        let read = |root: &XmlElement| {
            let mut content = Vec::new();
            self.read_unmarked(root, &mut content);
            content
        };
        read(old) == read(new)
    }

    fn read_unmarked(&self, element: &XmlElement, content: &mut Vec<u64>) {
        for child in elements(&element.children).filter(|child| is_block(child)) {
            self.read_block(child, content);
        }
    }

    fn read_block(&self, block: &XmlElement, content: &mut Vec<u64>) {
        let push = |content: &mut Vec<u64>, name: &str| {
            let mut hasher = DefaultHasher::default();
            name.hash(&mut hasher);
            content.push(hasher.finish());
        };
        match block.name.as_str() {
            "w:p" => {
                let mut tokens = Vec::new();
                tokenize(&block.children, &mut Vec::new(), &mut tokens);
                content.extend(
                    tokens
                        .iter()
                        .filter(|token| {
                            !token.is_marker
                                && !token
                                    .path
                                    .iter()
                                    .any(|holder| self.is_own_insertion(holder))
                        })
                        .map(|token| token.key),
                );
                let mark = child(block, "w:pPr").and_then(|properties| child(properties, "w:rPr"));
                let is_own = mark.is_some_and(|mark| {
                    elements(&mark.children).any(|revision| self.is_own_insertion(revision))
                });
                if !is_own {
                    push(content, "w:p");
                }
            }
            "w:tbl" => {
                for row in elements(&block.children).filter(|row| row.name == "w:tr") {
                    push(content, "w:tr");
                    for cell in elements(&row.children).filter(|cell| cell.name == "w:tc") {
                        push(content, "w:tc");
                        self.read_unmarked(cell, content);
                    }
                }
            }
            _ => {
                push(content, &block.name);
                for child in elements(contents(block)).filter(|child| is_block(child)) {
                    self.read_block(child, content);
                }
            }
        }
    }

    fn mark(&mut self, name: &str, children: Vec<XmlNode>) -> XmlElement {
        self.marks += 1;
        let mut attributes = vec![new_attribute("w:id", &self.next_id.to_string())];
        self.next_id += 1;
        for (name, value) in [
            ("w:author", &self.session.author),
            ("w:date", &self.session.date),
            ("w16du:dateUtc", &self.session.date_utc),
        ] {
            attributes.extend(value.as_deref().map(|value| new_attribute(name, value)));
        }
        new_element(name, attributes, children)
    }

    fn run_mark(&mut self, change: Change, children: Vec<XmlNode>) -> XmlElement {
        let name = match change {
            Change::Inserted => "w:ins",
            Change::Deleted => "w:del",
        };
        self.mark(name, children)
    }

    /// Whether the change or comment `element` was there before the edit.
    fn is_known(&self, element: &XmlElement) -> bool {
        let id = attribute(element, "w:id").unwrap_or_default();
        self.before
            .contains(&(element.name.clone(), id.to_string()))
    }

    /// Whether the edit itself marked `token` as deleted.
    fn is_deleted_by_edit(&self, token: &Token) -> bool {
        token
            .path
            .iter()
            .any(|holder| takes_out(holder) && !self.is_known(holder))
    }

    /// Whether `revision` inserts what the author now takes out again.
    fn is_own_insertion(&self, revision: &XmlElement) -> bool {
        matches!(revision.name.as_str(), "w:ins" | "w:cellIns")
            && attribute(revision, "w:author") == self.session.author.as_deref()
    }

    /// The story `new` with what changed since `old` marked.
    fn merge_story(&mut self, old: Option<&XmlElement>, new: &XmlElement) -> XmlElement {
        fn collect(element: &XmlElement, known: &mut HashSet<(String, String)>) {
            for child in elements(&element.children) {
                if is_revision(child) || child.name == "w:commentReference" {
                    let id = attribute(child, "w:id").unwrap_or_default();
                    known.insert((child.name.clone(), id.to_string()));
                }
                collect(child, known);
            }
        }
        if let Some(old) = old {
            collect(old, &mut self.before);
        }
        let marks = self.marks;
        let mut merged = self.merged_story(old, new);
        // A note that stays for its deleted mark is a copy of one that is
        // somewhere else now, and has no mark in it.
        let has_old_notes =
            new.name.ends_with("notes") && merged.children.len() > new.children.len();
        if let Some(old) = old.filter(|_| self.marks > marks || has_old_notes) {
            OldPlaces {
                author: self.session.author.as_deref(),
                date: self.session.date.as_deref(),
                comments: &mut self.comments,
                elsewhere: &self.elsewhere,
                copied_notes: &self.copied_notes,
                first_change: self.first_id,
                next_change: &mut self.next_id,
                next_bookmark: &mut self.next_bookmark,
            }
            .keep(old, &mut merged);
        }
        merged
    }

    fn merged_story(&mut self, old: Option<&XmlElement>, new: &XmlElement) -> XmlElement {
        let empty = [XmlNode::Element(new_element("w:p", Vec::new(), Vec::new()))];
        match new.name.as_str() {
            "w:footnotes" | "w:endnotes" => self.merge_notes(old, new),
            "w:document" => {
                let old = old.and_then(|root| child(root, "w:body"));
                let children = new
                    .children
                    .iter()
                    .map(|node| match node {
                        XmlNode::Element(body) if body.name == "w:body" => {
                            let old = old.map_or(&empty[..], |body| &body.children);
                            let mut merged = self.merge_blocks(old, &body.children);
                            self.give_back_section_ends(&mut merged, old);
                            XmlNode::Element(with_children(body, merged))
                        }
                        node => node.clone(),
                    })
                    .collect();
                with_children(new, children)
            }
            _ => {
                let old = old.map_or(&empty[..], |root| &root.children);
                let merged = self.merge_blocks(old, &new.children);
                with_children(new, merged)
            }
        }
    }

    /// A paragraph of `merged` that ends a section where it ended another or
    /// none in `old` was joined with ones after it, into or out of a content
    /// control: it has the mark of the last of those. That mark is the one
    /// that stays, and the paragraph's own the one taken out.
    fn give_back_section_ends(&self, merged: &mut [XmlNode], old: &[XmlNode]) {
        fn paragraphs<'a>(nodes: &'a [XmlNode], out: &mut Vec<&'a XmlElement>) {
            for element in elements(nodes).filter(|element| element.name != "w:tbl") {
                if element.name == "w:p" {
                    out.push(element);
                } else if is_block(element) {
                    paragraphs(contents(element), out);
                }
            }
        }
        fn paragraphs_mut<'a>(nodes: &'a mut [XmlNode], out: &mut Vec<&'a mut XmlElement>) {
            for node in nodes {
                let XmlNode::Element(element) = node else {
                    continue;
                };
                if element.name == "w:p" {
                    out.push(element);
                } else if element.name == "w:sdtContent"
                    || (element.name != "w:tbl" && is_block(element))
                {
                    paragraphs_mut(&mut element.children, out);
                }
            }
        }
        let (mut had, mut kept) = (Vec::new(), Vec::new());
        paragraphs(old, &mut had);
        paragraphs_mut(merged, &mut kept);
        let by_edit = |paragraph: &XmlElement, name: &str| {
            paragraph_mark(paragraph).any(|mark| mark.name == name && !self.is_known(mark))
        };
        kept.retain(|paragraph| !by_edit(paragraph, "w:ins"));
        if kept.len() != had.len() {
            return;
        }
        for at in 0..had.len() {
            if by_edit(kept[at], "w:del") || is_same_section(had[at], kept[at]) {
                continue;
            }
            let joined = kept[at + 1..]
                .iter()
                .take_while(|paragraph| by_edit(paragraph, "w:del"))
                .count();
            let Some(last) = (at + 1..=at + joined)
                .rev()
                .find(|&last| is_same_section(had[last], kept[at]))
            else {
                continue;
            };
            let run = property_element(&mut kept[last].children, "w:pPr", 0);
            let marks = &mut property_element(&mut run.children, "w:rPr", 0).children;
            let is_mark =
                |node: &XmlNode| matches!(node, XmlNode::Element(mark) if mark.name == "w:del");
            let Some(XmlNode::Element(mark)) = marks
                .iter()
                .position(is_mark)
                .map(|mark| marks.remove(mark))
            else {
                continue;
            };
            let paragraph = &mut kept[at].children;
            paragraph
                .retain(|node| !matches!(node, XmlNode::Element(child) if child.name == "w:pPr"));
            if let Some(properties) = child(had[at], "w:pPr") {
                paragraph.insert(0, XmlNode::Element(unbound(properties)));
            }
            set_paragraph_mark(paragraph, Change::Deleted, mark);
        }
    }

    fn merge_notes(&mut self, old: Option<&XmlElement>, new: &XmlElement) -> XmlElement {
        let old_notes: Vec<&XmlElement> =
            old.map_or(Vec::new(), |root| elements(&root.children).collect());
        let id = |note: &XmlElement| attribute(note, "w:id").map(str::to_string);
        let mut children: Vec<XmlNode> = new
            .children
            .iter()
            .map(|node| {
                let XmlNode::Element(note) = node else {
                    return node.clone();
                };
                let Some(old) = old_notes.iter().find(|old| id(old) == id(note)) else {
                    // The changes of others stay in the note it was made from.
                    self.has_new_notes = true;
                    return XmlNode::Element(accepted(note));
                };
                // Its reference was put in anew: the changes made in it before
                // are in the copy that the deleted reference names.
                let is_copied = self.copied_notes.iter().any(|(kind, from, _)| {
                    note.name == kind.note_tag() && Some(from) == id(note).as_ref()
                });
                if is_copied {
                    self.has_new_notes = true;
                    return XmlNode::Element(accepted(note));
                }
                let merged = self.merge_blocks(&old.children, &note.children);
                XmlNode::Element(with_children(note, merged))
            })
            .collect();
        // The mark of a deleted note still names it.
        let kept: HashSet<_> = elements(&new.children).filter_map(id).collect();
        for note in &old_notes {
            if id(note).is_some_and(|id| !kept.contains(&id)) {
                children.push(XmlNode::Element(unbound(note)));
            }
        }
        for (kind, from, to) in &self.copied_notes {
            if new.name != format!("{}s", kind.note_tag()) {
                continue;
            }
            if let Some(note) = old_notes
                .iter()
                .find(|note| id(note).as_ref() == Some(from))
            {
                let mut copy = unbound(note);
                for attribute in &mut copy.attributes {
                    if attribute.name == "w:id" {
                        attribute.value = to.clone();
                    }
                }
                children.push(XmlNode::Element(copy));
            }
        }
        with_children(new, children)
    }

    /// The blocks `new` of a story, cell or text box with what changed since
    /// `old` marked.
    fn merge_blocks(&mut self, old: &[XmlNode], new: &[XmlNode]) -> Vec<XmlNode> {
        let old: Vec<&XmlElement> = elements(old).filter(|element| is_block(element)).collect();
        let blocks: Vec<&XmlElement> = elements(new).filter(|element| is_block(element)).collect();
        let mut matched = align_equal(&old, &blocks, Compared::Everything);
        // What of `new` is read as one run of text and paragraph ends, and
        // what it was before.
        let mut streams: Vec<(Range<usize>, Range<usize>)> = Vec::new();
        let is_paragraph_at = |at: usize| blocks.get(at).is_some_and(|block| block.name == "w:p");
        for (old_gap, new_gap) in gaps(&matched, old.len()) {
            let is_last = !is_paragraph_at(new_gap.end);
            if self.is_split_or_joined(&old[old_gap.clone()], &blocks[new_gap.clone()], is_last) {
                streams.push((old_gap, new_gap));
                continue;
            }
            let lone = old_gap.len() == 1 && new_gap.len() == 1;
            let sections = |blocks: &[&XmlElement]| -> Vec<u64> {
                blocks
                    .iter()
                    .filter_map(|block| section_of(block))
                    .collect()
            };
            let has_same_sections =
                sections(&old[old_gap.clone()]) == sections(&blocks[new_gap.clone()]);
            align_edited(&mut matched, &old, &blocks, old_gap, new_gap, |old, new| {
                let (section, new_section) = (section_of(old), section_of(new));
                let is_same_section = match (section, new_section) {
                    (None, None) => true,
                    (Some(a), Some(b)) => a == b || block_text(old) == block_text(new),
                    _ => false,
                };
                // One that lost all it had is the one that had it, one that
                // ends the same section ended it before, one in which a field
                // of several paragraphs begins or ends is where it did, and a
                // content control is known by its properties. A bookmark is in
                // one place only: taken out with the paragraph it was in, it
                // could not come back there.
                is_same_section
                    && (lone
                        || is_same_control(old, new)
                        || (section.is_some() && has_same_sections)
                        || (open_fields(old) != 0 && open_fields(old) == open_fields(new))
                        || is_emptied(old, new)
                        || is_edited(&block_text(old), &block_text(new))
                        || share_bookmark(old, new))
            });
        }
        // The one above a table has none to join either.
        for at in 1..blocks.len() {
            let (Some(table), None) = (matched[at], matched[at - 1]) else {
                continue;
            };
            let Some(above) = table.checked_sub(1) else {
                continue;
            };
            let is_in_stream = (streams.iter()).any(|(_, stream)| stream.contains(&(at - 1)));
            if blocks[at].name == "w:tbl"
                && blocks[at - 1].name == "w:p"
                && old[above].name == "w:p"
                && section_of(old[above]) == section_of(blocks[at - 1])
                && !is_in_stream
                && !matched.contains(&Some(above))
            {
                matched[at - 1] = Some(above);
            }
        }
        let is_last_streamed = streams
            .last()
            .is_some_and(|(_, stream)| stream.end == blocks.len());
        // The last paragraph has none to join, so its own mark can neither go
        // nor come: it is changed in place.
        if let (false, Some(last_old), Some(last), Some(None)) =
            (is_last_streamed, old.last(), blocks.last(), matched.last())
        {
            let index = old.len() - 1;
            if last_old.name == "w:p" && last.name == "w:p" && !matched.contains(&Some(index)) {
                matched[blocks.len() - 1] = Some(index);
            }
        }
        let ends = old_ends(&matched, old.len());
        let mut out = Vec::with_capacity(new.len());
        if blocks.is_empty() {
            for old in &old {
                out.extend(self.mark_block(old, Change::Deleted).map(XmlNode::Element));
            }
        }
        let mut next_old = 0;
        let mut at = 0;
        let mut streams = streams.into_iter().peekable();
        // What is between the blocks of a stream, each with the next one.
        let mut between: Vec<(XmlNodeId, XmlNode)> = Vec::new();
        for node in new {
            let element = match node {
                XmlNode::Element(element) if is_block(element) => element,
                node => {
                    match streams.peek() {
                        Some((_, stream)) if stream.start < at && at < stream.end => {
                            between.push((blocks[at].id, node.clone()));
                        }
                        _ => out.push(node.clone()),
                    }
                    continue;
                }
            };
            if let Some((_, stream)) = streams.peek().filter(|(_, stream)| stream.start <= at) {
                at += 1;
                if at < stream.end {
                    continue;
                }
                if let Some((old_gap, new_gap)) = streams.next() {
                    next_old = old_gap.end;
                    out.extend(self.merge_stream(
                        &old[old_gap],
                        &blocks[new_gap],
                        std::mem::take(&mut between),
                        !is_paragraph_at(at),
                    ));
                }
                continue;
            }
            // A paragraph deleted right above a table has none to join: the
            // ones a new table replaces go below it.
            if element.name != "w:tbl" || matched[at].is_some() {
                for old in &old[next_old..ends[at]] {
                    out.extend(self.mark_block(old, Change::Deleted).map(XmlNode::Element));
                }
                next_old = ends[at];
            }
            match matched[at] {
                Some(index) => {
                    out.push(XmlNode::Element(self.merge_block(old[index], element)));
                    next_old = index + 1;
                }
                None => {
                    out.extend(
                        self.mark_block(element, Change::Inserted)
                            .map(XmlNode::Element),
                    );
                }
            }
            at += 1;
            if at == blocks.len() {
                for old in &old[next_old..] {
                    out.extend(self.mark_block(old, Change::Deleted).map(XmlNode::Element));
                }
                self.move_last_mark(&mut out, &matched);
            }
        }
        out
    }

    /// Whether the edit that made `new` of `old` split a paragraph or joined
    /// two, so that no paragraph is another one edited: a part of its text
    /// has the mark, and with it the style and the section, of another.
    /// `is_last` when no paragraph comes after them.
    fn is_split_or_joined(&self, old: &[&XmlElement], new: &[&XmlElement], is_last: bool) -> bool {
        let is_known = |block: &&XmlElement| matches!(block.name.as_str(), "w:p" | "w:tbl");
        let sections = |blocks: &[&XmlElement]| -> Vec<_> {
            blocks.iter().map(|block| section_of(block)).collect()
        };
        if !old.iter().chain(new).all(is_known)
            || old.last().is_none_or(|last| last.name != "w:p")
            || new.last().is_none_or(|last| last.name != "w:p")
            || sections(old) == sections(new)
        {
            return false;
        }
        let (old, new) = (block_tokens(old), block_tokens(new));
        let old: Vec<Token> = old.into_iter().filter(|token| !token.is_marker).collect();
        let kept: Vec<Token> = new.into_iter().filter(|token| !token.is_marker).collect();
        let (first, last) = self.ends_in_common(&old, &kept, is_last);
        let ends = |token: Option<&Token>| {
            token.is_none_or(|token| matches!(token.atom, Atom::End(_) | Atom::Block(_)))
        };
        let is_cut = |tokens: &[Token], at: usize| !ends(at.checked_sub(1).map(|at| &tokens[at]));
        let middle = |tokens: &[Token]| {
            // A table is not read as text.
            tokens[first..tokens.len() - last]
                .iter()
                .any(|token| matches!(token.atom, Atom::Block(_)))
        };
        (is_cut(&old, first)
            || (last > 0 && (is_cut(&old, old.len() - last) || is_cut(&kept, kept.len() - last))))
            && !(middle(&old) && middle(&kept))
    }

    /// How many pieces `old` and `new` begin and end with in common. With
    /// `is_last` no paragraph comes after them that the last one could join,
    /// so its mark is the same one.
    fn ends_in_common(&self, old: &[Token], new: &[Token], is_last: bool) -> (usize, usize) {
        fn end<'a>(token: Option<&Token<'a>>) -> Option<&'a XmlElement> {
            match token?.atom {
                Atom::End(paragraph) => Some(paragraph),
                _ => None,
            }
        }
        let is_same_mark = match (end(old.last()), end(new.last())) {
            (Some(old), Some(new)) => is_last || is_same_section(old, new),
            _ => false,
        };
        let mark = usize::from(is_same_mark);
        let shorter = old.len().min(new.len()) - mark;
        let first = (0..shorter)
            .take_while(|&at| self.is_same_piece(&old[at], &new[at]))
            .count();
        let last = (mark..shorter + mark - first)
            .take_while(|&back| {
                self.is_same_piece(&old[old.len() - 1 - back], &new[new.len() - 1 - back])
            })
            .count();
        (first, last + mark)
    }

    /// Whether `new` can be the piece `old` after the edit.
    fn is_same_piece(&self, old: &Token, new: &Token) -> bool {
        // What is deleted already does not come back, and text that was
        // deleted elsewhere is not the text that was here.
        old.key == new.key
            && match (old.is_deleted(), new.is_deleted()) {
                (false, true) => self.is_deleted_by_edit(new),
                (true, false) => false,
                _ => true,
            }
    }

    /// The blocks `new` that an edit made of `old` by splitting or joining
    /// paragraphs, with what changed marked. The end of a paragraph is a
    /// piece like its text: the part after a split keeps the mark that was
    /// there, and the new mark is the one put in. `between` has what is to go
    /// before which block.
    fn merge_stream(
        &mut self,
        old: &[&XmlElement],
        new: &[&XmlElement],
        between: Vec<(XmlNodeId, XmlNode)>,
        is_last: bool,
    ) -> Vec<XmlNode> {
        let mut inline = Inline {
            between: between.into(),
            ..Inline::default()
        };
        let (old, new) = (block_tokens(old), block_tokens(new));
        self.merge_tokens(&mut inline, old, new, Pieces::OfBlocks { is_last });
        inline.blocks
    }

    /// The last paragraph of a story keeps its mark. When it was put in or taken
    /// out with the ones before it, the change begins at the mark of the
    /// paragraph they follow, as when Enter puts them in or Backspace takes them.
    fn move_last_mark(&mut self, out: &mut [XmlNode], matched: &[Option<usize>]) {
        fn marks_of(node: &XmlNode) -> impl DoubleEndedIterator<Item = &XmlElement> {
            let marks: Vec<&XmlElement> = match node {
                XmlNode::Element(paragraph) => paragraph_mark(paragraph)
                    .filter(|mark| is_revision(mark))
                    .collect(),
                _ => Vec::new(),
            };
            marks.into_iter()
        }
        let blocks: Vec<usize> = (0..out.len())
            .filter(|&at| matches!(&out[at], XmlNode::Element(element) if is_block(element)))
            .collect();
        let Some(&last) = blocks.last() else {
            return;
        };
        let is_paragraph =
            |node: &XmlNode| matches!(node, XmlNode::Element(element) if element.name == "w:p");
        let kept_last =
            matched.last().is_some_and(Option::is_some) && blocks.len() == matched.len();
        if kept_last || !is_paragraph(&out[last]) {
            return;
        }
        let Some(mark) = marks_of(&out[last]).next_back().cloned() else {
            return;
        };
        // A table that came with them goes with them.
        let is_table = |node: &XmlNode| {
            matches!(node, XmlNode::Element(table) if table.name == "w:tbl"
                && elements(&table.children)
                    .filter(|row| row.name == "w:tr")
                    .all(|row| child(row, "w:trPr").is_some_and(|row| child(row, &mark.name).is_some())))
        };
        let group = blocks
            .iter()
            .rev()
            .take_while(|&&at| {
                is_table(&out[at])
                    || (is_paragraph(&out[at]) && marks_of(&out[at]).any(|m| m.name == mark.name))
            })
            .count();
        if let XmlNode::Element(paragraph) = &mut out[last] {
            let properties = property_element(&mut paragraph.children, "w:pPr", 0);
            let run = property_element(&mut properties.children, "w:rPr", 0);
            run.children
                .retain(|node| !matches!(node, XmlNode::Element(child) if child.name == mark.name));
        }
        let before = (blocks.len() > group).then(|| blocks[blocks.len() - group - 1]);
        if let Some(XmlNode::Element(paragraph)) = before.map(|at| &mut out[at]) {
            if paragraph.name == "w:p" {
                let change = if mark.name == "w:ins" {
                    Change::Inserted
                } else {
                    Change::Deleted
                };
                let had = child(paragraph, "w:pPr").cloned();
                set_paragraph_mark(&mut paragraph.children, change, mark);
                // Without what was put in, this is the mark of that paragraph.
                if let (Change::Inserted, XmlNode::Element(end)) = (change, &mut out[last]) {
                    let was = new_element(
                        "w:p",
                        Vec::new(),
                        had.map(XmlNode::Element).into_iter().collect(),
                    );
                    if let Some(recorded) =
                        self.recorded_properties(&was, end, "w:pPr", &["w:rPr", "w:sectPr"])
                    {
                        *property_element(&mut end.children, "w:pPr", 0) = recorded;
                    }
                }
            }
        }
    }

    fn merge_block(&mut self, old: &XmlElement, new: &XmlElement) -> XmlElement {
        if old == new
            || fingerprint(old, Compared::Everything) == fingerprint(new, Compared::Everything)
        {
            return new.clone();
        }
        match new.name.as_str() {
            "w:p" => self.merge_paragraph(old, new),
            "w:tbl" => self.merge_table(old, new),
            _ => {
                let merged = self.merge_blocks(contents(old), contents(new));
                containing(new, merged)
            }
        }
    }

    /// `block` put in or taken out whole. `None` when the author takes out
    /// what they had put in.
    fn mark_block(&mut self, block: &XmlElement, change: Change) -> Option<XmlElement> {
        match block.name.as_str() {
            "w:p" => self.mark_paragraph(block, change),
            // A revision needs a paragraph to be in.
            "m:oMathPara" | "m:oMath" => {
                let content = vec![XmlNode::Element(block.clone())];
                self.mark_paragraph(&new_element("w:p", Vec::new(), content), change)
            }
            "w:tbl" => {
                let mut rows = 0;
                let children = block
                    .children
                    .iter()
                    .filter_map(|node| match node {
                        XmlNode::Element(row) if row.name == "w:tr" => {
                            let row = self.mark_row(row, change)?;
                            rows += 1;
                            Some(XmlNode::Element(row))
                        }
                        node => Some(node.clone()),
                    })
                    .collect();
                (rows > 0).then(|| self.copy(with_children(block, children), change))
            }
            _ => {
                let children: Vec<XmlNode> = contents(block)
                    .iter()
                    .filter_map(|node| match node {
                        XmlNode::Element(block) if is_block(block) => {
                            self.mark_block(block, change).map(XmlNode::Element)
                        }
                        node => Some(node.clone()),
                    })
                    .collect();
                if !elements(&children).any(is_block) {
                    return None;
                }
                Some(self.copy(containing(block, children), change))
            }
        }
    }

    fn copy(&self, element: XmlElement, change: Change) -> XmlElement {
        match change {
            Change::Inserted => element,
            Change::Deleted => unbound(&element),
        }
    }

    fn mark_paragraph(&mut self, paragraph: &XmlElement, change: Change) -> Option<XmlElement> {
        let mut children = self.mark_inline(&paragraph.children, change);
        let mark = child(paragraph, "w:pPr").and_then(|properties| child(properties, "w:rPr"));
        let is_own = mark.is_some_and(|mark| {
            elements(&mark.children).any(|revision| self.is_own_insertion(revision))
        });
        if change == Change::Deleted
            && is_own
            && !elements(&children).any(|child| child.name != "w:pPr" && !is_marker(child))
        {
            return None;
        }
        let name = match change {
            Change::Inserted => "w:ins",
            Change::Deleted => "w:del",
        };
        let mark = self.mark(name, Vec::new());
        if change == Change::Inserted {
            if let Some(XmlNode::Element(properties)) = children.first_mut() {
                if properties.name == "w:pPr" {
                    *properties = accepted(properties);
                }
            }
        }
        set_paragraph_mark(&mut children, change, mark);
        Some(self.copy(with_children(paragraph, children), change))
    }

    /// Inline content put in or taken out whole.
    fn mark_inline(&mut self, nodes: &[XmlNode], change: Change) -> Vec<XmlNode> {
        let mut out = Vec::new();
        let mut runs = Vec::new();
        self.mark_nodes(nodes, change, &mut runs, &mut out);
        self.close_runs(change, &mut runs, &mut out);
        out
    }

    fn close_runs(&mut self, change: Change, runs: &mut Vec<XmlNode>, out: &mut Vec<XmlNode>) {
        if !runs.is_empty() {
            let mark = self.run_mark(change, std::mem::take(runs));
            out.push(XmlNode::Element(mark));
        }
    }

    fn mark_nodes(
        &mut self,
        nodes: &[XmlNode],
        change: Change,
        runs: &mut Vec<XmlNode>,
        out: &mut Vec<XmlNode>,
    ) {
        for node in nodes {
            let XmlNode::Element(element) = node else {
                continue;
            };
            match element.name.as_str() {
                "w:proofErr" => {}
                "w:r" if child(element, "w:commentReference").is_some() => {
                    // It goes with the content it is in.
                    runs.extend(self.copied_marker(element, change).map(XmlNode::Element));
                }
                "w:r" => runs.push(XmlNode::Element(self.marked_run(element, change))),
                "m:oMath" | "m:oMathPara" => runs.push(node.clone()),
                "w:fldSimple" => {
                    self.mark_nodes(&complex_field(element), change, runs, out);
                }
                _ if is_revision(element) => match change {
                    Change::Inserted if takes_out(element) => {}
                    Change::Inserted => self.mark_nodes(&element.children, change, runs, out),
                    Change::Deleted if self.is_own_insertion(element) => {}
                    Change::Deleted if takes_out(element) => {
                        self.close_runs(change, runs, out);
                        out.push(node.clone());
                    }
                    Change::Deleted => {
                        self.close_runs(change, runs, out);
                        let children = self.mark_inline(&element.children, change);
                        out.push(XmlNode::Element(with_children(element, children)));
                    }
                },
                _ if is_inline_container(element) => {
                    self.close_runs(change, runs, out);
                    let children = self.mark_inline(contents(element), change);
                    if !children.is_empty() {
                        out.push(XmlNode::Element(containing(element, children)));
                    }
                }
                _ if is_marker(element) => {
                    if let Some(marker) = self.copied_marker(element, change) {
                        self.close_runs(change, runs, out);
                        out.push(XmlNode::Element(marker));
                    }
                }
                _ => {
                    self.close_runs(change, runs, out);
                    out.push(node.clone());
                }
            }
        }
    }

    /// What a copy has for the marker `element` is or, for a run, holds. One
    /// still in the story after the edit has no place in a deleted copy too.
    fn copied_marker(&self, element: &XmlElement, change: Change) -> Option<XmlElement> {
        let marker = child(element, "w:commentReference").unwrap_or(element);
        let is_there_still = change == Change::Deleted
            && attribute(marker, "w:id")
                .is_some_and(|id| self.markers.contains(&(marker.name.clone(), id.into())));
        (!is_there_still).then(|| element.clone())
    }

    fn marked_run(&mut self, run: &XmlElement, change: Change) -> XmlElement {
        if change == Change::Inserted {
            return accepted(run);
        }
        let children = run
            .children
            .iter()
            .map(|node| self.deleted_child(node))
            .collect();
        unbound(&with_children(run, children))
    }

    /// Deletes what was inserted in the base of the deleted `ruby` there too.
    /// A run is what the innermost change around it says, and accepting the
    /// deletion would leave it in.
    fn delete_insertions_in(&mut self, ruby: &mut XmlElement) {
        for node in &mut ruby.children {
            if let XmlNode::Element(base) = node {
                if base.name == "w:rubyBase" {
                    self.delete_inserted(base, false);
                }
            }
        }
    }

    fn delete_inserted(&mut self, holder: &mut XmlElement, is_inserted: bool) {
        let mut runs = Vec::new();
        for mut node in std::mem::take(&mut holder.children) {
            let change = match &mut node {
                XmlNode::Element(element) if is_revision(element) => Some(element),
                _ => None,
            };
            match change {
                Some(change) => {
                    if !takes_out(change) {
                        self.delete_inserted(change, true);
                    }
                    self.close_runs(Change::Deleted, &mut runs, &mut holder.children);
                    holder.children.push(node);
                }
                None if is_inserted => runs.push(node),
                None => holder.children.push(node),
            }
        }
        self.close_runs(Change::Deleted, &mut runs, &mut holder.children);
    }

    /// The child `node` of a run once the run is deleted.
    fn deleted_child(&mut self, node: &XmlNode) -> XmlNode {
        let XmlNode::Element(element) = node else {
            return node.clone();
        };
        let mut element = unbound(element);
        match element.name.as_str() {
            "w:t" | "w:instrText" => delete_text(&mut element),
            "w:ruby" => {
                delete_texts(&mut element);
                self.delete_insertions_in(&mut element);
            }
            _ => {
                let copied = note_reference(&element)
                    .map(|(kind, id)| (kind, id.to_string()))
                    .filter(|(_, id)| self.markers.contains(&(element.name.clone(), id.clone())));
                if let Some((kind, id)) = copied {
                    let copy = self.next_note_id.to_string();
                    self.next_note_id += 1;
                    self.markers.insert((element.name.clone(), copy.clone()));
                    for attribute in &mut element.attributes {
                        if attribute.name == "w:id" {
                            attribute.value = copy.clone();
                        }
                    }
                    self.copied_notes.push((kind, id, copy));
                }
            }
        }
        XmlNode::Element(element)
    }

    fn merge_table(&mut self, old: &XmlElement, new: &XmlElement) -> XmlElement {
        let is_row = |element: &&XmlElement| element.name == "w:tr";
        let old_rows: Vec<&XmlElement> = elements(&old.children).filter(is_row).collect();
        let rows: Vec<&XmlElement> = elements(&new.children).filter(is_row).collect();
        let same_count = old_rows.len() == rows.len();
        let mut matched = align_elements(&old_rows, &rows, Compared::CellContent, |old, new| {
            let cells = |row: &XmlElement| -> Vec<u64> {
                elements(&row.children)
                    .filter(|cell| cell.name == "w:tc" && !block_text(cell).is_empty())
                    .map(|cell| fingerprint(cell, Compared::CellContent))
                    .collect()
            };
            let (old, new) = (cells(old), cells(new));
            same_count
                || (old.is_empty() && new.is_empty())
                || old.iter().any(|cell| new.contains(cell))
        });
        self.part_from_inserted(&mut matched, &old_rows, &rows, "w:trPr");
        let pairs: Vec<_> = matched
            .iter()
            .zip(&rows)
            .filter_map(|(old, new)| Some((old_rows[(*old)?], *new)))
            .collect();
        let changed_column = changed_column(&pairs);
        let ends = old_ends(&matched, old_rows.len());
        let columns = |table: &XmlElement| {
            child(table, "w:tblGrid").map_or(0, |grid| elements(&grid.children).count())
        };
        // A deleted column is still there until it is accepted.
        let grid = if columns(old) > columns(new) {
            child(old, "w:tblGrid").map(unbound)
        } else {
            None
        };
        let mut out = Vec::new();
        let (mut at, mut next_old) = (0, 0);
        for node in &new.children {
            match node {
                XmlNode::Element(row) if row.name == "w:tr" => {
                    for old in &old_rows[next_old..ends[at]] {
                        out.extend(self.mark_row(old, Change::Deleted).map(XmlNode::Element));
                    }
                    next_old = ends[at];
                    if let Some(index) = matched[at] {
                        let merged = self.merge_row(old_rows[index], row, changed_column);
                        out.push(XmlNode::Element(merged));
                        next_old = index + 1;
                    } else {
                        out.extend(self.mark_row(row, Change::Inserted).map(XmlNode::Element));
                    }
                    at += 1;
                    if at == rows.len() {
                        for old in &old_rows[next_old..] {
                            out.extend(self.mark_row(old, Change::Deleted).map(XmlNode::Element));
                        }
                    }
                }
                XmlNode::Element(element) if element.name == "w:tblGrid" => {
                    out.push(XmlNode::Element(
                        grid.clone().unwrap_or_else(|| element.clone()),
                    ));
                }
                node => out.push(node.clone()),
            }
        }
        with_children(new, out)
    }

    /// Whether the author inserted `part`, a row or cell with `properties`.
    fn is_own_part(&self, part: &XmlElement, properties: &str) -> bool {
        child(part, properties).is_some_and(|properties| {
            elements(&properties.children).any(|revision| self.is_own_insertion(revision))
        })
    }

    /// Leaves in `matched` no row or cell that was there before the author's
    /// changes with one the author inserted: rejecting the insertion would
    /// take what moved into it, or leave a cell that was never there.
    fn part_from_inserted(
        &self,
        matched: &mut [Option<usize>],
        old: &[&XmlElement],
        new: &[&XmlElement],
        properties: &str,
    ) {
        for (matched, new) in matched.iter_mut().zip(new) {
            let is_other = |index: usize| {
                self.is_own_part(old[index], properties) != self.is_own_part(new, properties)
            };
            if matched.is_some_and(is_other) {
                *matched = None;
            }
        }
    }

    fn mark_row(&mut self, row: &XmlElement, change: Change) -> Option<XmlElement> {
        if change == Change::Deleted && self.is_own_part(row, "w:trPr") {
            return None;
        }
        let mut children: Vec<XmlNode> = row
            .children
            .iter()
            .map(|node| match node {
                XmlNode::Element(cell) if cell.name == "w:tc" => {
                    let blocks = self.mark_cell_blocks(cell, change);
                    XmlNode::Element(with_children(cell, blocks))
                }
                node => node.clone(),
            })
            .collect();
        let is_deleted = change == Change::Deleted
            && child(row, "w:trPr").is_some_and(|properties| child(properties, "w:del").is_some());
        if is_deleted {
            // Its mark is there already.
            return Some(self.copy(with_children(row, children), change));
        }
        let mark = self.run_mark(change, Vec::new());
        let at = elements(&row.children)
            .take_while(|element| element.name == "w:tblPrEx")
            .count();
        let properties = property_element(&mut children, "w:trPr", at);
        properties.children.retain(|node| {
            !matches!(node, XmlNode::Element(element)
                if is_revision(element) && change == Change::Inserted)
        });
        insert_before(properties, &["w:trPrChange"], mark);
        Some(self.copy(with_children(row, children), change))
    }

    fn mark_cell_blocks(&mut self, cell: &XmlElement, change: Change) -> Vec<XmlNode> {
        let mut blocks: Vec<XmlNode> = cell
            .children
            .iter()
            .filter_map(|node| match node {
                XmlNode::Element(block) if is_block(block) => {
                    self.mark_block(block, change).map(XmlNode::Element)
                }
                node => Some(node.clone()),
            })
            .collect();
        if elements(&blocks)
            .last()
            .is_none_or(|last| last.name != "w:p")
        {
            blocks.push(XmlNode::Element(new_element("w:p", Vec::new(), Vec::new())));
        }
        blocks
    }

    fn merge_row(
        &mut self,
        old: &XmlElement,
        new: &XmlElement,
        changed_column: Option<usize>,
    ) -> XmlElement {
        let old_cells = cells_of(old);
        let cells = cells_of(new);
        let same_count = old_cells.len() == cells.len();
        let content = |cell: &XmlElement| fingerprint(cell, Compared::CellContent);
        let mut matched = changed_column
            .and_then(|column| {
                match_without_column(&old_cells, &cells, column, Compared::MergedCell)
            })
            .unwrap_or_else(|| {
                align_elements(&old_cells, &cells, Compared::MergedCell, |old, new| {
                    same_count
                        || content(old) == content(new)
                        || is_edited(&block_text(old), &block_text(new))
                })
            });
        self.part_from_inserted(&mut matched, &old_cells, &cells, "w:tcPr");
        let ends = old_ends(&matched, old_cells.len());
        let mut out = Vec::new();
        let (mut at, mut next_old) = (0, 0);
        for node in &new.children {
            let XmlNode::Element(cell) = node else {
                out.push(node.clone());
                continue;
            };
            if cell.name != "w:tc" {
                out.push(node.clone());
                continue;
            }
            for old in &old_cells[next_old..ends[at]] {
                out.extend(self.mark_cell(old, Change::Deleted).map(XmlNode::Element));
            }
            next_old = ends[at];
            if let Some(index) = matched[at] {
                let mut children = self.merge_blocks(&old_cells[index].children, &cell.children);
                if elements(&children)
                    .last()
                    .is_none_or(|last| last.name != "w:p")
                {
                    children.push(XmlNode::Element(new_element("w:p", Vec::new(), Vec::new())));
                }
                self.record_properties(
                    old_cells[index],
                    cell,
                    "w:tcPr",
                    &["w:cellIns", "w:cellDel", "w:cellMerge"],
                    &mut children,
                );
                out.push(XmlNode::Element(with_children(cell, children)));
                next_old = index + 1;
            } else {
                out.extend(self.mark_cell(cell, Change::Inserted).map(XmlNode::Element));
            }
            at += 1;
            if at == cells.len() {
                for old in &old_cells[next_old..] {
                    out.extend(self.mark_cell(old, Change::Deleted).map(XmlNode::Element));
                }
            }
        }
        self.record_properties(old, new, "w:trPr", &["w:ins", "w:del"], &mut out);
        with_children(new, out)
    }

    fn mark_cell(&mut self, cell: &XmlElement, change: Change) -> Option<XmlElement> {
        if change == Change::Deleted && self.is_own_part(cell, "w:tcPr") {
            return None;
        }
        // Its paragraphs go with the cell, so their marks need none.
        let mut children: Vec<XmlNode> = cell
            .children
            .iter()
            .map(|node| match node {
                XmlNode::Element(block) if block.name == "w:p" => {
                    let children = self.mark_inline(&block.children, change);
                    XmlNode::Element(with_children(block, children))
                }
                node => node.clone(),
            })
            .collect();
        let name = match change {
            Change::Inserted => "w:cellIns",
            Change::Deleted => "w:cellDel",
        };
        let properties = property_element(&mut children, "w:tcPr", 0);
        if child(properties, name).is_some() {
            return Some(self.copy(with_children(cell, children), change));
        }
        let mark = self.mark(name, Vec::new());
        insert_before(properties, &["w:cellMerge", "w:tcPrChange"], mark);
        Some(self.copy(with_children(cell, children), change))
    }

    fn merge_paragraph(&mut self, old: &XmlElement, new: &XmlElement) -> XmlElement {
        let mut old_tokens = Vec::new();
        tokenize(&old.children, &mut Vec::new(), &mut old_tokens);
        let mut tokens = Vec::new();
        tokenize(&new.children, &mut Vec::new(), &mut tokens);
        let mut inline = Inline::default();
        self.merge_tokens(&mut inline, old_tokens, tokens, Pieces::OfParagraph(new.id));
        let mut children = self.kept_mark(old, new);
        children.extend(inline.finish(self));
        with_children(new, children)
    }

    /// Puts the pieces `tokens` together with what changed since they were
    /// `old_tokens` marked.
    fn merge_tokens<'a>(
        &mut self,
        inline: &mut Inline<'a>,
        mut old_tokens: Vec<Token<'a>>,
        mut tokens: Vec<Token<'a>>,
        pieces: Pieces,
    ) {
        // Where each marker was among the rest.
        let mut markers = HashMap::new();
        let mut old_markers = Vec::new();
        let mut at = 0;
        old_tokens.retain(|token: &Token| {
            if token.is_marker {
                markers.insert(token.key, at);
                old_markers.push((at, token.clone()));
            } else {
                at += 1;
            }
            !token.is_marker
        });
        let emptied = emptied_bookmarks(&tokens, &markers);
        let order: HashMap<u64, usize> = (old_markers.iter().enumerate())
            .map(|(at, (_, token))| (token.key, at))
            .collect();
        let mut matched = if let Pieces::OfBlocks { is_last } = pieces {
            let kept: Vec<usize> = (0..tokens.len())
                .filter(|&at| !tokens[at].is_marker)
                .collect();
            let unmarked: Vec<Token> = kept.iter().map(|&at| tokens[at].clone()).collect();
            let (first, last) = self.ends_in_common(&old_tokens, &unmarked, is_last);
            let mut matched = vec![None; tokens.len()];
            for at in 0..first {
                matched[kept[at]] = Some(at);
            }
            for back in 1..=last {
                matched[kept[kept.len() - back]] = Some(old_tokens.len() - back);
            }
            matched
        } else {
            align_tokens(&old_tokens, &tokens, |old, new| {
                self.is_same_piece(old, new)
            })
        };
        put_markers_in_order(&mut tokens, &matched, &markers);
        put_in_last_emptied_comment(&mut tokens, &mut matched, &markers);
        // A bookmark that had text and has none any more stays around the text
        // that is taken out, wherever the edit left it.
        (tokens, matched) = std::iter::zip(tokens, matched)
            .filter(|(token, _)| {
                let marker = marker_of(token).filter(|_| emptied.contains(&token.key));
                let place = marker.and_then(|marker| {
                    Some((marker.name.clone(), attribute(marker, "w:id")?.to_string()))
                });
                place.is_none_or(|place| !self.markers.remove(&place))
            })
            .unzip();
        let mut lost = self
            .lost_markers(&old_tokens, old_markers, &tokens)
            .into_iter()
            .map(|(at, token)| ((at, order[&token.key]), token))
            .peekable();
        // A marker the edit moved past text that stays is not before that text
        // any more.
        let mut after = 0;
        let places: Vec<Option<usize>> = tokens
            .iter()
            .zip(&matched)
            .map(|(token, matched)| {
                after = matched.map_or(after, |index| index + 1);
                let place = || markers.get(&token.key).map(|&place| after.max(place));
                matched.or_else(|| token.is_marker.then(place).flatten())
            })
            .collect();
        let mut ends = old_ends(&places, old_tokens.len());
        keep_controls_whole(&mut ends, &old_tokens, &tokens, &places);
        // A paragraph deleted right above a table has none to join: the ones a
        // new table replaces go below it.
        let table = (0..tokens.len())
            .rev()
            .find(|&at| matched[at].is_none() && matches!(tokens[at].atom, Atom::Block(_)));
        if let Some(table) = table {
            let first = (0..table)
                .rev()
                .find_map(|at| matched[at])
                .map_or(0, |old| old + 1);
            for end in &mut ends[..=table] {
                *end = first.min(*end);
            }
        }
        let next_paragraph = |at: usize| match pieces {
            Pieces::OfParagraph(paragraph) => Some(paragraph),
            Pieces::OfBlocks { .. } => tokens[at..].iter().find_map(|token| match token.atom {
                Atom::End(paragraph) => Some(paragraph.id),
                _ => None,
            }),
        };
        // The first marker that is still to come before the next text that
        // stays: a lost one that was behind it stays so.
        let mut to_come: Vec<Option<(usize, usize)>> = vec![None; tokens.len() + 1];
        for (at, token) in tokens.iter().enumerate().rev() {
            if matched[at].is_some() {
                continue;
            }
            let own = markers.get(&token.key).map(|&was| (was, order[&token.key]));
            to_come[at] = own.into_iter().chain(to_come[at + 1]).min();
        }
        let mut paragraph = next_paragraph(0);
        let mut next_old = 0;
        // How much was read of the new paragraph.
        let mut read = 0;
        let mut caret = self.caret;
        for (at, token) in tokens.iter().enumerate() {
            if caret.is_some_and(|c| Some(c.paragraph) == paragraph && read >= c.offset) {
                caret = None;
                self.place_caret(inline, matches!(pieces, Pieces::OfBlocks { .. }));
            }
            for (index, old) in old_tokens.iter().enumerate().take(ends[at]).skip(next_old) {
                self.push_lost(inline, &mut lost, (index, usize::MAX));
                self.push_deleted(inline, old);
            }
            next_old = next_old.max(ends[at]);
            let end = to_come[at].filter(|(was, _)| *was == next_old);
            self.push_lost(inline, &mut lost, end.unwrap_or((next_old, usize::MAX)));
            match matched[at] {
                Some(index) => {
                    let old = &old_tokens[index];
                    let merged = self.merge_boxes(old, token);
                    self.push_kept(inline, old, token, merged);
                    next_old = index + 1;
                }
                None if token.is_marker
                    && !markers.contains_key(&token.key)
                    && marker_of(token).is_some_and(|marker| {
                        // It came along with text from elsewhere. A new one is
                        // no change to the text.
                        marker.name == "w:commentReference" && self.is_known(marker)
                    }) =>
                {
                    inline.push(self, token, Some(Change::Inserted), Side::New, None);
                }
                // The edit wrote over text that was deleted before it, which
                // stays as it was, or made a copy of it.
                None if token.is_deleted() && !token.is_marker => {}
                None if token.is_marker
                    || token
                        .path
                        .iter()
                        .any(|holder| self.is_own_insertion(holder)) =>
                {
                    inline.push(self, token, None, Side::New, None);
                }
                None => {
                    // Inside someone else's insertion it is no part of it.
                    let token = Token {
                        path: token
                            .path
                            .iter()
                            .copied()
                            .filter(|holder| !is_revision(holder))
                            .collect(),
                        ..token.clone()
                    };
                    inline.push(self, &token, Some(Change::Inserted), Side::New, None);
                }
            }
            read += token.len();
            if matches!(token.atom, Atom::End(_)) {
                read = 0;
                paragraph = next_paragraph(at + 1);
            }
        }
        if caret.is_some_and(|c| Some(c.paragraph) == paragraph) {
            self.place_caret(inline, false);
        }
        for (index, old) in old_tokens.iter().enumerate().skip(next_old) {
            self.push_lost(inline, &mut lost, (index, usize::MAX));
            self.push_deleted(inline, old);
        }
        self.push_lost(inline, &mut lost, (old_tokens.len(), usize::MAX));
    }

    /// Notes that the caret is where `inline` is now, which with `is_split`
    /// can be in a part of the paragraph that was there.
    fn place_caret(&mut self, inline: &mut Inline, is_split: bool) {
        if let Some(caret) = self.caret.as_mut() {
            caret.marked = Some(inline.length);
            inline.caret = is_split.then_some(caret.paragraph);
        }
    }

    /// The mark of the paragraph `new`, which was that of `old`.
    fn kept_mark(&mut self, old: &XmlElement, new: &XmlElement) -> Vec<XmlNode> {
        let mut children: Vec<XmlNode> = self
            .recorded_properties(old, new, "w:pPr", &["w:rPr", "w:sectPr"])
            .map(XmlNode::Element)
            .into_iter()
            .collect();
        // A change of the mark of another paragraph that the edit put here is
        // no change of this one.
        let had = |name: &str| paragraph_mark(old).any(|mark| mark.name == name);
        if let Some(XmlNode::Element(properties)) = children.first_mut() {
            for node in &mut properties.children {
                if let XmlNode::Element(run) = node {
                    if run.name == "w:rPr" {
                        run.children.retain(|node| {
                            !matches!(node, XmlNode::Element(mark)
                                if is_revision(mark) && !had(&mark.name) && self.is_known(mark))
                        });
                    }
                }
            }
        }
        // What another change did to its mark before stays, though the edit
        // brought the mark from elsewhere.
        for mark in paragraph_mark(old).filter(|mark| is_revision(mark)) {
            let is_kept = child(new, "w:pPr")
                .and_then(|properties| child(properties, "w:rPr"))
                .is_some_and(|run| child(run, &mark.name).is_some());
            if !is_kept {
                let change = if takes_out(mark) {
                    Change::Deleted
                } else {
                    Change::Inserted
                };
                set_paragraph_mark(&mut children, change, mark.clone());
            }
        }
        children
    }

    /// The paragraph that ends with the mark of `paragraph`, which was that
    /// of `was`, put in, taken out or there still.
    fn ended_paragraph(
        &mut self,
        paragraph: &XmlElement,
        was: Option<&XmlElement>,
        change: Option<Change>,
        content: &mut Vec<XmlNode>,
    ) -> XmlElement {
        let mut children = match was {
            Some(was) => self.kept_mark(was, paragraph),
            None => child(paragraph, "w:pPr")
                .map(|properties| match change {
                    Some(Change::Inserted) => accepted(properties),
                    _ => properties.clone(),
                })
                .map(XmlNode::Element)
                .into_iter()
                .collect(),
        };
        children.append(content);
        if let Some(change) = change {
            let name = match change {
                Change::Inserted => "w:ins",
                Change::Deleted => "w:del",
            };
            let mark = self.mark(name, Vec::new());
            set_paragraph_mark(&mut children, change, mark);
        }
        let paragraph = with_children(paragraph, children);
        match change {
            Some(change) => self.copy(paragraph, change),
            None => paragraph,
        }
    }

    /// The markers of comments and the like that the edit took out of a
    /// paragraph with its text, `old`, each with its place in it. The text
    /// stays as deleted, and what is said about it stays with it. Of what the
    /// author had put in nothing stays.
    fn lost_markers<'a>(
        &self,
        old: &[Token<'a>],
        markers: Vec<(usize, Token<'a>)>,
        new: &[Token],
    ) -> Vec<(usize, Token<'a>)> {
        fn comment<'a>(token: &Token<'a>) -> Option<&'a str> {
            let marker = marker_of(token)?;
            marker
                .name
                .starts_with("w:comment")
                .then(|| attribute(marker, "w:id"))?
        }
        let kept: HashSet<u64> = new
            .iter()
            .filter(|token| token.is_marker)
            .map(|token| token.key)
            .collect();
        let stays = |id: &str| {
            let mut places = markers
                .iter()
                .filter(|(_, marker)| comment(marker) == Some(id))
                .map(|(at, marker)| (*at, marker_of(marker).map(|marker| &*marker.name)));
            let of = |name: &str| {
                places
                    .clone()
                    .find(|(_, marker)| *marker == Some(name))
                    .map(|(at, _)| at)
            };
            let start = of("w:commentRangeStart").unwrap_or(0);
            let end = of("w:commentRangeEnd").unwrap_or(old.len());
            places.next().is_some()
                && (start >= end
                    || old[start..end].iter().any(|token| {
                        !token
                            .path
                            .iter()
                            .any(|holder| self.is_own_insertion(holder))
                    }))
        };
        markers
            .iter()
            .filter(|(_, token)| {
                !kept.contains(&token.key)
                    && marker_of(token).is_some_and(|marker| attribute(marker, "w:id").is_some())
                    && comment(token).is_none_or(stays)
            })
            .cloned()
            .collect()
    }

    /// Puts in the [`Self::lost_markers`] before `end`, a place and which of
    /// the markers.
    fn push_lost<'a>(
        &mut self,
        inline: &mut Inline<'a>,
        lost: &mut std::iter::Peekable<impl Iterator<Item = ((usize, usize), Token<'a>)>>,
        end: (usize, usize),
    ) {
        while let Some((_, token)) = lost.next_if(|(at, _)| *at < end) {
            let Some(marker) = marker_of(&token) else {
                continue;
            };
            let copy = self.copied_marker(marker, Change::Deleted);
            let Some(copy) = copy else {
                continue;
            };
            let change = (marker.name == "w:commentReference" && !token.is_deleted())
                .then_some(Change::Deleted);
            inline.push(
                self,
                &token,
                change,
                Side::Old,
                Some(XmlNode::Element(copy)),
            );
        }
    }

    /// Puts in a piece that was there before the edit. It stays in the change
    /// it was in, and what its run looked like is kept.
    fn push_kept<'a>(
        &mut self,
        inline: &mut Inline<'a>,
        old: &Token<'a>,
        new: &Token<'a>,
        merged: Option<XmlNode>,
    ) {
        if old.is_deleted() {
            inline.push(self, old, None, Side::Old, None);
            return;
        }
        let changes = |token: &Token<'a>| -> Vec<&'a XmlElement> {
            token
                .path
                .iter()
                .copied()
                .filter(|holder| is_revision(holder))
                .collect()
        };
        let (before, now) = (changes(old), changes(new));
        let is_same = before.len() == now.len()
            && before
                .iter()
                .zip(&now)
                .all(|(before, now)| is_same_change(before, now));
        let path = if is_same || self.is_deleted_by_edit(new) {
            new.path.clone()
        } else if before.is_empty() {
            // The change came along with text moved here from elsewhere.
            new.path
                .iter()
                .copied()
                .filter(|holder| !is_revision(holder))
                .collect()
        } else {
            old.path.clone()
        };
        let token = Token {
            path,
            was: old.run,
            ..new.clone()
        };
        if let Atom::End(was) = old.atom {
            inline.was = Some(was);
        }
        inline.push(self, &token, None, Side::New, merged);
    }

    /// The properties `name` of `new`, with what they were in `old` in a
    /// change record of their own when the edit changed them. One already
    /// there keeps the first. `apart` are recorded by themselves.
    fn recorded_properties(
        &mut self,
        old: &XmlElement,
        new: &XmlElement,
        name: &str,
        apart: &[&str],
    ) -> Option<XmlElement> {
        let record = format!("{name}Change");
        let (old, new) = (child(old, name), child(new, name));
        let recorded = |properties: Option<&XmlElement>| -> Option<XmlElement> {
            child(properties?, &record).cloned()
        };
        let (earlier, given) = (recorded(old), recorded(new));
        let compared = |properties: Option<&XmlElement>| -> Vec<XmlNode> {
            properties
                .into_iter()
                .flat_map(|properties| elements(&properties.children))
                .filter(|property| property.name != record && !apart.contains(&&*property.name))
                .map(|property| XmlNode::Element(property.clone()))
                .collect()
        };
        let before = compared(old);
        let key = |mut properties: Vec<XmlNode>| {
            properties.iter_mut().for_each(in_one_form);
            let keys: BTreeSet<u64> = elements(&properties)
                .map(|property| fingerprint(property, Compared::Everything))
                .collect();
            keys
        };
        if let Some(given) = &given {
            // Recorded before, or by the edit itself. One that came along with
            // what the edit moved here is about another paragraph or cell.
            let is_known = match &earlier {
                Some(earlier) => is_same_change(earlier, given),
                None => {
                    attribute(given, "w:author") == self.session.author.as_deref()
                        && key(compared(child(given, name))) == key(before.clone())
                }
            };
            if is_known {
                return new.cloned();
            }
        }
        let is_changed = key(before.clone()) != key(compared(new));
        if earlier.is_none() && given.is_none() && !is_changed {
            return new.cloned();
        }
        let mut properties = new
            .cloned()
            .unwrap_or_else(|| new_element(name, Vec::new(), Vec::new()));
        properties
            .children
            .retain(|node| !matches!(node, XmlNode::Element(child) if child.name == record));
        if let Some(earlier) = earlier {
            properties
                .children
                .push(XmlNode::Element(unbound(&earlier)));
        } else if is_changed {
            let before = unbound(&new_element(name, Vec::new(), before));
            let change = self.mark(&record, vec![XmlNode::Element(before)]);
            properties.children.push(XmlNode::Element(change));
        }
        Some(properties)
    }

    /// Puts the properties [`Self::recorded_properties`] gives in `children`.
    fn record_properties(
        &mut self,
        old: &XmlElement,
        new: &XmlElement,
        name: &str,
        apart: &[&str],
        children: &mut Vec<XmlNode>,
    ) {
        let Some(properties) = self.recorded_properties(old, new, name, apart) else {
            return;
        };
        let at = elements(&new.children)
            .take_while(|element| element.name == "w:tblPrEx")
            .count();
        *property_element(children, name, at) = properties;
    }

    fn push_deleted<'a>(&mut self, inline: &mut Inline<'a>, token: &Token<'a>) {
        if token
            .path
            .iter()
            .any(|holder| self.is_own_insertion(holder))
        {
            return;
        }
        let change = (!token.is_deleted()).then_some(Change::Deleted);
        inline.push(self, token, change, Side::Old, None);
    }

    /// A drawing whose text boxes changed, with the changes marked.
    fn merge_boxes(&mut self, old: &Token, new: &Token) -> Option<XmlNode> {
        let (Atom::Child(old), Atom::Child(new)) = (old.atom, new.atom) else {
            return None;
        };
        let (XmlNode::Element(old), XmlNode::Element(new)) = (old, new) else {
            return None;
        };
        if fingerprint(old, Compared::Everything) == fingerprint(new, Compared::Everything) {
            return None;
        }
        fn boxes<'a>(element: &'a XmlElement, out: &mut Vec<&'a XmlElement>) {
            for child in elements(&element.children) {
                if child.name == "w:txbxContent" {
                    out.push(child);
                } else {
                    boxes(child, out);
                }
            }
        }
        fn replace(element: &mut XmlElement, merged: &mut std::vec::IntoIter<Vec<XmlNode>>) {
            for node in &mut element.children {
                if let XmlNode::Element(child) = node {
                    if child.name == "w:txbxContent" {
                        child.children = merged.next().unwrap_or_default();
                    } else {
                        replace(child, merged);
                    }
                }
            }
        }
        let (mut old_boxes, mut new_boxes) = (Vec::new(), Vec::new());
        boxes(old, &mut old_boxes);
        boxes(new, &mut new_boxes);
        let merged: Vec<Vec<XmlNode>> = old_boxes
            .iter()
            .zip(&new_boxes)
            .map(|(old, new)| self.merge_blocks(&old.children, &new.children))
            .collect();
        let mut element = new.clone();
        replace(&mut element, &mut merged.into_iter());
        Some(XmlNode::Element(element))
    }
}

/// The child `name` of `children`, put in at element `at` if there is none.
fn property_element<'a>(
    children: &'a mut Vec<XmlNode>,
    name: &str,
    at: usize,
) -> &'a mut XmlElement {
    let is_it = |node: &XmlNode| matches!(node, XmlNode::Element(element) if element.name == name);
    let index = children.iter().position(is_it).unwrap_or_else(|| {
        children.insert(
            at.min(children.len()),
            XmlNode::Element(new_element(name, Vec::new(), Vec::new())),
        );
        at.min(children.len() - 1)
    });
    match &mut children[index] {
        XmlNode::Element(element) => element,
        _ => unreachable!("found or put in as an element"),
    }
}

/// The properties of the mark of `paragraph`, with what changed it.
fn paragraph_mark(paragraph: &XmlElement) -> impl Iterator<Item = &XmlElement> {
    child(paragraph, "w:pPr")
        .and_then(|properties| child(properties, "w:rPr"))
        .into_iter()
        .flat_map(|run| elements(&run.children))
}

fn insert_before(properties: &mut XmlElement, names: &[&str], element: XmlElement) {
    let at = properties
        .children
        .iter()
        .position(
            |node| matches!(node, XmlNode::Element(child) if names.contains(&child.name.as_str())),
        )
        .unwrap_or(properties.children.len());
    properties.children.insert(at, XmlNode::Element(element));
}

fn set_paragraph_mark(children: &mut Vec<XmlNode>, change: Change, mark: XmlElement) {
    let properties = property_element(children, "w:pPr", 0);
    let at = properties
        .children
        .iter()
        .position(|node| {
            matches!(node, XmlNode::Element(child)
                if matches!(child.name.as_str(), "w:rPr" | "w:sectPr" | "w:pPrChange"))
        })
        .unwrap_or(properties.children.len());
    let run = property_element(&mut properties.children, "w:rPr", at);
    if change == Change::Inserted {
        run.children
            .retain(|node| !matches!(node, XmlNode::Element(child) if is_revision(child)));
    } else if elements(&run.children).any(takes_out) {
        return;
    }
    let at = elements(&run.children)
        .take_while(|child| child.name == "w:ins")
        .count();
    run.children.insert(at, XmlNode::Element(mark));
}

/// The complex field that is the simple one `field`, with all that its result
/// holds: a revision cannot hold a `w:fldSimple`.
fn complex_field(field: &XmlElement) -> Vec<XmlNode> {
    let run_properties = elements(&field.children)
        .find(|child| child.name == "w:r")
        .and_then(|run| child(run, "w:rPr"));
    let run = |content: XmlElement| {
        let children = run_properties
            .cloned()
            .into_iter()
            .chain([content])
            .map(XmlNode::Element)
            .collect();
        XmlNode::Element(new_element("w:r", Vec::new(), children))
    };
    let character = |kind: &str, state: Vec<XmlAttribute>| {
        let mut attributes = vec![new_attribute("w:fldCharType", kind)];
        attributes.extend(state);
        run(new_element("w:fldChar", attributes, Vec::new()))
    };
    let state = field
        .attributes
        .iter()
        .filter(|attribute| matches!(attribute.name.as_str(), "w:dirty" | "w:fldLock"))
        .cloned()
        .collect();
    let code = attribute(field, "w:instr").unwrap_or_default();
    let mut runs = vec![
        character("begin", state),
        run(new_element(
            "w:instrText",
            vec![new_attribute("xml:space", "preserve")],
            vec![XmlNode::Text(code.into())],
        )),
        character("separate", Vec::new()),
    ];
    runs.extend(
        elements(&field.children)
            .filter(|child| child.name != "w:fldData")
            .cloned()
            .map(XmlNode::Element),
    );
    runs.push(character("end", Vec::new()));
    runs
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Side {
    Old,
    New,
}

/// The smallest piece of a paragraph a revision can hold.
#[derive(Clone, Copy)]
enum Atom<'a> {
    /// One character as a person counts them.
    Text(&'a str),
    /// Another child of a run.
    Child(&'a XmlNode),
    /// Children of a paragraph or container that go together: a field, an
    /// equation.
    Nodes(&'a [XmlNode]),
    /// The end of a paragraph, which its mark is.
    End(&'a XmlElement),
    /// A table between paragraphs.
    Block(&'a XmlElement),
}

#[derive(Clone)]
struct Token<'a> {
    /// The links, controls and revisions around it, outermost first.
    path: Vec<&'a XmlElement>,
    run: Option<&'a XmlElement>,
    /// The run it was in before the edit, for one that stays.
    was: Option<&'a XmlElement>,
    atom: Atom<'a>,
    is_marker: bool,
    key: u64,
}

impl Token<'_> {
    /// Whether a change before the edit took it out.
    fn is_deleted(&self) -> bool {
        self.path.iter().any(|holder| takes_out(holder))
    }

    /// How long it is as [`run_content_len`] counts.
    fn len(&self) -> usize {
        match self.atom {
            Atom::Text(text) => text.len(),
            Atom::Child(_) => 1,
            Atom::End(_) | Atom::Block(_) => 0,
            Atom::Nodes(nodes) => elements(nodes).map(run_content_len).sum(),
        }
    }
}

/// Which link or control the token is in, if any.
fn holder_key(token: &Token) -> Option<u64> {
    if token.path.iter().all(|holder| is_revision(holder)) {
        return None;
    }
    let mut hasher = DefaultHasher::default();
    container_key(&token.path, &mut hasher);
    Some(hasher.finish())
}

/// Between two pieces that stay, what goes is written before what comes. What
/// goes in a link or control that has something put in, too, waits for that
/// one: written before the rest, it would be in a control of its own.
fn keep_controls_whole(ends: &mut [usize], old: &[Token], new: &[Token], places: &[Option<usize>]) {
    let mut next_old = 0;
    let mut at = 0;
    while at < new.len() {
        if let Some(place) = places[at] {
            next_old = next_old.max(place + 1);
            at += 1;
            continue;
        }
        let stop = (at..new.len())
            .find(|&at| places[at].is_some())
            .unwrap_or(new.len());
        let old_stop = ends[at];
        let mut waiting = at;
        while at < stop {
            let holder = holder_key(&new[at]);
            let group = (at..stop)
                .find(|&at| holder_key(&new[at]) != holder)
                .unwrap_or(stop);
            let is_in_it = |place: &usize| holder_key(&old[*place]) == holder;
            let first = holder.and_then(|_| (next_old..old_stop).find(is_in_it));
            if let Some(first) = first {
                ends[waiting..at].fill(first);
                next_old = (first..old_stop)
                    .find(|place| !is_in_it(place))
                    .unwrap_or(old_stop);
                ends[at..group].fill(next_old);
                waiting = group;
            }
            at = group;
        }
        next_old = old_stop;
    }
}

fn container_key(path: &[&XmlElement], hasher: &mut DefaultHasher) {
    for holder in path.iter().filter(|holder| !is_revision(holder)) {
        holder.name.hash(hasher);
        hash_attributes(holder, hasher);
        if let Some(properties) = child(holder, "w:sdtPr") {
            hash_element(properties, Compared::Everything, hasher);
        }
    }
}

/// How many of `nodes` the complex field starting with the first one takes,
/// if it ends among them.
fn field_length(nodes: &[XmlNode]) -> Option<usize> {
    let mut depth = 0i32;
    for (index, node) in nodes.iter().enumerate() {
        let XmlNode::Element(run) = node else {
            continue;
        };
        for character in elements(&run.children).filter(|child| child.name == "w:fldChar") {
            match attribute(character, "w:fldCharType") {
                Some("begin") => depth += 1,
                Some("end") => depth -= 1,
                _ => {}
            }
        }
        if depth <= 0 {
            return (index > 0 && depth == 0).then_some(index + 1);
        }
    }
    None
}

fn push_token<'a>(
    out: &mut Vec<Token<'a>>,
    path: &[&'a XmlElement],
    run: Option<&'a XmlElement>,
    atom: Atom<'a>,
    is_marker: bool,
) {
    let mut hasher = DefaultHasher::default();
    // An edit may have marked a piece itself; it is the same piece.
    container_key(path, &mut hasher);
    match atom {
        Atom::Text(text) => text.hash(&mut hasher),
        Atom::Child(XmlNode::Element(child)) => {
            hash_element(child, Compared::WithoutBoxText, &mut hasher);
        }
        Atom::Child(_) => {}
        Atom::Nodes(nodes) => {
            for node in elements(nodes) {
                hash_element(node, Compared::Everything, &mut hasher);
            }
        }
        Atom::Block(block) => hash_element(block, Compared::Everything, &mut hasher),
        Atom::End(paragraph) => {
            "w:p".hash(&mut hasher);
            for property in child(paragraph, "w:pPr")
                .into_iter()
                .flat_map(|properties| elements(&properties.children))
                .filter(|property| !matches!(&*property.name, "w:rPr" | "w:pPrChange"))
            {
                hash_element(property, Compared::Everything, &mut hasher);
            }
        }
    }
    out.push(Token {
        path: path.to_vec(),
        run,
        was: None,
        atom,
        is_marker,
        key: hasher.finish(),
    });
}

/// The pieces of the paragraphs and tables `blocks`.
fn block_tokens<'a>(blocks: &[&'a XmlElement]) -> Vec<Token<'a>> {
    let mut out = Vec::new();
    for &block in blocks {
        if block.name == "w:p" {
            tokenize(&block.children, &mut Vec::new(), &mut out);
            push_token(&mut out, &[], None, Atom::End(block), false);
        } else {
            push_token(&mut out, &[], None, Atom::Block(block), false);
        }
    }
    out
}

/// What the section that `paragraph` ends is like.
fn section_of(paragraph: &XmlElement) -> Option<u64> {
    let section = child(child(paragraph, "w:pPr")?, "w:sectPr")?;
    Some(fingerprint(section, Compared::Everything))
}

fn is_same_control(old: &XmlElement, new: &XmlElement) -> bool {
    let properties = |control: &XmlElement| {
        child(control, "w:sdtPr").map(|properties| fingerprint(properties, Compared::Everything))
    };
    // One without a block left is gone.
    elements(contents(new)).any(is_block)
        && properties(old).is_some()
        && properties(old) == properties(new)
}

/// Whether `new` ends the section that `old` did, or neither ends one. `new`
/// can have got the headers of the section before, whose end the edit took
/// out ([`forget_carried_stories`]).
fn is_same_section(old: &XmlElement, new: &XmlElement) -> bool {
    let content = |element: &XmlElement| fingerprint(element, Compared::Everything);
    let section = |paragraph| child(child(paragraph, "w:pPr")?, "w:sectPr").cloned();
    let (old, mut new) = (section(old), section(new));
    if let (Some(old), Some(new)) = (&old, &mut new) {
        let had: HashSet<u64> = elements(&old.children).map(content).collect();
        new.children.retain(|node| {
            !matches!(node, XmlNode::Element(child)
                if matches!(&*child.name, "w:headerReference" | "w:footerReference")
                    && !had.contains(&content(child)))
        });
    }
    old.as_ref().map(content) == new.as_ref().map(content)
}

/// Appends the pieces of the inline content `nodes` to `out`.
fn tokenize<'a>(nodes: &'a [XmlNode], path: &mut Vec<&'a XmlElement>, out: &mut Vec<Token<'a>>) {
    let mut next = 0;
    while next < nodes.len() {
        let at = next;
        next += 1;
        let XmlNode::Element(element) = &nodes[at] else {
            continue;
        };
        if element.name == "w:pPr" {
            continue;
        }
        if is_revision(element) || is_inline_container(element) {
            path.push(element);
            tokenize(contents(element), path, out);
            path.pop();
            continue;
        }
        if element.name != "w:r" {
            push_token(
                out,
                path,
                None,
                Atom::Nodes(&nodes[at..next]),
                is_marker(element),
            );
            continue;
        }
        if let Some(length) = field_length(&nodes[at..]) {
            next = at + length;
            push_token(out, path, None, Atom::Nodes(&nodes[at..next]), false);
            continue;
        }
        for node in &element.children {
            let XmlNode::Element(child) = node else {
                continue;
            };
            match child.name.as_str() {
                "w:rPr" => {}
                "w:t" | "w:delText" => {
                    for text in &child.children {
                        let XmlNode::Text(text) = text else {
                            continue;
                        };
                        for text in text.graphemes(true) {
                            push_token(out, path, Some(element), Atom::Text(text), false);
                        }
                    }
                }
                name => push_token(
                    out,
                    path,
                    Some(element),
                    Atom::Child(node),
                    matches!(name, "w:commentReference" | "w:lastRenderedPageBreak"),
                ),
            }
        }
    }
}

/// [`align`]s the pieces of a paragraph word by word, so that a word that
/// changed is replaced whole. Markers are never aligned.
fn align_tokens(
    old: &[Token],
    new: &[Token],
    is_same: impl Fn(&Token, &Token) -> bool,
) -> Vec<Option<usize>> {
    /// The start and end of each word, and of each other piece.
    fn words(tokens: &[Token]) -> Vec<(usize, usize)> {
        let is_word = |token: &Token| matches!(token.atom, Atom::Text(text) if text.bytes().all(|byte| byte.is_ascii_alphanumeric()));
        /// The links and controls around `token`.
        fn holders<'a>(token: &'a Token) -> impl Iterator<Item = XmlNodeId> + 'a {
            let holders = token.path.iter().filter(|holder| !is_revision(holder));
            holders.map(|holder| holder.id)
        }
        let mut words: Vec<(usize, usize)> = Vec::new();
        for (at, token) in tokens.iter().enumerate() {
            match words.last_mut() {
                Some((_, end))
                    if is_word(token)
                        && *end == at
                        && is_word(&tokens[at - 1])
                        && token.is_deleted() == tokens[at - 1].is_deleted()
                        && holders(token).eq(holders(&tokens[at - 1])) =>
                {
                    *end = at + 1;
                }
                _ => words.push((at, at + 1)),
            }
        }
        words
    }
    let kept: Vec<usize> = (0..new.len()).filter(|&at| !new[at].is_marker).collect();
    let unmarked: Vec<Token> = kept.iter().map(|&at| new[at].clone()).collect();
    let (old_words, new_words) = (words(old), words(&unmarked));
    let (old_words, new_words) =
        split_where_the_rest_differs(old_words, new_words, |a, b| is_same(&old[a], &unmarked[b]));
    let same = |a: usize, b: usize| {
        let (old_start, old_end) = old_words[a];
        let (start, end) = new_words[b];
        old_end - old_start == end - start
            && old[old_start..old_end]
                .iter()
                .zip(&unmarked[start..end])
                .all(|(old, new)| is_same(old, new))
    };
    let mut matched = vec![None; new.len()];
    for (word, old_word) in align(old_words.len(), new_words.len(), same)
        .into_iter()
        .enumerate()
    {
        let (start, end) = new_words[word];
        for at in start..end {
            matched[kept[at]] = old_word.map(|old| old_words[old].0 + at - start);
        }
    }
    let same = |a: usize, b: usize| is_same(&old[a], &new[b]);
    match_rest_of_words(&mut matched, old.len(), &kept, same);
    matched
}

/// Where each word starts and ends.
type Words = Vec<(usize, usize)>;

/// Splits the first word that differs where what comes before it in the other
/// list ends: text taken out of a control runs into the word beside it, which
/// is still the word that was there.
fn split_where_the_rest_differs(
    mut old: Words,
    mut new: Words,
    same: impl Fn(usize, usize) -> bool,
) -> (Words, Words) {
    let at = old
        .iter()
        .zip(&new)
        .take_while(|(old, new)| old == new && (old.0..old.1).all(|at| same(at, at)))
        .count();
    if let (Some(&(start, old_end)), Some(&(_, new_end))) = (old.get(at), new.get(at)) {
        let end = old_end.min(new_end);
        if old_end != new_end && (start..end).all(|at| same(at, at)) {
            let (longer, long_end) = if old_end > new_end {
                (&mut old, old_end)
            } else {
                (&mut new, new_end)
            };
            longer[at].1 = end;
            longer.insert(at + 1, (end, long_end));
        }
    }
    (old, new)
}

/// Between two words that match, matches the ends of what an edit only took
/// something out of or put something into: a note between two words, say,
/// which are one word without it.
fn match_rest_of_words(
    matched: &mut [Option<usize>],
    old: usize,
    kept: &[usize],
    same: impl Fn(usize, usize) -> bool,
) {
    let mut old_start = 0;
    let mut start = 0;
    while start < kept.len() {
        if let Some(index) = matched[kept[start]] {
            old_start = index + 1;
            start += 1;
            continue;
        }
        let end = (start..kept.len())
            .find(|&at| matched[kept[at]].is_some())
            .unwrap_or(kept.len());
        let old_end = kept.get(end).and_then(|&at| matched[at]).unwrap_or(old);
        let shorter = (old_end - old_start).min(end - start);
        let first = (0..shorter)
            .take_while(|&at| same(old_start + at, kept[start + at]))
            .count();
        let last = (0..shorter - first)
            .take_while(|&back| same(old_end - 1 - back, kept[end - 1 - back]))
            .count();
        if shorter > 0 && first + last == shorter {
            for at in 0..first {
                matched[kept[start + at]] = Some(old_start + at);
            }
            for back in 0..last {
                matched[kept[end - 1 - back]] = Some(old_end - 1 - back);
            }
        }
        start = end;
    }
}

struct OpenRun<'a> {
    side: Side,
    run: &'a XmlElement,
    /// See [`Token::was`].
    was: Option<&'a XmlElement>,
    children: Vec<XmlNode>,
}

/// Puts the pieces of a paragraph together again.
#[derive(Default)]
struct Inline<'a> {
    out: Vec<XmlNode>,
    /// The containers open now, outermost first, with their content so far.
    open: Vec<(Side, &'a XmlElement, Vec<XmlNode>)>,
    change: Option<Change>,
    /// The content of the revision `change` opens.
    marked: Vec<XmlNode>,
    run: Option<OpenRun<'a>>,
    text: String,
    /// The paragraphs and tables that ended.
    blocks: Vec<XmlNode>,
    /// What goes before which of the new ones.
    between: VecDeque<(XmlNodeId, XmlNode)>,
    /// The paragraph before the edit whose mark comes next.
    was: Option<&'a XmlElement>,
    /// The last mark that was taken out without a trace.
    dropped: Option<&'a XmlElement>,
    /// How long the paragraph is so far, as [`run_content_len`] counts.
    length: usize,
    /// The new paragraph the caret is in, which the next one to end takes the
    /// place of.
    caret: Option<XmlNodeId>,
    /// The one that another took the place of.
    replaced: Option<XmlNodeId>,
}

impl<'a> Inline<'a> {
    fn push(
        &mut self,
        recorder: &mut Recorder,
        token: &Token<'a>,
        change: Option<Change>,
        side: Side,
        merged: Option<XmlNode>,
    ) {
        if let Atom::End(block) | Atom::Block(block) = token.atom {
            self.end_block(recorder, block, change, side);
            return;
        }
        self.move_to(recorder, token, change, side);
        let deleted = change == Some(Change::Deleted);
        match token.atom {
            Atom::Text(text) => {
                self.length += text.len();
                self.text.push_str(text);
            }
            Atom::Child(node) => {
                self.length += 1;
                self.flush_text(deleted);
                let node = match (merged, deleted) {
                    (Some(merged), _) => merged,
                    (None, true) => recorder.deleted_child(node),
                    // A ruby can hold a change that somebody else recorded.
                    (None, false) => match node {
                        XmlNode::Element(element) if change.is_some() => {
                            XmlNode::Element(accepted(element))
                        }
                        node => node.clone(),
                    },
                };
                if let Some(run) = self.run.as_mut() {
                    run.children.push(node);
                }
            }
            Atom::Nodes(nodes) => {
                let nodes = match change {
                    None => merged.map_or_else(|| nodes.to_vec(), |merged| vec![merged]),
                    // Marked as one: the caller's mark goes around it.
                    Some(change) => {
                        let mut runs = Vec::new();
                        let mut rest = Vec::new();
                        recorder.mark_nodes(nodes, change, &mut runs, &mut rest);
                        rest.extend(runs);
                        rest
                    }
                };
                self.length += elements(&nodes).map(run_content_len).sum::<usize>();
                match change {
                    None => self.place().extend(nodes),
                    Some(_) => self.marked.extend(nodes),
                }
            }
            Atom::End(_) | Atom::Block(_) => {}
        }
    }

    /// Ends the paragraph that `block` is the end of, or puts in a table.
    fn end_block(
        &mut self,
        recorder: &mut Recorder,
        block: &'a XmlElement,
        change: Option<Change>,
        side: Side,
    ) {
        while !self.open.is_empty() {
            self.close_holder(recorder);
        }
        self.close_change(recorder);
        if side == Side::New {
            while self.between.front().is_some_and(|(id, _)| *id == block.id) {
                self.blocks
                    .extend(self.between.pop_front().map(|(_, node)| node));
            }
        }
        if block.name != "w:p" {
            // Nothing runs on into a table.
            if let Some(end) = self.dropped.take().filter(|_| !self.out.is_empty()) {
                let deleted = Some(Change::Deleted);
                let paragraph = recorder.ended_paragraph(end, None, deleted, &mut self.out);
                self.blocks.push(XmlNode::Element(paragraph));
                self.length = 0;
            }
            let table = match change {
                Some(change) => recorder.mark_block(block, change),
                None => Some(block.clone()),
            };
            self.blocks.extend(table.map(XmlNode::Element));
            return;
        }
        let was = self.was.take();
        // Of a mark that the author had put in nothing stays: what it ended
        // runs on.
        if change == Some(Change::Deleted)
            && paragraph_mark(block).any(|mark| recorder.is_own_insertion(mark))
        {
            self.dropped = Some(block);
            return;
        }
        self.dropped = None;
        let mut paragraph = recorder.ended_paragraph(block, was, change, &mut self.out);
        self.length = 0;
        if self.replaced == Some(paragraph.id) {
            paragraph.id = XmlNodeId::new(0);
        }
        if let Some(caret) = self.caret.take() {
            paragraph.id = caret;
            self.replaced = Some(caret);
        }
        self.blocks.push(XmlNode::Element(paragraph));
    }

    /// The content of the innermost open container.
    fn place(&mut self) -> &mut Vec<XmlNode> {
        match self.open.last_mut() {
            Some((_, _, children)) => children,
            None => &mut self.out,
        }
    }

    fn flush_text(&mut self, deleted: bool) {
        if self.text.is_empty() {
            return;
        }
        let in_deletion = self.open.iter().any(|(_, holder, _)| takes_out(holder));
        let name = if deleted || in_deletion {
            "w:delText"
        } else {
            "w:t"
        };
        let text = std::mem::take(&mut self.text);
        if let Some(run) = self.run.as_mut() {
            run.children.push(XmlNode::Element(new_element(
                name,
                vec![new_attribute("xml:space", "preserve")],
                vec![XmlNode::Text(text)],
            )));
        }
    }

    fn close_run(&mut self, recorder: &mut Recorder) {
        self.flush_text(self.change == Some(Change::Deleted));
        let Some(OpenRun {
            side,
            run,
            was,
            children,
        }) = self.run.take()
        else {
            return;
        };
        let properties = match was {
            Some(was) => recorder.recorded_properties(was, run, "w:rPr", &[]),
            None => child(run, "w:rPr").cloned(),
        }
        .map(XmlNode::Element);
        let children = properties.into_iter().chain(children).collect();
        let mut run = with_children(run, children);
        if side == Side::Old {
            run = unbound(&run);
        }
        let run = XmlNode::Element(run);
        if self.change.is_some() {
            self.marked.push(run);
        } else {
            self.place().push(run);
        }
    }

    fn close_change(&mut self, recorder: &mut Recorder) {
        self.close_run(recorder);
        if let Some(change) = self.change.take() {
            let nodes = std::mem::take(&mut self.marked);
            if !nodes.is_empty() {
                let mark = recorder.run_mark(change, nodes);
                self.place().push(XmlNode::Element(mark));
            }
        }
    }

    fn close_holder(&mut self, recorder: &mut Recorder) {
        self.close_change(recorder);
        if let Some((side, holder, children)) = self.open.pop() {
            let mut holder = containing(holder, children);
            if side == Side::Old {
                holder = unbound(&holder);
            }
            self.place().push(XmlNode::Element(holder));
        }
    }

    fn move_to(
        &mut self,
        recorder: &mut Recorder,
        token: &Token<'a>,
        change: Option<Change>,
        side: Side,
    ) {
        let shared = self
            .open
            .iter()
            .zip(&token.path)
            .take_while(|((open_side, open, _), holder)| {
                (*open_side == side && open.id == holder.id) || is_same_holder(open, holder)
            })
            .count();
        while self.open.len() > shared {
            self.close_holder(recorder);
        }
        if shared < token.path.len() {
            self.close_change(recorder);
            for &holder in &token.path[shared..] {
                self.open.push((side, holder, Vec::new()));
            }
        }
        if self.change != change {
            self.close_change(recorder);
            self.change = change;
        }
        let same_run = matches!((&self.run, token.run), (Some(open), Some(run))
            if open.side == side
                && open.run.id == run.id
                && open.was.map(|was| was.id) == token.was.map(|was| was.id));
        if !same_run {
            self.close_run(recorder);
            self.run = token.run.map(|run| OpenRun {
                side,
                run,
                was: token.was,
                children: Vec::new(),
            });
        }
    }

    fn finish(mut self, recorder: &mut Recorder) -> Vec<XmlNode> {
        while !self.open.is_empty() {
            self.close_holder(recorder);
        }
        self.close_change(recorder);
        self.out
    }
}

/// Whether two elements that record a change record the same one.
fn is_same_change(a: &XmlElement, b: &XmlElement) -> bool {
    a.name == b.name
        && ["w:id", "w:author", "w:date"]
            .iter()
            .all(|name| attribute(a, name) == attribute(b, name))
}

/// Whether two containers, one from before the edit and one from after it,
/// are the same one, so that what was deleted stays inside it.
fn is_same_holder(old: &XmlElement, new: &XmlElement) -> bool {
    let key = |holder: &XmlElement| {
        let mut hasher = DefaultHasher::default();
        container_key(&[holder], &mut hasher);
        hasher.finish()
    };
    old.name == new.name
        && attribute(old, "w:author") == attribute(new, "w:author")
        && key(old) == key(new)
}

#[cfg(test)]
#[path = "content_revisions_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "recording_invariants_tests.rs"]
mod recording_invariants_tests;
