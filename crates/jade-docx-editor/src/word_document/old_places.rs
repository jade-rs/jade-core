//! Keeps comments and bookmarks through a decision on recorded changes.
//!
//! A move, a conversion or a shift is recorded as a deleted and an inserted
//! copy of the text. The name of a bookmark and the id of a comment can be in
//! a file once, so the range is where the edit left it, and its old place has
//! a hidden bookmark that stands for it. The two are matched by the name of
//! that bookmark, never by the text. A decision that takes one out of the
//! file leaves the other; one that takes neither, as the edit moved the range
//! along text that stays, leaves the old place when it rejects the edit and
//! the new one when it accepts it.
//!
//! The name of an old place has the hash of the id of the last paragraph of
//! its comment, which neither an edit of the comment nor another program that
//! numbers the comments anew changes. A comment that has no such id gets one
//! with its first old place. A reply that has no old place goes with the
//! comment that it answers.
//!
//! What a note says comes and goes with its reference, so a change around the
//! reference is one around the old places in the note too. An old place is of
//! the content it was made in: a copy of that content has none.

use super::content_revisions::{align, attribute, elements, is_revision};
use super::*;
use std::iter;
use std::ops::Range;

const PREFIX: &str = "_Was";

/// What a hidden bookmark stands for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Stands {
    Bookmark,
    /// The range of a comment, with its mark right behind it unless that has
    /// a [`Stands::Reference`] of its own.
    Comment,
    Reference,
}

/// The name of a hidden bookmark, which has all that is known of it.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct OldPlace {
    stands: Stands,
    /// The hash of the name of the bookmark or of what tells the comment.
    range: u32,
    /// The hash of who made the edit and when.
    change: u32,
    /// The how many-th old place of the range this is.
    turn: u32,
    /// The id of the comment, which another program may have changed.
    id: Option<u32>,
}

impl OldPlace {
    fn name(&self) -> String {
        let stands = match self.stands {
            Stands::Bookmark => 'b',
            Stands::Comment => 'c',
            Stands::Reference => 'r',
        };
        let id = self.id.map_or_else(String::new, |id| format!("_{id}"));
        format!(
            "{PREFIX}{stands}{:08x}{:08x}_{}{id}",
            self.range, self.change, self.turn
        )
    }

    /// The old place of exactly this name: one with more to it is a copy.
    fn parse(name: &str) -> Option<Self> {
        Self::read(name).filter(|place| place.name() == name)
    }

    /// The old place that `name` is of, or was made from.
    fn read(name: &str) -> Option<Self> {
        let rest = name.strip_prefix(PREFIX)?;
        let stands = match rest.chars().next()? {
            'b' => Stands::Bookmark,
            'c' => Stands::Comment,
            'r' => Stands::Reference,
            _ => return None,
        };
        let hash = |at: Range<usize>| u32::from_str_radix(rest.get(at)?, 16).ok();
        let mut numbers = rest.get(17..)?.strip_prefix('_')?.split('_');
        Some(Self {
            stands,
            range: hash(1..9)?,
            change: hash(9..17)?,
            turn: numbers.next()?.parse().ok()?,
            id: numbers.next().and_then(|id| id.parse().ok()),
        })
    }
}

/// FNV-1a: the hash is in the file, so it stays the same from one version of
/// the program to the next.
fn stable_hash(parts: &[&str]) -> u32 {
    let bytes = parts.iter().flat_map(|part| part.bytes().chain([0]));
    bytes.fold(0x811c_9dc5, |hash, byte| {
        (hash ^ u32::from(byte)).wrapping_mul(0x0100_0193)
    })
}

fn change_hash(author: Option<&str>, date: Option<&str>) -> u32 {
    stable_hash(&[author.unwrap_or_default(), date.unwrap_or_default()])
}

/// What the comment says and who says it.
fn words_of(comment: &XmlElement) -> u32 {
    fn text_of(element: &XmlElement, text: &mut String) {
        for node in &element.children {
            match node {
                XmlNode::Element(child) => text_of(child, text),
                XmlNode::Text(value) if element.name == "w:t" => text.push_str(value),
                _ => {}
            }
        }
    }
    let mut text = String::new();
    text_of(comment, &mut text);
    let of = |name: &str| attribute(comment, name).unwrap_or_default();
    stable_hash(&[of("w:author"), of("w:initials"), &text])
}

/// What tells each comment of the part `comments` from the others, by its id:
/// the id of its last paragraph, or else what it says, which is good for as
/// long as nobody edits the comment.
pub(super) fn comment_hashes(comments: &str) -> HashMap<String, u32> {
    let Ok(xml) = DocxXmlDocument::parse(comments) else {
        return HashMap::new();
    };
    elements(&xml.root().children)
        .filter_map(|comment| {
            let id = attribute(comment, "w:id")?.to_string();
            let hash = match paragraph_id(comment) {
                Some(paragraph) => paragraph_hash(paragraph),
                None => {
                    let date = attribute(comment, "w:date").unwrap_or_default();
                    stable_hash(&[date, &words_of(comment).to_string()])
                }
            };
            Some((id, hash))
        })
        .collect()
}

fn paragraph_hash(id: &str) -> u32 {
    stable_hash(&[&id.to_ascii_uppercase()])
}

/// [`words_of`] each comment of the part `comments`, by its id.
fn comment_words(comments: &str) -> HashMap<String, u32> {
    let Ok(xml) = DocxXmlDocument::parse(comments) else {
        return HashMap::new();
    };
    elements(&xml.root().children)
        .filter_map(|comment| Some((attribute(comment, "w:id")?.into(), words_of(comment))))
        .collect()
}

/// The id of the last paragraph of `comment`, by which the parts beside name
/// the comment.
fn paragraph_id(comment: &XmlElement) -> Option<&str> {
    let last = elements(&comment.children)
        .filter(|child| child.name == "w:p")
        .last()?;
    attribute(last, "w14:paraId")
}

/// A comment or bookmark in a story.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
enum RangeId {
    /// By its name.
    Bookmark(String),
    /// By its id.
    Comment(String),
}

/// The start, the end and, for a comment, the mark.
const START: usize = 0;
const END: usize = 1;
const REFERENCE: usize = 2;

/// Which part of which kind of range the marker `element` is; the mark of a
/// comment is the run that holds it.
fn part_of(element: &XmlElement) -> Option<(bool, usize, &str)> {
    let (is_comment, part, marker) = match element.name.as_str() {
        "w:bookmarkStart" => (false, START, element),
        "w:bookmarkEnd" => (false, END, element),
        "w:commentRangeStart" => (true, START, element),
        "w:commentRangeEnd" => (true, END, element),
        "w:r" => {
            let is_mark = |child: &&XmlElement| child.name == "w:commentReference";
            (true, REFERENCE, elements(&element.children).find(is_mark)?)
        }
        _ => return None,
    };
    Some((is_comment, part, attribute(marker, "w:id")?))
}

fn is_text(element: &XmlElement) -> bool {
    matches!(
        element.name.as_str(),
        "w:t" | "w:delText" | "w:instrText" | "w:delInstrText"
    )
}

/// The second description of a drawing, for programs that cannot read the
/// first, which says the same.
fn is_repeated(element: &XmlElement) -> bool {
    element.name == "mc:Fallback"
}

/// Whether `run` has something beside the mark of a comment.
fn has_more_than_a_mark(run: &XmlElement) -> bool {
    elements(&run.children)
        .any(|child| !matches!(child.name.as_str(), "w:rPr" | "w:commentReference"))
}

/// Gives each marker of a range in `element`, in the order of the text, to
/// `replace`, which says what is there instead.
fn replace_markers(
    element: &mut XmlElement,
    replace: &mut impl FnMut(&XmlElement) -> Option<Vec<XmlNode>>,
) {
    let mut at = 0;
    while at < element.children.len() {
        let XmlNode::Element(child) = &mut element.children[at] else {
            at += 1;
            continue;
        };
        if is_repeated(child) {
            at += 1;
            continue;
        }
        let part = part_of(child).map(|(_, part, _)| part);
        if let Some(mut nodes) = part.and_then(|_| replace(child)) {
            if part == Some(REFERENCE) && has_more_than_a_mark(child) {
                let mut rest = child.clone();
                rest.children.retain(|node| {
                    !matches!(node, XmlNode::Element(mark) if mark.name == "w:commentReference")
                });
                nodes.push(XmlNode::Element(rest));
            }
            let count = nodes.len();
            element.children.splice(at..=at, nodes);
            at += count;
            continue;
        }
        let had = child.children.len();
        replace_markers(child, replace);
        // A change that held nothing but the mark of a comment.
        if had > 0 && child.children.is_empty() && is_revision(child) {
            element.children.remove(at);
        } else {
            at += 1;
        }
    }
}

fn new_element(name: &str, attributes: &[(&str, &str)], children: Vec<XmlNode>) -> XmlElement {
    XmlElement {
        id: XmlNodeId::new(0),
        name: name.into(),
        attributes: attributes
            .iter()
            .map(|(name, value)| XmlAttribute {
                name: (*name).into(),
                value: (*value).into(),
            })
            .collect(),
        children,
    }
}

/// The run that is the mark of a comment in `run`, without what else is there.
fn mark_alone(run: &XmlElement) -> XmlElement {
    let mut mark = run.clone();
    mark.children.retain(|node| {
        matches!(node, XmlNode::Element(child)
            if matches!(child.name.as_str(), "w:rPr" | "w:commentReference"))
    });
    mark
}

// ---------------------------------------------------------------------------
// Recording
// ---------------------------------------------------------------------------

/// The code of a piece that is no character.
const PARAGRAPH_END: u32 = 0x11_0000;
const TABLE: u32 = 0x11_0001;
const FIELD: u32 = 0x11_0002;
const EQUATION: u32 = 0x11_0003;
const OBJECT: u32 = 0x12_0000;

/// A character, an object or the end of a paragraph.
#[derive(Clone, Copy)]
struct Piece {
    code: u32,
    /// The element it is in, an index in [`Pieces::holders`].
    holder: usize,
    offset: usize,
}

/// Where a marker is among the pieces.
#[derive(Clone, Copy)]
struct Place {
    /// How many pieces, and how many of the author's own, are in front of it.
    piece: usize,
    own: usize,
    is_in_own: bool,
    order: usize,
}

/// The author whose insertions are left out.
#[derive(Clone, Copy)]
enum Whose<'a> {
    Nobody,
    Author(Option<&'a str>),
}

impl Whose<'_> {
    fn has(self, change: &XmlElement) -> bool {
        match self {
            Self::Nobody => false,
            Self::Author(author) => attribute(change, "w:author") == author,
        }
    }
}

/// A story as it is once the author's own insertions are rejected.
struct Pieces<'a> {
    whose: Whose<'a>,
    pieces: Vec<Piece>,
    own: usize,
    holders: Vec<Vec<usize>>,
    markers: HashMap<(bool, usize, String), (Place, &'a XmlElement)>,
    /// How many pieces are in front of each end of a move, by element and id.
    moves: HashMap<(String, String), usize>,
}

