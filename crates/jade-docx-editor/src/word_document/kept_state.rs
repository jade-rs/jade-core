//! The states of a document that the undo history holds.
//!
//! A command that cannot name what it changes keeps the document as it was. A
//! state shares with the one kept last every paragraph, row and part the two
//! have in common, so 200 steps of a long contract take little more than the
//! contract and what the steps changed.

use super::*;
use jade_docx_reader::kept::{keep_value, Fresh, KeptDocument};
use jade_docx_reader::KeptXml;

#[derive(Clone, Debug)]
pub struct WordDocumentSnapshot {
    pub(super) story: KeptStory,
    pub(crate) next_revision_id: u32,
    /// Present only for snapshots taken with
    /// [`WordDocument::snapshot_including_package`]; see there for why it is
    /// opt-in.
    pub(super) package_state: Option<PackageStateSnapshot>,
    /// What the fields showed. Kept with the package state: an edit that needs
    /// that one can write the document anew, and the elements it makes are not
    /// those the pages showed something for.
    shown_fields: Option<ShownFields>,
}

impl WordDocumentSnapshot {
    /// The model and the XML it holds.
    pub(crate) fn story(&self) -> Option<(Document, DocxXmlDocument)> {
        let story = &self.story;
        story
            .document
            .as_ref()
            .zip(story.raw_document.as_ref())
            .map(|(document, raw)| (document.document(), raw.document()))
    }
}

/// `word/document.xml` and its model.
#[derive(Clone, Debug)]
pub(crate) struct KeptStory {
    pub(crate) document: Option<KeptDocument>,
    pub(crate) raw_document: Option<KeptXml>,
}

/// The parts of a [`WordDocument`] that live outside `word/document.xml` and
/// that comment / revision editing writes to.
#[derive(Clone, Debug)]
pub struct PackageStateSnapshot {
    /// The package the document was read from, and its bytes. An edit can put
    /// another in its place, and saving takes the parts nothing has touched
    /// from it, so it goes back with the rest. Both share their contents.
    source_package: Option<OpenXmlPackage>,
    source_archive: Option<Rc<[u8]>>,
    comments: Rc<HashMap<String, DocumentComment>>,
    pub(super) parts: Vec<(String, Rc<DocumentPart>)>,
    relationships: Rc<Vec<Relationship>>,
    pub(super) document_part: Rc<Option<DocumentPart>>,
    numbering_part: Rc<Option<NumberingPart>>,
    /// Parsed styles model. Restoring the raw `styles.xml` part without this
    /// would leave style lookups (e.g. the note styles created on first
    /// footnote/endnote insertion) believing definitions still exist, so a
    /// redo would skip re-creating them and diverge from the first apply.
    styles_part: Rc<Option<StylesPart>>,
    binary_parts: Vec<(String, Rc<Vec<u8>>)>,
    removed_parts: Rc<HashSet<String>>,
    revision_session: Option<RevisionSession>,
    lines: [Rc<Option<Vec<HeaderLine>>>; 6],
    title_page: bool,
    even_and_odd_headers: bool,
}

/// The state kept last, which the next one shares with.
#[derive(Clone, Debug, Default)]
pub(super) struct LastKept {
    story: Option<KeptStory>,
    package: Option<PackageStateSnapshot>,
    /// The bytes that all states kept of this document took, less what they
    /// shared. Only its growth has a meaning.
    bytes: usize,
}

fn keep_map<T: Clone>(
    map: &HashMap<String, T>,
    last: Option<&Vec<(String, Rc<T>)>>,
    same: fn(&T, &T) -> bool,
    size: fn(&T) -> usize,
    bytes: &mut usize,
) -> Vec<(String, Rc<T>)> {
    let last: HashMap<&str, &Rc<T>> = last
        .into_iter()
        .flatten()
        .map(|(path, part)| (path.as_str(), part))
        .collect();
    map.iter()
        .map(|(path, part)| {
            let kept = match last.get(path.as_str()) {
                Some(last) if same(last, part) => Rc::clone(last),
                _ => {
                    *bytes += size(part);
                    Rc::new(part.clone())
                }
            };
            (path.clone(), kept)
        })
        .collect()
}

fn put_map_back<T: Clone>(
    map: &mut HashMap<String, T>,
    kept: Vec<(String, Rc<T>)>,
    same: fn(&T, &T) -> bool,
) {
    let mut current = std::mem::take(map);
    *map = kept
        .into_iter()
        .map(|(path, kept)| {
            let part = current
                .remove(&path)
                .filter(|current| same(&kept, current))
                .unwrap_or_else(|| Rc::unwrap_or_clone(kept));
            (path, part)
        })
        .collect();
}