impl<'a> Pieces<'a> {
    fn of(element: &'a XmlElement, path: &[usize], whose: Whose<'a>) -> Self {
        let mut pieces = Self {
            whose,
            pieces: Vec::new(),
            own: 0,
            holders: Vec::new(),
            markers: HashMap::new(),
            moves: HashMap::new(),
        };
        pieces.read(element, &mut path.to_vec(), false, false);
        pieces
    }

    fn is_own(&self, holder: Option<&XmlElement>) -> bool {
        holder.is_some_and(|holder| {
            elements(&holder.children).any(|change| {
                matches!(change.name.as_str(), "w:ins" | "w:cellIns") && self.whose.has(change)
            })
        })
    }

    fn push(&mut self, code: u32, path: &[usize], offset: usize, is_own: bool) {
        if is_own {
            self.own += 1;
            return;
        }
        if self.holders.last().is_none_or(|last| last != path) {
            self.holders.push(path.to_vec());
        }
        self.pieces.push(Piece {
            code,
            holder: self.holders.len() - 1,
            offset,
        });
    }

    /// `is_own` in what the author inserted, `is_beside` in a paragraph whose
    /// end they inserted.
    fn read(
        &mut self,
        element: &'a XmlElement,
        path: &mut Vec<usize>,
        is_own: bool,
        is_beside: bool,
    ) {
        for (at, node) in element.children.iter().enumerate() {
            let XmlNode::Element(child) = node else {
                continue;
            };
            path.push(at);
            if let Some((is_comment, part, id)) = part_of(child) {
                let place = Place {
                    piece: self.pieces.len(),
                    own: self.own,
                    is_in_own: is_own || is_beside,
                    order: self.markers.len(),
                };
                let key = (is_comment, part, id.to_string());
                self.markers.entry(key).or_insert((place, child));
            }
            if child.name.starts_with("w:move") && child.name.contains("Range") {
                let id = attribute(child, "w:id").unwrap_or_default();
                self.moves
                    .insert((child.name.clone(), id.into()), self.pieces.len());
            }
            let named = |parent: &'a XmlElement, name: &str| {
                elements(&parent.children).find(|child| child.name == name)
            };
            match child.name.as_str() {
                "mc:Fallback" | "w:pPr" | "w:rPr" | "w:tblPr" | "w:trPr" | "w:tcPr"
                | "w:tblGrid" | "w:sectPr" | "w:sdtPr" | "w:sdtEndPr" | "w:proofErr"
                | "w:fldData" => {}
                "w:p" => {
                    let mark = named(child, "w:pPr").and_then(|own| named(own, "w:rPr"));
                    let ends_own = self.is_own(mark);
                    self.read(child, path, is_own, ends_own);
                    self.push(PARAGRAPH_END, path, 0, is_own || ends_own);
                }
                "w:tbl" => {
                    let mut rows = elements(&child.children).filter(|row| row.name == "w:tr");
                    let is_new = rows.all(|row| self.is_own(named(row, "w:trPr")));
                    self.push(TABLE, path, 0, is_own || is_new);
                    self.read(child, path, is_own, false);
                }
                "w:tr" | "w:tc" => {
                    let properties = format!("{}Pr", child.name);
                    let is_new = self.is_own(named(child, &properties));
                    self.read(child, path, is_own || is_new, false);
                }
                "w:ins" => {
                    let is_new = self.whose.has(child);
                    self.read(child, path, is_own || is_new, is_beside);
                }
                "w:r" => self.read_run(child, path, is_own),
                "w:fldSimple" => {
                    // As the complex field that its deleted copy is.
                    self.push(FIELD, path, 0, is_own);
                    let code = attribute(child, "w:instr").unwrap_or_default();
                    for character in code.chars() {
                        self.push(character.into(), path, 0, is_own);
                    }
                    self.push(FIELD, path, 0, is_own);
                    self.read(child, path, is_own, is_beside);
                    self.push(FIELD, path, 0, is_own);
                }
                "m:oMath" | "m:oMathPara" => self.push(EQUATION, path, 0, is_own),
                _ => self.read(child, path, is_own, is_beside),
            }
            path.pop();
        }
    }

    fn read_run(&mut self, run: &'a XmlElement, path: &mut Vec<usize>, is_own: bool) {
        for (at, node) in run.children.iter().enumerate() {
            let XmlNode::Element(child) = node else {
                continue;
            };
            path.push(at);
            match child.name.as_str() {
                "w:rPr" | "w:commentReference" | "w:lastRenderedPageBreak" => {}
                _ if is_text(child) => {
                    let mut offset = 0;
                    for node in &child.children {
                        if let XmlNode::Text(text) | XmlNode::CData(text) = node {
                            for (at, character) in text.char_indices() {
                                self.push(character.into(), path, offset + at, is_own);
                            }
                            offset += text.len();
                        }
                    }
                }
                "w:fldChar" => self.push(FIELD, path, 0, is_own),
                name => {
                    let code = OBJECT + (stable_hash(&[name]) & 0xffff);
                    self.push(code, path, 0, is_own);
                    self.read_boxes(child, path, is_own);
                }
            }
            path.pop();
        }
    }

    fn read_boxes(&mut self, element: &'a XmlElement, path: &mut Vec<usize>, is_own: bool) {
        for (at, node) in element.children.iter().enumerate() {
            let XmlNode::Element(child) = node else {
                continue;
            };
            path.push(at);
            if child.name == "w:txbxContent" {
                self.read(child, path, is_own, false);
            } else if !is_repeated(child) {
                self.read_boxes(child, path, is_own);
            }
            path.pop();
        }
    }
}

/// A place in a story to put markers at: before or behind a piece.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Spot {
    Before(usize),
    Behind(usize),
}

impl Spot {
    fn order(self) -> (usize, bool) {
        match self {
            Self::Before(piece) => (piece, false),
            Self::Behind(piece) => (piece, true),
        }
    }
}

/// Markers to put in before or behind a piece of the element at `path`.
struct PutIn {
    path: Vec<usize>,
    offset: usize,
    is_behind: bool,
    is_paragraph_end: bool,
    nodes: Vec<XmlNode>,
}

/// The markers `put_in`, each with its story, spot and order, by where in the
/// tree they go and in the order of the text.
fn spelled_out(
    stories: &[Pieces],
    mut put_in: Vec<(usize, Spot, usize, XmlElement)>,
) -> Vec<PutIn> {
    put_in.sort_by_key(|(story, spot, order, _)| (*story, spot.order(), *order));
    let groups = put_in.chunk_by(|one, other| (one.0, one.1) == (other.0, other.1));
    groups
        .map(|group| {
            let (story, spot, ..) = group[0];
            let story = &stories[story];
            let (at, is_behind) = spot.order();
            let piece = story.pieces[at];
            let length = char::from_u32(piece.code)
                .filter(|_| is_behind)
                .map_or(0, char::len_utf8);
            PutIn {
                path: story.holders[piece.holder].clone(),
                offset: piece.offset + length,
                is_behind,
                is_paragraph_end: piece.code == PARAGRAPH_END,
                nodes: (group.iter())
                    .map(|(.., node)| XmlNode::Element(node.clone()))
                    .collect(),
            }
        })
        .collect()
}

/// The comments there were before an edit.
#[derive(Default)]
pub(super) struct KnownComments {
    /// [`comment_hashes`], those of the ones without a paragraph id by the id
    /// that is `given` to them.
    hashes: HashMap<String, u32>,
    given: HashMap<String, String>,
    /// The first comment of the thread of each reply.
    replies: HashMap<String, String>,
    /// The ones that got an old place.
    placed: HashSet<String>,
}

/// What the old places of an edit are made with.
pub(super) struct OldPlaces<'a> {
    pub(super) author: Option<&'a str>,
    pub(super) date: Option<&'a str>,
    pub(super) comments: &'a mut KnownComments,
    /// The markers after the edit in the other parts of the file, by element
    /// and id.
    pub(super) elsewhere: &'a HashSet<(String, String)>,
    /// The copies of notes: what was in the first is now in the second.
    pub(super) copied_notes: &'a [(NoteKind, String, String)],
    /// The first id of a change that the edit made.
    pub(super) first_change: u32,
    /// The next id for a change and for a bookmark.
    pub(super) next_change: &'a mut u32,
    pub(super) next_bookmark: &'a mut u32,
}

/// The start, the end and the mark of a range, each with where it is.
type PlacedParts<'a> = [Option<(Place, &'a XmlElement)>; 3];

/// A range before the edit, and what of it is known.
#[derive(Clone)]
struct Before<'a> {
    id: RangeId,
    /// The id of its markers, and the story it is in.
    marker: String,
    story: usize,
    parts: PlacedParts<'a>,
}

impl Before<'_> {
    fn is_comment(&self) -> bool {
        matches!(self.id, RangeId::Comment(_))
    }

    fn places(&self) -> impl Iterator<Item = (usize, Place)> + '_ {
        let at = |(part, place): (usize, &Option<(Place, _)>)| Some((part, place.as_ref()?.0));
        self.parts.iter().enumerate().filter_map(at)
    }

    /// Whether what it was on goes from the file when the author takes back
    /// their own insertions.
    fn is_own(&self) -> bool {
        let mut places = self.places();
        let Some((_, first)) = places.next() else {
            return true;
        };
        let last = places.last().map_or(first, |(_, last)| last);
        self.places().all(|(_, place)| place.is_in_own)
            || (first.piece == last.piece && first.own != last.own)
    }
}

impl OldPlaces<'_> {
    /// Puts a hidden bookmark in `now`, the story `before` with an edit
    /// recorded, at the old place of every comment and bookmark that is not
    /// there any more.
    pub(super) fn keep(mut self, before: &XmlElement, now: &mut XmlElement) {
        let pairs = self.stories(before, now);
        let author = Whose::Author(self.author);
        let was: Vec<Pieces> = pairs
            .iter()
            .filter_map(|(old, _)| Some(Pieces::of(element_at(before, old)?, old, author)))
            .collect();
        let mut ranges = ranges_of(&was);
        if ranges.is_empty() {
            return;
        }
        self.drop_copies(now);
        self.drop_cut(&ranges, now);
        let turns = self.turns(now);
        self.bring_back(&mut ranges, now);
        // In a note too that is not compared: one that moved has its old
        // content in a copy.
        let mut there = HashSet::new();
        replace_markers(now, &mut |marker| {
            let (is_comment, part, id) = part_of(marker)?;
            there.insert((is_comment, part, id.to_string()));
            None
        });

        let put_in = {
            let mut put_in = Vec::new();
            let is: Vec<Pieces> = pairs
                .iter()
                .filter_map(|(_, new)| Some(Pieces::of(element_at(now, new)?, new, author)))
                .collect();
            let matched: Vec<Matched> = std::iter::zip(&was, &is)
                .map(|(was, is)| Matched::new(&was.pieces, &is.pieces))
                .collect();
            for range in &ranges {
                let story = &matched[range.story];
                let is_there = |part: usize| {
                    let key = (range.is_comment(), part, range.marker.clone());
                    there.contains(&key) || self.elsewhere.contains(&marker_key(range, part))
                };
                let is_gone = !range.places().any(|(part, _)| is_there(part));
                let is_moved = range.places().any(|(part, was)| {
                    let key = (range.is_comment(), part, range.marker.clone());
                    is[range.story].markers.get(&key).is_none_or(|(is, _)| {
                        (is.is_in_own && !was.is_in_own)
                            || !story.is_same_place(was.piece, is.piece)
                    })
                });
                let has_own = range.places().any(|(_, place)| place.is_in_own);
                let turn = turns
                    .iter()
                    .filter(|(name, _)| self.stands_for(name, range))
                    .map(|(name, _)| name.turn)
                    .max();
                let has_place = turn.is_some() || self.answers_placed(range, &turns);
                // What it is on is new since the old place it has already.
                if !is_gone && (!is_moved || (has_own && has_place)) {
                    continue;
                }
                let spots = story.spots(range);
                let nodes = if is_gone {
                    range.itself()
                } else {
                    self.old_place(range, turn.map_or(0, |turn| turn + 1))
                };
                for (part, order, node) in nodes {
                    if let Some(spot) = spots[part] {
                        put_in.push((range.story, spot, order, node));
                    }
                }
            }
            spelled_out(&is, put_in)
        };
        self.put_all_in(now, put_in);
    }

    /// The last first, so that the others stay where they are.
    fn put_all_in(&mut self, story: &mut XmlElement, put_in: Vec<PutIn>) {
        for put_in in put_in.into_iter().rev() {
            self.insert(story, put_in);
        }
    }

    /// The paths of what is compared in `before` and `now`: each note apart.
    fn stories(&self, before: &XmlElement, now: &XmlElement) -> Vec<(Vec<usize>, Vec<usize>)> {
        if !before.name.ends_with("notes") {
            return vec![(Vec::new(), Vec::new())];
        }
        let notes = |root: &XmlElement| -> Vec<(usize, String)> {
            let is_note = |(at, node): (usize, &XmlNode)| match node {
                XmlNode::Element(note) => Some((at, attribute(note, "w:id")?.to_string())),
                _ => None,
            };
            root.children
                .iter()
                .enumerate()
                .filter_map(is_note)
                .collect()
        };
        let now = notes(now);
        notes(before)
            .into_iter()
            .filter_map(|(at, id)| {
                let copy = self.copied_notes.iter().find(|(kind, from, _)| {
                    *from == id && before.name == format!("{}s", kind.note_tag())
                });
                let id = copy.map_or(&id, |(_, _, copy)| copy);
                let (new, _) = now.iter().find(|(_, new)| new == id)?;
                Some((vec![at], vec![*new]))
            })
            .collect()
    }

    /// Of the markers that a copy of content brought along, the ones that are
    /// still in the content itself. A copy has no ids of the tree.
    fn drop_copies(&self, now: &mut XmlElement) {
        fn count(element: &XmlElement, found: &mut HashMap<(bool, usize, String), usize>) {
            for child in elements(&element.children).filter(|child| !is_repeated(child)) {
                if let Some((is_comment, part, id)) = part_of(child) {
                    *found.entry((is_comment, part, id.into())).or_default() += 1;
                }
                count(child, found);
            }
        }
        let mut left = HashMap::new();
        count(now, &mut left);
        if self.elsewhere.is_empty() && left.values().all(|count| *count == 1) {
            return;
        }
        replace_markers(now, &mut |marker| {
            let (is_comment, part, id) = part_of(marker)?;
            let left = left.get_mut(&(is_comment, part, id.to_string()))?;
            let is_copy = marker.id == XmlNodeId::new(0)
                && (*left > 1
                    || self
                        .elsewhere
                        .contains(&(marker_name(is_comment, part).into(), id.into())));
            is_copy.then(|| {
                *left -= 1;
                Vec::new()
            })
        });
    }

    /// Takes out what is left of the `ranges` that the edit cut a part of.
    fn drop_cut(&self, ranges: &[Before], now: &mut XmlElement) {
        let mut left = HashSet::new();
        replace_markers(now, &mut |marker| {
            let (is_comment, part, id) = part_of(marker)?;
            left.insert((is_comment, part, id.to_string()));
            None
        });
        let cut: HashSet<(bool, &str)> = ranges
            .iter()
            .filter(|range| {
                range.places().any(|(part, _)| {
                    !left.contains(&(range.is_comment(), part, range.marker.clone()))
                        && !self.elsewhere.contains(&marker_key(range, part))
                })
            })
            .map(|range| (range.is_comment(), range.marker.as_str()))
            .collect();
        if cut.is_empty() {
            return;
        }
        replace_markers(now, &mut |marker| {
            let (is_comment, _, id) = part_of(marker)?;
            cut.contains(&(is_comment, id)).then(Vec::new)
        });
    }

    /// The old places in `now`, each with the id of its markers.
    fn turns(&self, now: &mut XmlElement) -> Vec<(OldPlace, String)> {
        let mut turns = Vec::new();
        replace_markers(now, &mut |marker| {
            let place = attribute(marker, "w:name").and_then(OldPlace::parse)?;
            turns.push((place, attribute(marker, "w:id")?.to_string()));
            None
        });
        turns
    }

    fn stands_for(&self, place: &OldPlace, range: &Before) -> bool {
        self.old_name(range, place.stands, place.turn)
            .is_some_and(|name| (name.range, name.stands) == (place.range, place.stands))
    }

    /// The first comment of the thread that `range` is a reply in.
    fn answered(&self, range: &Before) -> Option<&String> {
        match &range.id {
            RangeId::Comment(id) => self.comments.replies.get(id),
            RangeId::Bookmark(_) => None,
        }
    }

    /// Whether `range` is a reply to a comment that has an old place.
    fn answers_placed(&self, range: &Before, places: &[(OldPlace, String)]) -> bool {
        let answered = self.answered(range);
        let hash = answered.and_then(|id| self.comments.hashes.get(id));
        hash.is_some_and(|hash| {
            (places.iter())
                .any(|(place, _)| place.stands != Stands::Bookmark && place.range == *hash)
        })
    }

    /// Of the `ranges` that were on nothing but the author's own insertion
    /// leaves out the ones that the edit took out with it. One of these that
    /// has an old place goes back there, with the replies that have none.
    fn bring_back(&self, ranges: &mut Vec<Before>, now: &mut XmlElement) {
        let turns = self.turns(now);
        let mut left = HashSet::new();
        replace_markers(now, &mut |marker| {
            let (is_comment, _, id) = part_of(marker)?;
            left.insert((is_comment, id.to_string()));
            None
        });
        type Parts = [Option<XmlElement>; 3];
        let mut back: HashMap<String, (OldPlace, Vec<Parts>)> = HashMap::new();
        let mut replies: Vec<(RangeId, Parts)> = Vec::new();
        ranges.retain(|range| {
            let is_gone = !left.contains(&(range.is_comment(), range.marker.clone()))
                && !(range.places())
                    .any(|(part, _)| self.elsewhere.contains(&marker_key(range, part)));
            if !(is_gone && range.is_own()) {
                return true;
            }
            let places = turns
                .iter()
                .filter(|(place, _)| self.stands_for(place, range));
            let turn = places.clone().map(|(place, _)| place.turn).max();
            let parts = range.parts.map(|part| Some(part?.1.clone()));
            for (place, id) in places.filter(|(place, _)| Some(place.turn) == turn) {
                back.insert(id.clone(), (place.clone(), vec![parts.clone()]));
            }
            if turn.is_none() && self.answers_placed(range, &turns) {
                replies.push((range.id.clone(), parts));
            }
            false
        });
        for (reply, parts) in replies {
            let RangeId::Comment(reply) = reply else {
                continue;
            };
            let answered = &self.comments.hashes[&self.comments.replies[&reply]];
            for (place, held) in back.values_mut() {
                if place.stands != Stands::Bookmark && place.range == *answered {
                    held.push(parts.clone());
                }
            }
        }
        if back.is_empty() {
            return;
        }
        let has_mark: HashSet<(u32, u32)> = back
            .values()
            .filter(|(place, _)| place.stands == Stands::Reference)
            .map(|(place, _)| (place.range, place.turn))
            .collect();
        replace_markers(now, &mut |marker| {
            let (is_comment, part, id) = part_of(marker)?;
            let (place, parts) = back.get(id).filter(|_| !is_comment)?;
            let has_mark = has_mark.contains(&(place.range, place.turn));
            let nodes = parts
                .iter()
                .flat_map(|parts| put_back(place.stands, part, parts, has_mark));
            Some(nodes.collect())
        });
    }

    /// The name of an old place of `range`.
    fn old_name(&self, range: &Before, stands: Stands, turn: u32) -> Option<OldPlace> {
        let (hash, id) = match &range.id {
            RangeId::Bookmark(name) => (stable_hash(&[name]), None),
            RangeId::Comment(id) => (*self.comments.hashes.get(id)?, id.parse().ok()),
        };
        Some(OldPlace {
            stands,
            range: hash,
            change: change_hash(self.author, self.date),
            turn,
            id,
        })
    }

    /// The markers of the old place of `range`: which of its parts each is
    /// put at, and its order.
    fn old_place(&mut self, range: &Before, turn: u32) -> Vec<(usize, usize, XmlElement)> {
        self.old_place_of(range, turn, change_hash(self.author, self.date))
    }

    /// [`Self::old_place`] of an edit with the hash `change`.
    fn old_place_of(
        &mut self,
        range: &Before,
        turn: u32,
        change: u32,
    ) -> Vec<(usize, usize, XmlElement)> {
        if let RangeId::Comment(id) = &range.id {
            self.comments.placed.insert(id.clone());
        }
        let mut nodes = Vec::new();
        let mut push = |stands: Stands, start: usize, end: usize| {
            let (Some((first, _)), Some((last, _)), Some(name)) = (
                range.parts[start],
                range.parts[end],
                self.old_name(range, stands, turn),
            ) else {
                return;
            };
            let name = OldPlace { change, ..name };
            let id = self.next_bookmark.to_string();
            *self.next_bookmark += 1;
            let start_attributes = [("w:id", id.as_str()), ("w:name", &name.name())];
            nodes.extend([
                (
                    start,
                    first.order * 2,
                    new_element("w:bookmarkStart", &start_attributes, Vec::new()),
                ),
                (
                    end,
                    last.order * 2 + 1,
                    new_element("w:bookmarkEnd", &start_attributes[..1], Vec::new()),
                ),
            ]);
        };
        if !range.is_comment() {
            push(Stands::Bookmark, START, END);
            return nodes;
        }
        push(Stands::Comment, START, END);
        let place = |part: usize| range.parts[part].map(|(place, _)| (place.piece, place.own));
        if place(END) != place(REFERENCE) {
            push(Stands::Reference, REFERENCE, REFERENCE);
        }
        nodes
    }

    fn insert(&mut self, story: &mut XmlElement, put_in: PutIn) {
        let PutIn {
            path,
            offset,
            is_behind,
            is_paragraph_end,
            nodes,
        } = put_in;
        let Some((&last, holder)) = path.split_last() else {
            return;
        };
        if is_paragraph_end {
            if let Some(paragraph) = element_at_mut(story, &path) {
                paragraph.children.extend(nodes);
            }
            return;
        }
        let Some(parent) = element_at_mut(story, holder) else {
            return;
        };
        let mut place = holder.to_vec();
        let at = if parent.name == "w:r" {
            let Some(run) = place.pop() else {
                return;
            };
            let (left, right) = split_run(parent, last, offset, is_behind);
            let is_whole = left.is_none() || right.is_none();
            let goes_behind = right.is_none();
            if let Some(holder) = element_at_mut(story, &place).filter(|_| !is_whole) {
                let halves = [left, right].into_iter().flatten().map(XmlNode::Element);
                holder.children.splice(run..=run, halves);
            }
            run + usize::from(!is_whole || goes_behind)
        } else {
            last + usize::from(is_behind)
        };
        self.insert_outside(story, place, at, nodes);
    }

    /// Puts `nodes` at `at` in the element at `path`, or beside it where that
    /// is one place. A change that the edit made is two around them.
    fn insert_outside(
        &mut self,
        story: &mut XmlElement,
        mut path: Vec<usize>,
        mut at: usize,
        nodes: Vec<XmlNode>,
    ) {
        while let Some(holder) = element_at(story, &path) {
            let is_inline = is_revision(holder)
                || matches!(
                    holder.name.as_str(),
                    "w:hyperlink" | "w:smartTag" | "w:customXml" | "w:sdt" | "w:sdtContent"
                );
            let Some(&own) = path.last().filter(|_| is_inline) else {
                break;
            };
            let holds = |nodes: &[XmlNode]| {
                elements(nodes).any(|child| {
                    !matches!(child.name.as_str(), "w:sdtPr" | "w:sdtEndPr" | "w:proofErr")
                })
            };
            let is_first = !holds(&holder.children[..at]);
            let is_last = !holds(&holder.children[at..]);
            let is_new = attribute(holder, "w:id")
                .and_then(|id| id.parse::<u32>().ok())
                .is_some_and(|id| id >= self.first_change);
            if !is_first && !is_last {
                if !(is_revision(holder) && is_new) {
                    break;
                }
                let mut rest = holder.clone();
                rest.id = XmlNodeId::new(0);
                rest.children.drain(..at);
                for attribute in &mut rest.attributes {
                    if attribute.name == "w:id" {
                        attribute.value = self.next_change.to_string();
                    }
                }
                *self.next_change += 1;
                if let Some(holder) = element_at_mut(story, &path) {
                    holder.children.truncate(at);
                }
                path.pop();
                if let Some(parent) = element_at_mut(story, &path) {
                    let rest = XmlNode::Element(rest);
                    parent.children.insert(own + 1, rest);
                }
                at = own + 1;
                continue;
            }
            path.pop();
            at = own + usize::from(!is_first);
        }
        if let Some(holder) = element_at_mut(story, &path) {
            holder.children.splice(at..at, nodes);
        }
    }
}