fn put_value_back<T: Clone + PartialEq>(value: &mut T, kept: Rc<T>) {
    if *kept != *value {
        *value = Rc::unwrap_or_clone(kept);
    }
}

fn part_bytes(part: &DocumentPart) -> usize {
    part.content.len()
}

impl WordDocument {
    pub(crate) fn keep_story(&self) -> KeptStory {
        let mut kept = self.last_kept.borrow_mut();
        let mut fresh = Fresh::default();
        let last = kept.story.as_ref();
        let raw_document = self
            .raw_document
            .as_ref()
            .map(|raw| raw.keep(last.and_then(|last| last.raw_document.as_ref()), &mut fresh));
        let document = self.document.as_deref().map(|document| {
            KeptDocument::keep(
                document,
                last.and_then(|last| last.document.as_ref()),
                &mut fresh,
            )
        });
        let story = KeptStory {
            document,
            raw_document,
        };
        kept.bytes += fresh.bytes;
        kept.story = Some(story.clone());
        drop(kept);
        self.keep_before_step(&story);
        story
    }

    pub(crate) fn put_story_back(&mut self, story: &KeptStory) {
        self.keep_story_for_step();
        let replaced = match (&mut self.raw_document, &story.raw_document) {
            (Some(raw), Some(kept)) => raw.put_back(kept),
            (raw, kept) => {
                *raw = kept.as_ref().map(KeptXml::document);
                self.document = None;
                Fresh::default()
            }
        };
        self.document = match (self.document.take(), &story.document) {
            (_, None) => None,
            (None, Some(kept)) => Some(Rc::new(kept.document())),
            (Some(mut current), Some(kept)) => {
                kept.put_back(Rc::make_mut(&mut current), &replaced);
                Some(current)
            }
        };
        self.last_kept.borrow_mut().story = Some(story.clone());
        self.rebuild_paragraph_surfaces();
    }

    /// Carries on from the states kept of `earlier`, which this document has
    /// taken the place of.
    pub(super) fn share_states_with(&self, earlier: &Self) {
        let kept = earlier.last_kept.borrow().clone();
        *self.last_kept.borrow_mut() = kept;
    }

    /// Bytes that the states kept so far took; see [`LastKept::bytes`].
    pub(crate) fn kept_bytes(&self) -> usize {
        self.last_kept.borrow().bytes
    }

    pub fn snapshot(&self) -> Option<WordDocumentSnapshot> {
        self.document.as_ref()?;
        Some(WordDocumentSnapshot {
            story: self.keep_story(),
            next_revision_id: self.next_revision_id,
            package_state: None,
            shown_fields: None,
        })
    }

    /// [`Self::snapshot`] plus the package state that lives outside
    /// `word/document.xml`: the comment map, the sibling XML parts
    /// (`comments.xml`, `commentsExtended.xml`, `[Content_Types].xml`), the
    /// relationships those parts are reached through, the package it was all
    /// read from, and the change-tracking session.
    ///
    /// Review operations — accepting a revision, adding or resolving a comment
    /// — write to all of it, so undoing one has to restore all of it. Plain
    /// text edits do not, which is why they keep using the cheaper
    /// [`Self::snapshot`] instead of comparing every part on every keystroke.
    pub fn snapshot_including_package(&self) -> Option<WordDocumentSnapshot> {
        let mut snapshot = self.snapshot()?;
        snapshot.package_state = Some(self.package_state());
        snapshot.shown_fields = Some(self.shown_fields());
        Some(snapshot)
    }