impl<'a> Before<'a> {
    /// The range with the parts that are in one copy of `change` in the other.
    fn in_other_copy(&self, change: &Move) -> Option<Before<'a>> {
        let [from, to] = &change.copies;
        [(from, to), (to, from)]
            .into_iter()
            .find_map(|(on, other)| {
                let mut moved = self.clone();
                let mut is_moved = false;
                for (part, held) in moved.parts.iter_mut().enumerate() {
                    let Some((place, _)) = held else {
                        continue;
                    };
                    let is_in = match part {
                        START => on.start <= place.piece && place.piece < on.end,
                        _ => on.start < place.piece && place.piece <= on.end,
                    };
                    if is_in {
                        place.piece = place.piece - on.start + other.start;
                        is_moved = true;
                    }
                }
                let place = |part: usize| Some(moved.parts[part]?.0.piece);
                let is_in_order =
                    std::iter::zip(place(START), place(END)).all(|(start, end)| start <= end);
                (is_moved && is_in_order).then_some(moved)
            })
    }

    fn is_at(&self, other: &Before) -> bool {
        std::iter::zip(&self.parts, &other.parts).all(|(one, other)| {
            one.map(|(place, _)| place.piece) == other.map(|(place, _)| place.piece)
        })
    }

    /// Its own markers, as [`OldPlaces::old_place`] gives those of an old one.
    fn itself(&self) -> Vec<(usize, usize, XmlElement)> {
        let mut nodes = Vec::new();
        for (part, held) in self.parts.iter().enumerate() {
            if let Some((place, marker)) = held {
                let marker = if part == REFERENCE {
                    mark_alone(marker)
                } else {
                    (*marker).clone()
                };
                nodes.push((part, place.order * 2, marker));
            }
        }
        nodes
    }
}

fn marker_name(is_comment: bool, part: usize) -> &'static str {
    match (is_comment, part) {
        (false, START) => "w:bookmarkStart",
        (false, _) => "w:bookmarkEnd",
        (true, START) => "w:commentRangeStart",
        (true, END) => "w:commentRangeEnd",
        (true, _) => "w:commentReference",
    }
}

fn marker_key(range: &Before, part: usize) -> (String, String) {
    let name = marker_name(range.is_comment(), part);
    (name.to_string(), range.marker.clone())
}

/// The whole ranges in `stories`.
fn ranges_of<'a>(stories: &[Pieces<'a>]) -> Vec<Before<'a>> {
    let mut found: BTreeMap<(usize, bool, String), PlacedParts<'a>> = BTreeMap::new();
    for (index, story) in stories.iter().enumerate() {
        for ((is_comment, part, id), held) in &story.markers {
            found.entry((index, *is_comment, id.clone())).or_default()[*part] = Some(*held);
        }
    }
    let ranges = found
        .into_iter()
        .filter_map(|((story, is_comment, marker), parts)| {
            let is_whole = parts[START].is_some() == parts[END].is_some();
            let (start, id) = if is_comment {
                parts[REFERENCE]?;
                (parts[START], RangeId::Comment(marker.clone()))
            } else {
                let name = attribute(parts[START]?.1, "w:name")?;
                (parts[START], RangeId::Bookmark(name.to_string()))
            };
            let is_in_order = std::iter::zip(start, parts[END])
                .all(|((start, _), (end, _))| start.order < end.order);
            (is_whole && is_in_order).then_some(Before {
                id,
                marker,
                story,
                parts,
            })
        });
    ranges.collect()
}

/// Which piece of a story is which before an edit.
struct Matched {
    /// For each piece there was, the one it is now.
    now: Vec<Option<usize>>,
    was_structural: Vec<bool>,
    count: usize,
}

impl Matched {
    /// Every piece as itself.
    fn same(pieces: &[Piece]) -> Self {
        Self::new(pieces, pieces)
    }

    fn new(was: &[Piece], is: &[Piece]) -> Self {
        let mut now = vec![None; was.len()];
        let matched = align(was.len(), is.len(), |a, b| was[a].code == is[b].code);
        for (at, old) in matched.into_iter().enumerate() {
            if let Some(old) = old {
                now[old] = Some(at);
            }
        }
        Self {
            now,
            was_structural: was
                .iter()
                .map(|piece| matches!(piece.code, PARAGRAPH_END | TABLE))
                .collect(),
            count: is.len(),
        }
    }

    fn is_same_place(&self, was: usize, is: usize) -> bool {
        let before = was.checked_sub(1).and_then(|before| self.now[before]);
        let behind = self.now.get(was).copied().flatten();
        behind.map_or(was == self.now.len() && is == self.count, |piece| {
            piece == is
        }) || before.is_some_and(|piece| piece + 1 == is)
    }

    /// Where the parts of `range` go.
    fn spots(&self, range: &Before) -> [Option<Spot>; 3] {
        let place = |part: usize| range.parts[part].map(|(place, _)| place.piece);
        let before = |piece: usize| {
            let next = self.now.get(piece..)?.iter().flatten().next();
            next.map(|&piece| Spot::Before(piece))
        };
        let behind = |piece: usize| {
            let last = self.now[..piece].iter().rposition(Option::is_some)?;
            (!self.was_structural[last]).then(|| self.now[last].map(Spot::Behind))?
        };
        let end = |start: Option<usize>, end: Option<usize>| {
            let end = end?;
            // One on nothing has both ends at one spot.
            let is_empty = start == Some(end);
            (!is_empty)
                .then(|| behind(end))
                .flatten()
                .or_else(|| before(end))
                .or_else(|| behind(end))
        };
        let start = place(START);
        let mark = if place(REFERENCE) == place(END) {
            end(start, place(REFERENCE))
        } else {
            end(None, place(REFERENCE))
        };
        [
            start.and_then(|start| before(start).or_else(|| behind(start))),
            end(start, place(END)),
            mark,
        ]
    }
}

fn element_at<'a>(root: &'a XmlElement, path: &[usize]) -> Option<&'a XmlElement> {
    path.iter()
        .try_fold(root, |element, at| match element.children.get(*at)? {
            XmlNode::Element(child) => Some(child),
            _ => None,
        })
}

fn element_at_mut<'a>(root: &'a mut XmlElement, path: &[usize]) -> Option<&'a mut XmlElement> {
    path.iter()
        .try_fold(root, |element, at| match element.children.get_mut(*at)? {
            XmlNode::Element(child) => Some(child),
            _ => None,
        })
}

/// `run` in front of and from `offset` of its child `at`; `None` for a half
/// with nothing in it.
fn split_run(
    run: &XmlElement,
    at: usize,
    offset: usize,
    is_behind: bool,
) -> (Option<XmlElement>, Option<XmlElement>) {
    let is_properties =
        |node: &XmlNode| matches!(node, XmlNode::Element(child) if child.name == "w:rPr");
    let properties = run.children.iter().filter(|node| is_properties(node));
    let mut left: Vec<XmlNode> = properties.clone().cloned().collect();
    let mut right = left.clone();
    for (index, node) in run.children.iter().enumerate() {
        if is_properties(node) {
            continue;
        }
        let XmlNode::Element(child) = node else {
            if index < at { &mut left } else { &mut right }.push(node.clone());
            continue;
        };
        let text = match child.children.as_slice() {
            [XmlNode::Text(text)] if is_text(child) => Some(text),
            _ => None,
        };
        let halves = text
            .filter(|_| index == at)
            .and_then(|text| Some((text.get(..offset)?, text.get(offset..)?)))
            .filter(|(left, right)| !left.is_empty() && !right.is_empty());
        if let Some((before, behind)) = halves {
            let half = |text: &str| {
                let mut half = child.clone();
                half.children = vec![XmlNode::Text(text.into())];
                half.attributes
                    .retain(|attribute| attribute.name != "xml:space");
                half.attributes.push(XmlAttribute {
                    name: "xml:space".into(),
                    value: "preserve".into(),
                });
                XmlNode::Element(half)
            };
            left.push(half(before));
            right.push(half(behind));
        } else if index < at || (index == at && (is_behind || (text.is_some() && offset > 0))) {
            left.push(node.clone());
        } else {
            right.push(node.clone());
        }
    }
    let half = |children: Vec<XmlNode>, id: XmlNodeId| {
        let has_content = elements(&children).any(|child| child.name != "w:rPr");
        has_content.then(|| XmlElement {
            id,
            children,
            ..run.clone()
        })
    };
    let left = half(left, run.id);
    let mut right = half(right, XmlNodeId::new(0));
    // Each element is in one tree only once.
    fn forget(element: &mut XmlElement) {
        element.id = XmlNodeId::new(0);
        for child in &mut element.children {
            if let XmlNode::Element(child) = child {
                forget(child);
            }
        }
    }
    if left.is_some() {
        right.iter_mut().for_each(forget);
    }
    (left, right)
}

/// What takes the place of the marker of an old place, its start or end, once
/// the range with `parts` goes back there.
fn put_back(
    stands: Stands,
    part: usize,
    parts: &[Option<XmlElement>; 3],
    has_mark_apart: bool,
) -> Vec<XmlNode> {
    let marks: &[usize] = match (stands, part) {
        (Stands::Reference, START) => &[REFERENCE],
        (Stands::Reference, _) => &[],
        (_, START) => &[START],
        (Stands::Comment, _) if !has_mark_apart => &[END, REFERENCE],
        _ => &[END],
    };
    let marks = marks.iter().filter_map(|&part| {
        let marker = parts[part].as_ref()?;
        Some(if part == REFERENCE {
            mark_alone(marker)
        } else {
            marker.clone()
        })
    });
    marks.map(XmlNode::Element).collect()
}

// ---------------------------------------------------------------------------
// Deciding
// ---------------------------------------------------------------------------

/// The markers of the ranges in the file and the changes around them, in the
/// order of the text.
#[derive(Default)]
struct Markers {
    /// How many elements were read.
    at: usize,
    /// How much text, how many objects among it, was read.
    read: usize,
    /// Where each marker is, and how much is in front of it.
    places: Vec<usize>,
    behind: Vec<usize>,
    /// The markers of each range, by their number.
    ranges: HashMap<RangeId, [Option<usize>; 3]>,
    /// The names of the bookmarks, by the id of their markers.
    names: HashMap<String, String>,
    elements: Vec<XmlElement>,
    /// Each change, by the hash of who made it and when, and what it is on.
    changes: Vec<(u32, Range<usize>)>,
    /// Where the reference to each note is, by the name and id of the note.
    references: HashMap<(String, String), usize>,
}

impl Markers {
    /// Reads a part of the file. The ids of bookmarks need not be their own in
    /// another part, and the end of one can be in front of its start.
    fn read_part(&mut self, root: &XmlElement) {
        fn name(element: &XmlElement, names: &mut HashMap<String, String>) {
            for child in elements(&element.children) {
                if child.name == "w:bookmarkStart" {
                    let of = |name: &str| attribute(child, name).unwrap_or_default().to_string();
                    names.insert(of("w:id"), of("w:name"));
                }
                name(child, names);
            }
        }
        self.names.clear();
        name(root, &mut self.names);
        self.read(root);
    }

    fn read(&mut self, element: &XmlElement) {
        for child in elements(&element.children).filter(|child| !is_repeated(child)) {
            self.at += 1;
            let start = self.at;
            if let Some((is_comment, part, id)) = part_of(child) {
                let range = if is_comment {
                    Some(RangeId::Comment(id.into()))
                } else {
                    self.names.get(id).cloned().map(RangeId::Bookmark)
                };
                if let Some(range) = range {
                    self.ranges.entry(range).or_default()[part] = Some(self.places.len());
                }
                self.places.push(start);
                self.behind.push(self.read);
                self.elements.push(child.clone());
                continue;
            }
            if is_text(child) {
                let text = child.children.iter().map(|node| match node {
                    XmlNode::Text(text) | XmlNode::CData(text) => text.len(),
                    _ => 0,
                });
                self.read += text.sum::<usize>();
            } else if (element.name == "w:r" && child.name != "w:rPr") || child.name == "m:oMath" {
                self.read += 1;
            }
            let id = || attribute(child, "w:id").unwrap_or_default().to_string();
            if let Some(note) = child.name.strip_suffix("Reference") {
                self.references.insert((note.into(), id()), start);
            }
            self.read(child);
            self.at += 1;
            let mark = |path: &[&str]| {
                let holder = path.iter().try_fold(child, |holder, name| {
                    elements(&holder.children).find(|child| child.name == *name)
                });
                holder.into_iter().flat_map(|holder| {
                    elements(&holder.children).filter(|change| {
                        is_revision(change)
                            || matches!(change.name.as_str(), "w:cellIns" | "w:cellDel")
                    })
                })
            };
            let around: Vec<&XmlElement> = match child.name.as_str() {
                "w:p" => mark(&["w:pPr", "w:rPr"]).collect(),
                "w:tr" => mark(&["w:trPr"]).collect(),
                "w:tc" => mark(&["w:tcPr"]).collect(),
                "w:pPr" | "w:rPr" | "w:trPr" | "w:tcPr" => Vec::new(),
                _ if is_revision(child) => vec![child],
                _ => Vec::new(),
            };
            for change in around {
                let hash = change_hash(attribute(change, "w:author"), attribute(change, "w:date"));
                self.changes.push((hash, start..self.at));
            }
            // What a note says comes and goes with its reference.
            if matches!(child.name.as_str(), "w:footnote" | "w:endnote") {
                let reference = self.references.get(&(child.name.clone(), id()));
                let around: Vec<u32> = (self.changes.iter())
                    .filter(|(_, on)| reference.is_some_and(|at| on.contains(at)))
                    .map(|(hash, _)| *hash)
                    .collect();
                let on = start..self.at;
                self.changes
                    .extend(around.into_iter().map(|hash| (hash, on.clone())));
            }
        }
    }

    fn holds_something(&self, range: &[Option<usize>; 3]) -> bool {
        matches!(range, [Some(start), Some(end), _] if self.behind[*start] < self.behind[*end])
    }

    /// Whether a change of `hash` that is not decided is on or between the
    /// two markers.
    fn is_open(&self, hash: u32, one: usize, other: usize) -> bool {
        let (one, other) = (self.places[one], self.places[other]);
        let (first, last) = (one.min(other), one.max(other));
        self.changes
            .iter()
            .any(|(change, on)| *change == hash && on.start <= last && first <= on.end)
    }

    /// [`Self::is_open`] for the parts of `range` and its old `places`.
    fn is_undecided(
        &self,
        hash: u32,
        range: &[Option<usize>; 3],
        places: &[Option<usize>; 3],
    ) -> bool {
        std::iter::zip(range, places)
            .filter_map(|(one, other)| Some(((*one)?, (*other)?)))
            .any(|(one, other)| self.is_open(hash, one, other))
    }
}

/// The text that a move took from one place to another: the pieces of both.
struct Move {
    copies: [Range<usize>; 2],
    change: u32,
}

/// The moves another program recorded, which have a name that both copies
/// bear, where the text is still the same in both. A deletion and an insertion
/// that have the same text have nothing in the file that makes them one edit.
fn moves_in(story: &XmlElement, pieces: &Pieces) -> Vec<Move> {
    fn starts<'a>(element: &'a XmlElement, found: &mut Vec<&'a XmlElement>) {
        for child in elements(&element.children).filter(|child| !is_repeated(child)) {
            if matches!(
                child.name.as_str(),
                "w:moveFromRangeStart" | "w:moveToRangeStart"
            ) {
                found.push(child);
            }
            starts(child, found);
        }
    }
    let mut found = Vec::new();
    starts(story, &mut found);
    let copies = |kind: &str, name: &str| -> Vec<(&XmlElement, Range<usize>)> {
        let named = found.iter().filter(|start| {
            start.name == format!("{kind}RangeStart") && attribute(start, "w:name") == Some(name)
        });
        named
            .filter_map(|start| {
                let id = attribute(start, "w:id")?;
                let place = |part: &str| pieces.moves.get(&(format!("{kind}{part}"), id.into()));
                let on = *place("RangeStart")?..*place("RangeEnd")?;
                (on.start < on.end).then_some((*start, on))
            })
            .collect()
    };
    let names = found
        .iter()
        .filter(|start| start.name == "w:moveFromRangeStart")
        .filter_map(|start| attribute(start, "w:name"));
    names
        .filter_map(|name| {
            let (from, to) = (copies("w:moveFrom", name), copies("w:moveTo", name));
            let ([(start, from)], [(_, to)]) = (from.as_slice(), to.as_slice()) else {
                return None;
            };
            let codes =
                |on: &Range<usize>| pieces.pieces[on.clone()].iter().map(|piece| piece.code);
            let is_same = codes(from).eq(codes(to));
            is_same.then(|| Move {
                copies: [from.clone(), to.clone()],
                change: change_hash(attribute(start, "w:author"), attribute(start, "w:date")),
            })
        })
        .collect()
}

/// The comments and bookmarks of a document before a decision.
pub(super) struct MarkersBefore {
    markers: Markers,
    comments: HashMap<String, u32>,
    /// The first comment of the thread of each reply.
    replies: BTreeMap<String, String>,
    comment_parts: Vec<(String, String)>,
    /// The main story, when places in the copies of moves were put into it.
    without_places: Option<XmlElement>,
}

/// Whether the content of a part can hold an old place.
fn has_place(content: &str) -> bool {
    content.contains(PREFIX)
}

/// The name and the id of each bookmark in `element` that is an old place or a
/// copy of one.
fn push_places(element: &XmlElement, found: &mut Vec<(String, String)>) {
    for child in elements(&element.children) {
        if child.name == "w:bookmarkStart" {
            if let Some(name) =
                attribute(child, "w:name").filter(|name| OldPlace::read(name).is_some())
            {
                found.push((
                    name.into(),
                    attribute(child, "w:id").unwrap_or_default().into(),
                ));
            }
        }
        push_places(child, found);
    }
}