    /// The package state of [`Self::snapshot_including_package`] alone.
    ///
    /// Keeping it is cheap next to the body model and the round-trip XML, so
    /// an edit that knows which paragraphs it touches keeps this, backups of
    /// those paragraphs and a journal of the XML instead of a full snapshot.
    pub(crate) fn package_state(&self) -> PackageStateSnapshot {
        let mut kept = self.last_kept.borrow_mut();
        let last = kept.package.take();
        let last = last.as_ref();
        let bytes = &mut kept.bytes;
        let lines = [
            &self.header_lines,
            &self.footer_lines,
            &self.header_lines_first,
            &self.footer_lines_first,
            &self.header_lines_even,
            &self.footer_lines_even,
        ];
        let mut fresh = Fresh::default();
        let mut place = 0;
        let state = PackageStateSnapshot {
            source_package: self.package.clone(),
            source_archive: self.source_archive.clone(),
            comments: keep_value(
                &self.comments,
                last.map(|last| &last.comments),
                |_| 0,
                &mut fresh,
            ),
            parts: keep_map(
                &self.parts,
                last.map(|last| &last.parts),
                same_part,
                part_bytes,
                bytes,
            ),
            relationships: keep_value(
                &self.relationships,
                last.map(|last| &last.relationships),
                |_| 0,
                &mut fresh,
            ),
            document_part: match last.map(|last| &last.document_part) {
                Some(last) if same_optional_part(last, &self.document_part) => Rc::clone(last),
                _ => Rc::new(self.document_part.clone()),
            },
            numbering_part: keep_value(
                &self.numbering_part,
                last.map(|last| &last.numbering_part),
                |_| 0,
                &mut fresh,
            ),
            styles_part: keep_value(
                &self.styles_part,
                last.map(|last| &last.styles_part),
                |_| 0,
                &mut fresh,
            ),
            binary_parts: keep_map(
                &self.binary_parts,
                last.map(|last| &last.binary_parts),
                Vec::eq,
                Vec::len,
                bytes,
            ),
            removed_parts: keep_value(
                &self.removed_parts,
                last.map(|last| &last.removed_parts),
                |_| 0,
                &mut fresh,
            ),
            revision_session: self.revision_session.clone(),
            lines: lines.map(|lines| {
                place += 1;
                keep_value(
                    lines,
                    last.map(|last| &last.lines[place - 1]),
                    |_| 0,
                    &mut fresh,
                )
            }),
            title_page: self.title_page,
            even_and_odd_headers: self.even_and_odd_headers,
        };
        kept.package = Some(state.clone());
        state
    }

    /// Puts back what [`Self::package_state`] kept.
    pub(crate) fn restore_package_state(&mut self, state: PackageStateSnapshot) {
        self.last_kept.borrow_mut().package = Some(state.clone());
        self.package = state.source_package;
        self.source_archive = state.source_archive;
        put_value_back(&mut self.comments, state.comments);
        put_map_back(&mut self.parts, state.parts, same_part);
        put_value_back(&mut self.relationships, state.relationships);
        if !same_optional_part(&state.document_part, &self.document_part) {
            self.document_part = Rc::unwrap_or_clone(state.document_part);
        }
        put_value_back(&mut self.numbering_part, state.numbering_part);
        put_value_back(&mut self.styles_part, state.styles_part);
        put_map_back(&mut self.binary_parts, state.binary_parts, Vec::eq);
        put_value_back(&mut self.removed_parts, state.removed_parts);
        self.revision_session = state.revision_session;
        let lines = [
            &mut self.header_lines,
            &mut self.footer_lines,
            &mut self.header_lines_first,
            &mut self.footer_lines_first,
            &mut self.header_lines_even,
            &mut self.footer_lines_even,
        ];
        for (lines, kept) in lines.into_iter().zip(state.lines) {
            put_value_back(lines, kept);
        }
        self.title_page = state.title_page;
        self.even_and_odd_headers = state.even_and_odd_headers;
    }

    /// The snapshot to put in another document's place, untouched source ZIP
    /// members included.
    pub fn snapshot_for_replacement(&self) -> Option<WordDocumentSnapshot> {
        self.snapshot_including_package()
    }

    pub fn restore_snapshot(&mut self, snapshot: WordDocumentSnapshot) {
        self.next_revision_id = snapshot.next_revision_id;
        if let Some(package_state) = snapshot.package_state {
            self.restore_package_state(package_state);
        }
        self.put_story_back(&snapshot.story);
        if let Some(shown) = snapshot.shown_fields {
            self.put_shown_fields(shown);
        }
    }

    /// [`Self::restore_snapshot`] that returns the state it replaces, as
    /// [`Self::snapshot_including_package`] would have kept it, so undo and
    /// redo can pass the two back and forth.
    pub(crate) fn exchange_snapshot(
        &mut self,
        snapshot: WordDocumentSnapshot,
    ) -> Option<WordDocumentSnapshot> {
        let replaced = self.snapshot_including_package()?;
        self.restore_snapshot(snapshot);
        Some(replaced)
    }
}

fn same_optional_part(a: &Option<DocumentPart>, b: &Option<DocumentPart>) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => same_part(a, b),
        (None, None) => true,
        _ => false,
    }
}

/// The parse counts too: it can follow a style the part does not hold.
pub(super) fn same_part(a: &DocumentPart, b: &DocumentPart) -> bool {
    a.path == b.path
        && a.content == b.content
        && a.relationships == b.relationships
        && match (&a.parsed_document, &b.parsed_document) {
            (Some(a), Some(b)) => Rc::ptr_eq(a, b) || a == b,
            (None, None) => true,
            _ => false,
        }
}