/// Takes the old places out of `element` of which the name and id are of one
/// that `is_out`. Returns whether there was any.
pub(super) fn drop_places(element: &mut XmlElement, is_out: &impl Fn(&str, &str) -> bool) -> bool {
    fn drop(
        element: &mut XmlElement,
        is_out: &impl Fn(&str, &str) -> bool,
        open: &mut Vec<String>,
    ) -> bool {
        let mut is_changed = false;
        element.children.retain_mut(|node| {
            let XmlNode::Element(child) = node else {
                return true;
            };
            let id = attribute(child, "w:id").unwrap_or_default();
            if child.name == "w:bookmarkStart" {
                let name = attribute(child, "w:name").unwrap_or_default();
                if OldPlace::read(name).is_some() && is_out(name, id) {
                    open.push(id.into());
                    is_changed = true;
                    return false;
                }
            } else if child.name == "w:bookmarkEnd" {
                if let Some(at) = open.iter().position(|open| open == id) {
                    open.remove(at);
                    return false;
                }
            }
            is_changed |= drop(child, is_out, open);
            true
        });
        is_changed
    }
    drop(element, is_out, &mut Vec::new())
}

fn bookmark_names(element: &XmlElement) -> HashSet<String> {
    fn collect(element: &XmlElement, found: &mut HashSet<String>) {
        for child in elements(&element.children) {
            if child.name == "w:bookmarkStart" {
                found.extend(attribute(child, "w:name").map(str::to_string));
            }
            collect(child, found);
        }
    }
    let mut found = HashSet::new();
    collect(element, &mut found);
    found
}

/// Comments and bookmarks that have an old place, and what the file says of
/// the comments.
pub(crate) struct MovedRanges {
    ranges: Vec<RangeId>,
    hashes: HashMap<String, u32>,
    replies: BTreeMap<String, String>,
    comment_parts: Vec<(String, String)>,
}

impl WordDocument {
    /// The first comment of the thread of each reply.
    pub(super) fn replies(&self) -> BTreeMap<String, String> {
        (self.comments.values())
            .filter(|comment| comment.thread_parent_id.is_some())
            .map(|comment| (comment.id.clone(), self.comment_thread_root(&comment.id)))
            .collect()
    }

    /// The comments of the part `comments` for the old places of an edit.
    pub(super) fn known_comments(
        &self,
        comments: Option<&str>,
        replies: &BTreeMap<String, String>,
    ) -> KnownComments {
        let Some(xml) = comments.and_then(|comments| DocxXmlDocument::parse(comments).ok()) else {
            return KnownComments::default();
        };
        let mut hashes = comments.map(comment_hashes).unwrap_or_default();
        let mut given = HashMap::new();
        let mut used = None;
        for comment in elements(&xml.root().children) {
            let has_paragraph = elements(&comment.children).any(|child| child.name == "w:p");
            let Some(id) = attribute(comment, "w:id").filter(|_| has_paragraph) else {
                continue;
            };
            if paragraph_id(comment).is_none() {
                let used = used.get_or_insert_with(|| self.used_para_ids());
                let paragraph = self.new_para_id(used);
                hashes.insert(id.into(), paragraph_hash(&paragraph));
                given.insert(id.into(), paragraph.clone());
                used.insert(paragraph);
            }
        }
        KnownComments {
            hashes,
            given,
            replies: replies.clone().into_iter().collect(),
            placed: HashSet::new(),
        }
    }

    /// The comments part with the paragraph ids by which the old places name
    /// the comments. `None` when it has these.
    pub(super) fn comments_with_given_ids(
        &self,
        comments: &KnownComments,
    ) -> Result<Option<(String, String)>, String> {
        let given: BTreeMap<&String, &String> = (comments.given.iter())
            .filter(|(id, _)| comments.placed.contains(*id))
            .collect();
        if given.is_empty() {
            return Ok(None);
        }
        let path = self.resolve_existing_comments_part_path()?;
        let content = (self.read_xml_part_content(&path)).ok_or("the comments are missing")?;
        let mut xml = DocxXmlDocument::parse(&content).map_err(|error| error.to_string())?;
        for (id, paragraph) in given {
            // One that went with its text has no place.
            if Self::comment_keyed_paragraph_id(&xml, id).is_none() {
                continue;
            }
            Self::set_comment_para_id(&mut xml, id, paragraph)?;
        }
        let content = xml.to_string().map_err(|error| error.to_string())?;
        Ok(Some((path, content)))
    }

    /// An id for a paragraph that is not among the `used` ones and is not that
    /// of a comment which is gone but for an old place.
    pub(super) fn new_para_id(&self, used: &HashSet<String>) -> String {
        let raw = self.raw_document.as_ref().map(DocxXmlDocument::root);
        let of_places: HashSet<u32> = (raw.map(bookmark_names).unwrap_or_default().iter())
            .filter_map(|name| OldPlace::parse(name))
            .map(|place| place.range)
            .collect();
        let mut used = used.clone();
        loop {
            let id = Self::mint_para_id(&used);
            if !of_places.contains(&paragraph_hash(&id)) {
                return id;
            }
            used.insert(id);
        }
    }

    /// Whether a comment or bookmark is not where it was before an edit that
    /// is not decided yet.
    pub(super) fn has_old_places(&self) -> bool {
        fn is_in(element: &XmlElement) -> bool {
            elements(&element.children).any(|child| {
                (child.name == "w:bookmarkStart"
                    && attribute(child, "w:name").is_some_and(|name| name.starts_with(PREFIX)))
                    || child.name == "w:moveFromRangeStart"
                    || is_in(child)
            })
        }
        let is_in_main = match (&self.raw_document, &self.document_part) {
            (Some(raw), _) => is_in(raw.root()),
            (None, Some(part)) => {
                part.content.contains(PREFIX) || part.content.contains("<w:moveFromRangeStart")
            }
            (None, None) => false,
        };
        is_in_main
            || self.compared_part_paths().iter().any(|path| {
                self.read_xml_part_content(path)
                    .is_some_and(|content| content.contains(PREFIX))
            })
    }

    /// The stories that `holds_marker` says hold one, but for the main one.
    fn parts_with_markers(
        &self,
        holds_marker: impl Fn(&str) -> bool,
    ) -> Result<Vec<(String, DocxXmlDocument)>, String> {
        let mut parts = Vec::new();
        for path in self.compared_part_paths() {
            let Some(content) = self.read_xml_part_content(&path) else {
                continue;
            };
            if holds_marker(&content) {
                let xml = DocxXmlDocument::parse(&content).map_err(|error| error.to_string())?;
                parts.push((path, xml));
            }
        }
        Ok(parts)
    }

    fn markers(&mut self) -> Result<(Markers, Vec<(String, DocxXmlDocument)>), String> {
        let parts = self.parts_with_markers(|content| {
            content.contains("<w:bookmark") || content.contains("<w:comment")
        })?;
        let mut markers = Markers::default();
        markers.read_part(self.current_raw_document()?.root());
        for (_, part) in &parts {
            markers.read_part(part.root());
        }
        Ok((markers, parts))
    }

    /// Gives each comment and bookmark on text that another program moved a
    /// place in the other copy too, as an edit recorded here has.
    /// Returns the story without them.
    fn place_in_moves(&mut self) -> Result<Option<XmlElement>, String> {
        let comments = self.comment_parts();
        let comments = comments
            .iter()
            .find(|(path, _)| path.ends_with("comments.xml"))
            .map(|(_, content)| content.as_str());
        let mut known = KnownComments {
            hashes: comments.map(comment_hashes).unwrap_or_default(),
            ..KnownComments::default()
        };
        let next_bookmark = &mut self.free_bookmark_id();
        let mut story = self.current_raw_document()?.root().clone();
        let mut put_in = Vec::new();
        let mut places = OldPlaces {
            author: None,
            date: None,
            comments: &mut known,
            elsewhere: &HashSet::new(),
            copied_notes: &[],
            // The changes stay as they are.
            first_change: u32::MAX,
            next_change: &mut 0,
            next_bookmark,
        };
        {
            let pieces = [Pieces::of(&story, &[], Whose::Nobody)];
            let moves = moves_in(&story, &pieces[0]);
            if moves.is_empty() {
                return Ok(None);
            }
            let ranges = ranges_of(&pieces);
            let names: Vec<OldPlace> = (ranges.iter())
                .filter_map(|range| match &range.id {
                    RangeId::Bookmark(name) => OldPlace::parse(name),
                    RangeId::Comment(_) => None,
                })
                .collect();
            let words = comments.map(comment_words).unwrap_or_default();
            let matched = Matched::same(&pieces[0].pieces);
            for range in &ranges {
                let is_old =
                    matches!(&range.id, RangeId::Bookmark(name) if OldPlace::parse(name).is_some());
                if is_old || names.iter().any(|name| places.stands_for(name, range)) {
                    continue;
                }
                for change in &moves {
                    let Some(other) = range.in_other_copy(change) else {
                        continue;
                    };
                    // The other copy can have a comment of its own.
                    let says = |range: &Before| match &range.id {
                        RangeId::Comment(id) => words.get(id).copied(),
                        RangeId::Bookmark(_) => None,
                    };
                    let has_own = says(range).is_some()
                        && ranges.iter().any(|copy| {
                            copy.id != range.id && says(copy) == says(range) && copy.is_at(&other)
                        });
                    if has_own {
                        continue;
                    }
                    let spots = matched.spots(&other);
                    for (part, order, node) in places.old_place_of(&other, 0, change.change) {
                        if let Some(spot) = spots[part] {
                            put_in.push((0, spot, order, node));
                        }
                    }
                    break;
                }
            }
            if put_in.is_empty() {
                return Ok(None);
            }
            let put_in = spelled_out(&pieces, put_in);
            drop(pieces);
            places.put_all_in(&mut story, put_in);
        }
        let before = self.current_raw_document()?.root().clone();
        self.rewrite_main(story, Vec::new())?;
        Ok(Some(before))
    }

    /// Puts `story` in place of the main story, and `parts` in the file.
    fn rewrite_main(
        &mut self,
        story: XmlElement,
        parts: Vec<(String, String)>,
    ) -> Result<(), String> {
        let mut story = Some(story);
        let mut rewrite: super::rewrite::XmlRewrite = Box::new(move |xml, document| {
            let root = xml.root().id;
            if let (Some(root), Some(story)) = (xml.element_mut(root), story.take()) {
                *root = story;
            }
            for (path, content) in &parts {
                document.upsert_xml_part_content(path, content.clone());
            }
            Ok(super::rewrite::CaretAfter::Keep)
        });
        self.rewrite_document_xml(&mut rewrite)?;
        Ok(())
    }

    /// What [`Self::settle_old_places`] needs of the document before the
    /// decision; `None` when every range is in its place.
    pub(super) fn markers_before(&mut self) -> Result<Option<MarkersBefore>, String> {
        if !self.has_old_places() {
            return Ok(None);
        }
        let without_places = self.place_in_moves()?;
        let comment_parts = self.comment_parts();
        Ok(Some(MarkersBefore {
            markers: self.markers()?.0,
            comments: comment_parts
                .iter()
                .find(|(path, _)| path.ends_with("comments.xml"))
                .map(|(_, content)| comment_hashes(content))
                .unwrap_or_default(),
            replies: self.replies(),
            comment_parts,
            without_places,
        }))
    }

    /// Puts the document back as [`Self::markers_before`] found it, when
    /// there was nothing to decide.
    pub(super) fn forget_markers(&mut self, before: MarkersBefore) -> Result<(), String> {
        match before.without_places {
            Some(story) => self.rewrite_main(story, Vec::new()),
            None => Ok(()),
        }
    }

    /// Leaves each comment and bookmark that has an old place at that or at
    /// the new one, once the decision `accept` since `before` took the other
    /// or no change is left between them.
    pub(super) fn settle_old_places(
        &mut self,
        before: MarkersBefore,
        accept: bool,
    ) -> Result<(), String> {
        let (after, parts) = self.markers()?;
        let mut settled = Settled::new(&before, &after);
        settled.decide(accept);
        self.write_settled(&settled, parts)
    }

    /// Puts what `settled` says in the file, whose other stories are `parts`.
    fn write_settled(
        &mut self,
        settled: &Settled,
        mut parts: Vec<(String, DocxXmlDocument)>,
    ) -> Result<(), String> {
        let (mut plan, back) = settled.plan();
        if plan.is_empty() {
            return Ok(());
        }
        let lost: HashSet<String> = back
            .into_iter()
            .filter(|id| !self.comments.contains_key(id))
            .collect();
        let mut written = if lost.is_empty() {
            Vec::new()
        } else {
            self.comment_parts_with(&settled.before.comment_parts, &lost)?
        };
        let mut number = 0;
        let mut replace = |_: &XmlElement| {
            number += 1;
            plan.remove(&(number - 1))
        };
        let mut main = self.current_raw_document()?.root().clone();
        replace_markers(&mut main, &mut replace);
        for (path, part) in &mut parts {
            let root = part.root().id;
            if let Some(root) = part.element_mut(root) {
                replace_markers(root, &mut replace);
            }
            part.rebuild_index();
            let content = part.to_string().map_err(|error| error.to_string())?;
            written.push((path.clone(), content));
        }
        self.rewrite_main(main, written)
    }

    /// The snapshot of this document, a whole file that an edit made of
    /// `current`, to put in its place. An old place is of the content it was
    /// made in, so the edit cannot bring one along with a copy.
    pub fn snapshot_to_replace(mut self, current: &Self) -> Result<WordDocumentSnapshot, String> {
        let empty = || "the edited document is empty".to_string();
        let main = self.raw_document.as_ref().ok_or_else(empty)?.root();
        let mut parts = self.parts_with_markers(has_place)?;
        let mut names = Vec::new();
        for root in iter::once(main).chain(parts.iter().map(|(_, part)| part.root())) {
            push_places(root, &mut names);
        }
        if !names.is_empty() {
            let mut main = main.clone();
            let mut known = Vec::new();
            if let Some(raw) = &current.raw_document {
                push_places(raw.root(), &mut known);
            }
            for (_, part) in current.parts_with_markers(has_place)? {
                push_places(part.root(), &mut known);
            }
            let is_brought = |name: &str, id: &str| {
                let is_known = known.iter().any(|(known, _)| known == name);
                let is_twice = names.iter().filter(|(other, _)| other == name).count() > 1;
                !is_known
                    || (is_twice && !known.iter().any(|known| known.0 == name && known.1 == id))
            };
            let mut is_changed = drop_places(&mut main, &is_brought);
            let mut written = Vec::new();
            for (path, part) in &mut parts {
                let root = part.root().id;
                let root = part.element_mut(root).ok_or_else(empty)?;
                if drop_places(root, &is_brought) {
                    part.rebuild_index();
                    let content = part.to_string().map_err(|error| error.to_string())?;
                    written.push((path.clone(), content));
                    is_changed = true;
                }
            }
            if is_changed {
                self.rewrite_main(main, written)?;
            }
        }
        self.snapshot_for_replacement().ok_or_else(empty)
    }

    /// The comments and bookmarks that have an old place, before an edit that
    /// may take out the text they are on now. `None` when there is none.
    pub(crate) fn moved_ranges(&self) -> Option<MovedRanges> {
        let bookmarks = &self.document.as_ref()?.bookmarks;
        let places: HashSet<(Stands, u32)> = bookmarks
            .iter()
            .filter_map(|bookmark| OldPlace::parse(&bookmark.name))
            .map(|place| (place.stands, place.range))
            .collect();
        if places.is_empty() {
            return None;
        }
        let mut hashes = HashMap::new();
        let mut comment_parts = Vec::new();
        if places.iter().any(|(stands, _)| *stands != Stands::Bookmark) {
            comment_parts = self.comment_parts();
            let comments = comment_parts
                .iter()
                .find(|(path, _)| path.ends_with("comments.xml"));
            hashes = comments
                .map(|(_, content)| comment_hashes(content))
                .unwrap_or_default();
        }
        // The model leaves out one whose end came before its start.
        let mut ranges: Vec<RangeId> = bookmark_names(self.raw_document.as_ref()?.root())
            .into_iter()
            .filter(|name| places.contains(&(Stands::Bookmark, stable_hash(&[name]))))
            .map(RangeId::Bookmark)
            .collect();
        let has_place = |hash: &u32| {
            places.contains(&(Stands::Comment, *hash))
                || places.contains(&(Stands::Reference, *hash))
        };
        ranges.extend(
            (hashes.iter())
                .filter(|(id, hash)| has_place(hash) && self.comments.contains_key(*id))
                .map(|(id, _)| RangeId::Comment(id.clone())),
        );
        let replies = self.replies();
        ranges.extend(
            (replies.iter())
                .filter(|(_, answered)| ranges.contains(&RangeId::Comment(answered.to_string())))
                .map(|(reply, _)| RangeId::Comment(reply.clone()))
                .collect::<Vec<_>>(),
        );
        ranges.sort();
        ranges.dedup();
        (!ranges.is_empty()).then_some(MovedRanges {
            ranges,
            hashes,
            replies,
            comment_parts,
        })
    }

    /// The ranges of `before` that are gone with the text they were on.
    pub(crate) fn lost_ranges(&mut self, mut before: MovedRanges) -> Option<MovedRanges> {
        let left = bookmark_names(self.current_raw_document().ok()?.root());
        before.ranges.retain(|range| match range {
            RangeId::Bookmark(name) => !left.contains(name),
            RangeId::Comment(id) => !self.comments.contains_key(id),
        });
        (!before.ranges.is_empty()).then_some(before)
    }

    /// Puts the ranges `lost` back at their old places, whose text is still
    /// there. Whether there is one.
    pub(crate) fn bring_back_ranges(&mut self, lost: &MovedRanges) -> Result<bool, String> {
        let (after, parts) = self.markers()?;
        let (mut markers, _) = self.markers()?;
        let mut free_id = self.free_bookmark_id();
        let is_place = |range: &RangeId| matches!(range, RangeId::Bookmark(name) if OldPlace::parse(name).is_some());
        markers
            .ranges
            .retain(|range, on| is_place(range) && after.holds_something(on));
        for range in &lost.ranges {
            let bookmark = free_id.to_string();
            free_id += 1;
            let new = |name: &str, more: Option<(&str, &str)>| {
                let id = match range {
                    RangeId::Comment(id) => id.as_str(),
                    RangeId::Bookmark(_) => bookmark.as_str(),
                };
                let attributes: Vec<(&str, &str)> =
                    [("w:id", id)].into_iter().chain(more).collect();
                new_element(name, &attributes, Vec::new())
            };
            let elements = match range {
                RangeId::Bookmark(name) => vec![
                    new("w:bookmarkStart", Some(("w:name", name))),
                    new("w:bookmarkEnd", None),
                ],
                RangeId::Comment(_) => {
                    let mark = XmlNode::Element(new("w:commentReference", None));
                    vec![
                        new("w:commentRangeStart", None),
                        new("w:commentRangeEnd", None),
                        new_element("w:r", &[], vec![mark]),
                    ]
                }
            };
            let mut on = [None; 3];
            for (part, element) in elements.into_iter().enumerate() {
                on[part] = Some(markers.elements.len());
                markers.elements.push(element);
                markers.places.push(0);
                markers.behind.push(0);
            }
            markers.ranges.insert(range.clone(), on);
        }
        let before = MarkersBefore {
            markers,
            comments: lost.hashes.clone(),
            replies: lost.replies.clone(),
            comment_parts: lost.comment_parts.clone(),
            without_places: None,
        };
        let mut settled = Settled::new(&before, &after);
        settled.bring_back(&lost.ranges);
        let is_back = !settled.moved.is_empty();
        self.write_settled(&settled, parts)?;
        Ok(is_back)
    }

    /// The comments part and what the file says about the comments in parts
    /// beside it.
    pub(super) fn comment_parts(&self) -> Vec<(String, String)> {
        self.story_part_paths()
            .iter()
            .filter_map(|path| path.strip_suffix("comments.xml"))
            .flat_map(|folder| {
                ["", "Extended", "Ids", "Extensible"]
                    .map(|name| format!("{folder}comments{name}.xml"))
            })
            .filter_map(|path| Some((path.clone(), self.read_xml_part_content(&path)?)))
            .collect()
    }

    /// The comment parts as they are now and with what `before` has on the
    /// comments `lost`.
    fn comment_parts_with(
        &self,
        before: &[(String, String)],
        lost: &HashSet<String>,
    ) -> Result<Vec<(String, String)>, String> {
        let parse = |xml: &str| DocxXmlDocument::parse(xml).map_err(|error| error.to_string());
        // The parts beside name a comment by its paragraph, the last of them
        // by an id that the one before gives that paragraph.
        let mut names: HashSet<String> = HashSet::new();
        let mut parts = Vec::new();
        for (path, content) in before {
            let had = parse(content)?;
            let local = |name: &str| name.rsplit(':').next().unwrap_or_default().to_string();
            let is_lost = |entry: &XmlElement| {
                entry.attributes.iter().any(|attribute| {
                    let name = local(&attribute.name);
                    match name.as_str() {
                        "id" if entry.name == "w:comment" => lost.contains(&attribute.value),
                        "paraId" | "durableId" if entry.name != "w:comment" => {
                            names.contains(&attribute.value)
                        }
                        _ => false,
                    }
                })
            };
            let entries: Vec<XmlElement> = elements(&had.root().children)
                .filter(|entry| is_lost(entry))
                .cloned()
                .collect();
            for entry in &entries {
                names.extend(paragraph_id(entry).map(str::to_string));
                let durable = entry.attributes.iter();
                names.extend(
                    durable
                        .filter(|attribute| local(&attribute.name) == "durableId")
                        .map(|attribute| attribute.value.clone()),
                );
            }
            let mut now = match self.read_xml_part_content(path) {
                Some(content) => parse(&content)?,
                None => {
                    let mut empty = had;
                    let root = empty.root().id;
                    if let Some(root) = empty.element_mut(root) {
                        root.children.clear();
                    }
                    empty
                }
            };
            let root = now.root().id;
            if let Some(root) = now.element_mut(root) {
                let is_there = |entry: &XmlElement| {
                    elements(&root.children).any(|other| other.attributes == entry.attributes)
                };
                let missing: Vec<XmlNode> = entries
                    .into_iter()
                    .filter(|entry| entry.name == "w:comment" || !is_there(entry))
                    .map(XmlNode::Element)
                    .collect();
                root.children.extend(missing);
            }
            now.rebuild_index();
            let content = now.to_string().map_err(|error| error.to_string())?;
            parts.push((path.clone(), content));
        }
        Ok(parts)
    }
}

/// The ranges after a decision and their old places.
struct Settled<'a> {
    before: &'a MarkersBefore,
    after: &'a Markers,
    /// Where each range is now: which part of it each marker is.
    now: HashMap<RangeId, [Option<usize>; 3]>,
    /// The old places by name, without those of only the mark of a comment.
    places: Vec<(OldPlace, String)>,
    /// The ranges that were put somewhere else, and the names of the old
    /// places that are gone.
    moved: HashSet<RangeId>,
    gone: HashSet<RangeId>,
    /// The old places that stay, and the new names of these.
    kept: Vec<(OldPlace, String)>,
    renamed: Vec<(String, OldPlace)>,
}

impl<'a> Settled<'a> {
    fn new(before: &'a MarkersBefore, after: &'a Markers) -> Self {
        let mut names: Vec<&String> = before
            .markers
            .ranges
            .keys()
            .filter_map(|range| match range {
                RangeId::Bookmark(name) => Some(name),
                RangeId::Comment(_) => None,
            })
            .collect();
        names.sort();
        let mut places: Vec<(OldPlace, String)> = names
            .iter()
            .filter_map(|name| Some((OldPlace::parse(name)?, name.to_string())))
            .collect();
        let ranges: HashSet<OldPlace> = places
            .iter()
            .filter(|(place, _)| place.stands == Stands::Comment)
            .map(|(place, _)| place.clone())
            .collect();
        places.retain(|(place, _)| {
            let range = OldPlace {
                stands: Stands::Comment,
                ..place.clone()
            };
            place.stands != Stands::Reference || !ranges.contains(&range)
        });
        // The newest goes first: what is left is where the range was before.
        places.sort_by(|(one, _), (other, _)| other.turn.cmp(&one.turn));
        Self {
            before,
            after,
            now: after.ranges.clone(),
            places,
            moved: HashSet::new(),
            gone: HashSet::new(),
            kept: Vec::new(),
            renamed: Vec::new(),
        }
    }

    /// The range that `place` was the place of.
    fn range(&self, place: &OldPlace) -> Option<RangeId> {
        let mut found: Vec<&RangeId> = self
            .before
            .markers
            .ranges
            .keys()
            .filter(|range| match (range, place.stands) {
                (RangeId::Bookmark(name), Stands::Bookmark) => stable_hash(&[name]) == place.range,
                (RangeId::Comment(id), Stands::Comment | Stands::Reference) => {
                    self.before.comments.get(id) == Some(&place.range)
                }
                _ => false,
            })
            .collect();
        // Two comments can say the same.
        found.sort_by_key(|range| {
            let has_id = |range: &RangeId| {
                matches!(range, RangeId::Comment(id) if id.parse().ok() == place.id)
            };
            !has_id(range)
        });
        found.first().map(|range| (*range).clone())
    }

    fn decide(&mut self, accept: bool) {
        // One that is itself the old place of an old place waits for that.
        while !self.places.is_empty() {
            let names: Vec<u32> = (self.places.iter())
                .map(|(_, name)| stable_hash(&[name]))
                .collect();
            let next = names
                .iter()
                .position(|name| {
                    !self
                        .places
                        .iter()
                        .any(|(place, _)| place.stands == Stands::Bookmark && place.range == *name)
                })
                .unwrap_or(0);
            let (place, name) = self.places.remove(next);
            self.settle(place, name, accept);
        }
        self.take_replies_along();
    }

    /// Puts the ranges `lost` at the newest of their old places.
    fn bring_back(&mut self, lost: &[RangeId]) {
        let (mut places, others) = std::mem::take(&mut self.places)
            .into_iter()
            .partition::<Vec<_>, _>(|(place, _)| {
                self.range(place).is_some_and(|range| lost.contains(&range))
            });
        self.kept = others;
        while !places.is_empty() {
            let (place, name) = places.remove(0);
            let range = self.range(&place);
            if range.is_some_and(|range| self.moved.contains(&range)) {
                self.kept.push((place, name));
            } else {
                self.settle(place, name, true);
            }
        }
        self.take_replies_along();
    }

    /// A reply that was where the comment it answers was, or has lost its
    /// text, goes with that comment.
    fn take_replies_along(&mut self) {
        let before = &self.before.markers;
        let text = |range: &[Option<usize>; 3]| {
            let [start, end] = [START, END].map(|part| Some(before.behind[range[part]?]));
            (start, end)
        };
        for (reply, answered) in &self.before.replies {
            let [reply, answered] = [reply, answered].map(|id| RangeId::Comment(id.clone()));
            let (Some(had), Some(led)) = (before.ranges.get(&reply), before.ranges.get(&answered))
            else {
                continue;
            };
            let Some(place) = self.now.get(&answered).copied() else {
                continue;
            };
            let is_along = text(had) == text(led) || {
                let now = self.now.get(&reply).copied().unwrap_or_default();
                !self.is_whole(&now, had, before.holds_something(had))
            };
            if self.moved.contains(&answered) && is_along {
                self.now.insert(reply.clone(), place);
                self.moved.insert(reply);
            }
        }
    }

    /// Whether what `had` parts has them `now`, and text when it `was_on` any:
    /// one whose text the decision took out is as good as gone.
    fn is_whole(&self, now: &[Option<usize>; 3], had: &[Option<usize>; 3], was_on: bool) -> bool {
        std::iter::zip(now, had).all(|(now, had)| now.is_some() || had.is_none())
            && (!was_on || self.after.holds_something(now))
    }

    /// The places in which the old place `own` was before, which stay, are
    /// those of the range that takes its place.
    fn hand_over(&mut self, own: &str, place: &OldPlace) {
        let hash = stable_hash(&[own]);
        let (older, kept) = std::mem::take(&mut self.kept)
            .into_iter()
            .partition::<Vec<_>, _>(|(older, _)| {
                older.stands == Stands::Bookmark && older.range == hash
            });
        self.kept = kept;
        for (older, name) in older {
            let turn = place.turn + older.turn;
            let change = older.change;
            self.renamed.push((
                name,
                OldPlace {
                    turn,
                    change,
                    ..place.clone()
                },
            ));
        }
    }

    fn settle(&mut self, place: OldPlace, name: String, accept: bool) {
        let own = RangeId::Bookmark(name.clone());
        // The mark of a comment that is not right behind it.
        let apart = OldPlace {
            stands: Stands::Reference,
            ..place.clone()
        };
        let apart_name = apart.name();
        let apart_range = RangeId::Bookmark(apart_name.clone());
        let has_apart = place.stands == Stands::Comment && self.now.contains_key(&apart_range);
        let range = self.range(&place);
        let parts = |places: Option<&[Option<usize>; 3]>, mark: Option<&[Option<usize>; 3]>| {
            let places = places.copied().unwrap_or_default();
            let mark = mark.and_then(|mark| mark[START]);
            match place.stands {
                Stands::Bookmark => places,
                Stands::Comment => [places[START], places[END], mark.or(places[END])],
                Stands::Reference => [None, None, places[START]],
            }
        };
        let had = range
            .as_ref()
            .and_then(|range| self.before.markers.ranges.get(range))
            .copied();
        let old = parts(
            self.now.get(&own),
            has_apart.then(|| self.now.get(&apart_range)).flatten(),
        );
        let before = &self.before.markers;
        let was = parts(before.ranges.get(&own), before.ranges.get(&apart_range));
        let goes_back = match (&range, had) {
            (Some(range), Some(had)) if self.is_whole(&old, &had, before.holds_something(&was)) => {
                let now = self.now.get(range).copied().unwrap_or_default();
                if self.is_whole(&now, &had, before.holds_something(&had)) {
                    // Another program may have decided the edit.
                    if !before.is_undecided(place.change, &had, &was) {
                        false
                    } else if self.after.is_undecided(place.change, &now, &old) {
                        self.kept.push((place, name));
                        return;
                    } else {
                        !accept
                    }
                } else {
                    true
                }
            }
            _ => false,
        };
        self.now.remove(&own);
        self.gone.insert(own);
        if has_apart {
            self.now.remove(&apart_range);
            self.gone.insert(apart_range);
        }
        if let (true, Some(range)) = (goes_back, range) {
            self.now.insert(range.clone(), old);
            self.moved.insert(range);
            self.hand_over(&name, &place);
            if has_apart {
                self.hand_over(&apart_name, &apart);
            }
        }
    }

    /// What is to be in the place of which marker, and the comments that
    /// went back to an old place.
    fn plan(&self) -> (HashMap<usize, Vec<XmlNode>>, Vec<String>) {
        let mut plan: HashMap<usize, Vec<XmlNode>> = HashMap::new();
        for range in self.moved.iter().chain(&self.gone) {
            let markers = self.after.ranges.get(range).into_iter().flatten();
            plan.extend(markers.flatten().map(|marker| (*marker, Vec::new())));
        }
        for (name, renamed) in &self.renamed {
            let markers = self.after.ranges.get(&RangeId::Bookmark(name.clone()));
            if let Some(start) = markers.and_then(|markers| markers[START]) {
                let mut marker = without_ids(self.after.elements[start].clone());
                for attribute in &mut marker.attributes {
                    if attribute.name == "w:name" {
                        attribute.value = renamed.name();
                    }
                }
                plan.insert(start, vec![XmlNode::Element(marker)]);
            }
        }
        let mut back = Vec::new();
        // Those that go to one place always in the same order.
        let moved: BTreeSet<&RangeId> = self.moved.difference(&self.gone).collect();
        for range in moved {
            let (Some(now), Some(had)) =
                (self.now.get(range), self.before.markers.ranges.get(range))
            else {
                continue;
            };
            for (now, had) in std::iter::zip(now, had) {
                let (Some(now), Some(had)) = (now, had) else {
                    continue;
                };
                let marker = &self.before.markers.elements[*had];
                let marker = if marker.name == "w:r" {
                    mark_alone(marker)
                } else {
                    marker.clone()
                };
                let marker = without_ids(marker);
                plan.entry(*now).or_default().push(XmlNode::Element(marker));
            }
            if let RangeId::Comment(id) = range {
                back.push(id.clone());
            }
        }
        (plan, back)
    }
}

/// `element` as a new one of another tree.
fn without_ids(mut element: XmlElement) -> XmlElement {
    element.id = XmlNodeId::new(0);
    for node in &mut element.children {
        if let XmlNode::Element(child) = node {
            *child = without_ids(child.clone());
        }
    }
    element
}
