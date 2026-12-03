#[path = "support/package_integrity.rs"]
mod package_integrity;
// Section, header/footer and note edits checked at every persistence boundary:
// each step is saved, the package graph and an independent reading of the
// WordprocessingML are checked, and the document is reopened before the next
// step. With DOCX_SCHEMA_CORPUS set, every saved state is also handed to
// tools/docx-validator.
use futures::executor::block_on;
use jade_docx_document_core::commands::{CommandContext, CommandExecutor};
use jade_docx_document_core::headless_api::apply_headless_commands_with_executor_to_document;
use jade_docx_document_core::selection::{SelectionRange, TextPosition};
use jade_docx_document_core::word_document::{ParagraphStory, WordDocument};
use jade_docx_document_core::Options;
use jade_docx_headless_api::{
    HeadlessPageNumbering, HeadlessSectionBreakType, HeadlessSectionColumns,
    HeadlessSectionLayoutPatch, HeadlessSectionScope,
};
use jade_docx_headless_editor::{HeadlessCommand, HeadlessDeleteDirection, HeadlessEditRequest};
use proptest::prelude::*;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::{Cursor, Read};

const W: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
const R: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
const REL: &str = "http://schemas.openxmlformats.org/package/2006/relationships";
const CT: &str = "http://schemas.openxmlformats.org/package/2006/content-types";

const SEEDS: &[&[u8]] = &[
    include_bytes!("../../../public/fixtures/header.docx"),
    include_bytes!("../../../public/fixtures/header-footer-sections.docx"),
];

const ROLES: [&str; 2] = ["header", "footer"];
const VARIANTS: [&str; 3] = ["default", "first", "even"];

/// Text of the story each `(role, variant)` shows; empty for none, which
/// Word displays the same as an empty story.
type Shown = BTreeMap<(&'static str, &'static str), String>;

fn parts(bytes: &[u8]) -> HashMap<String, String> {
    let mut zip = zip::ZipArchive::new(Cursor::new(bytes)).expect("valid ZIP");
    let mut parts = HashMap::new();
    for index in 0..zip.len() {
        let mut file = zip.by_index(index).unwrap();
        let name = file.name().expect("entry name").into_owned();
        if name.ends_with(".xml") || name.ends_with(".rels") {
            let mut text = String::new();
            file.read_to_string(&mut text).expect("UTF-8 XML");
            parts.insert(name, text);
        }
    }
    parts
}

/// The text a reader shows for one text-bearing element, or `None`.
fn node_text<'a>(node: roxmltree::Node<'a, 'a>) -> Option<&'a str> {
    if node.has_tag_name((W, "t")) {
        Some(node.text().unwrap_or(""))
    } else if node.has_tag_name((W, "tab"))
        && node.parent().is_some_and(|p| p.has_tag_name((W, "r")))
    {
        Some("\t")
    } else if node.has_tag_name((W, "softHyphen")) {
        Some("\u{ad}")
    } else if node.has_tag_name((W, "noBreakHyphen")) {
        Some("\u{2011}")
    } else if node.has_tag_name((W, "br")) {
        Some(if node.attribute((W, "type")) == Some("page") {
            "\u{c}"
        } else {
            "\n"
        })
    } else {
        None
    }
}

fn story_text(root: roxmltree::Node) -> String {
    root.descendants()
        .filter(|n| n.has_tag_name((W, "p")))
        .map(|p| p.descendants().filter_map(node_text).collect::<String>())
        .collect::<Vec<_>>()
        .join("\n")
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
enum NoteKind {
    Foot,
    End,
}

#[derive(Debug, Clone, PartialEq)]
struct Section {
    /// Index of the section's last top-level paragraph.
    last: usize,
    /// `w:sectPr` without references, `w:type`, `w:titlePg`, `w:pgNumType` and rsids.
    layout: String,
    start: String,
    title_pg: bool,
    pg_num_type: Option<String>,
    page: (i64, i64, bool),
    margins: [i64; 4],
    /// Text of the story each `(role, variant)` shows, after link-to-previous.
    shown: Shown,
}

#[derive(Debug, Clone, PartialEq)]
struct NoteRef {
    kind: NoteKind,
    id: String,
    text: String,
    paragraph: usize,
    offset: usize,
}

#[derive(Debug, Clone, PartialEq)]
struct Snapshot {
    paragraphs: Vec<String>,
    sections: Vec<Section>,
    /// Every reference in document order, with its note's text.
    notes: Vec<NoteRef>,
}

impl Snapshot {
    fn ends(&self) -> Vec<usize> {
        self.sections.iter().map(|s| s.last).collect()
    }
    fn note_texts(&self) -> Vec<(NoteKind, String)> {
        self.notes
            .iter()
            .map(|n| (n.kind, n.text.clone()))
            .collect()
    }
    fn section_of(&self, paragraph: usize) -> usize {
        self.sections
            .iter()
            .position(|s| paragraph <= s.last)
            .unwrap()
    }
}

fn signature(node: roxmltree::Node) -> String {
    let mut out = String::new();
    for child in node.children().filter(|c| c.is_element()) {
        let name = child.tag_name().name();
        if matches!(
            name,
            "headerReference" | "footerReference" | "type" | "titlePg" | "pgNumType"
        ) {
            continue;
        }
        out.push_str(name);
        let mut attributes: Vec<_> = child
            .attributes()
            // rsids, and `orient="portrait"`, the default, change nothing.
            .filter(|a| {
                !(a.name().starts_with("rsid") || (a.name() == "orient" && a.value() == "portrait"))
            })
            .map(|a| format!("{}={}", a.name(), a.value()))
            .collect();
        attributes.sort();
        out.push_str(&format!("[{}]", attributes.join(",")));
        let inner = signature(child);
        if !inner.is_empty() {
            out.push_str(&format!("({inner})"));
        }
        out.push(';');
    }
    out
}

fn twips(node: Option<roxmltree::Node>, attribute: &str) -> i64 {
    node.and_then(|n| n.attribute((W, attribute)))
        .and_then(|v| v.parse::<f64>().ok())
        .map_or(0, |v| v as i64)
}

/// Opens a saved package the way Word would and checks the section, story
/// and note structure, panicking on any violation.
fn inspect(bytes: &[u8]) -> Snapshot {
    package_integrity::assert_valid_package(bytes);
    let parts = parts(bytes);
    let document = roxmltree::Document::parse(&parts["word/document.xml"]).unwrap();
    let rels = roxmltree::Document::parse(&parts["word/_rels/document.xml.rels"]).unwrap();
    let rel_targets: HashMap<&str, (&str, String)> = rels
        .descendants()
        .filter(|n| n.has_tag_name((REL, "Relationship")))
        .map(|n| {
            let target = n.attribute("Target").unwrap();
            let path = target
                .strip_prefix('/')
                .map(str::to_string)
                .unwrap_or_else(|| format!("word/{target}"));
            (
                n.attribute("Id").unwrap(),
                (n.attribute("Type").unwrap(), path),
            )
        })
        .collect();
    let types = roxmltree::Document::parse(&parts["[Content_Types].xml"]).unwrap();
    let overrides: HashMap<String, &str> = types
        .descendants()
        .filter(|n| n.has_tag_name((CT, "Override")))
        .map(|n| {
            (
                n.attribute("PartName")
                    .unwrap()
                    .trim_start_matches('/')
                    .to_string(),
                n.attribute("ContentType").unwrap(),
            )
        })
        .collect();

    let body = document
        .descendants()
        .find(|n| n.has_tag_name((W, "body")))
        .expect("w:body");
    let children: Vec<_> = body.children().filter(|n| n.is_element()).collect();
    assert_eq!(
        children
            .iter()
            .filter(|n| n.has_tag_name((W, "sectPr")))
            .count(),
        1,
        "exactly one body-level sectPr"
    );
    assert!(
        children.last().unwrap().has_tag_name((W, "sectPr")),
        "body-level sectPr must be the body's last child"
    );
    for sect_pr in document
        .descendants()
        .filter(|n| n.has_tag_name((W, "sectPr")))
    {
        let parent = sect_pr.parent().unwrap();
        let placed = parent == body
            || (parent.has_tag_name((W, "pPr"))
                && parent
                    .parent()
                    .is_some_and(|p| p.has_tag_name((W, "p")) && p.parent() == Some(body)));
        assert!(placed, "sectPr outside a top-level paragraph mark");
    }

    let story = |reference: roxmltree::Node, role: &str| -> String {
        let id = reference
            .attribute((R, "id"))
            .expect("story reference r:id");
        let (kind, path) = rel_targets
            .get(id)
            .unwrap_or_else(|| panic!("{role} reference {id} has no relationship"));
        assert!(
            kind.ends_with(&format!("/{role}")),
            "{role} reference {id} resolves to a {kind} relationship"
        );
        assert_eq!(
            overrides.get(path).copied(),
            Some(format!(
                "application/vnd.openxmlformats-officedocument.wordprocessingml.{role}+xml"
            ))
            .as_deref(),
            "{path} content type"
        );
        let part = roxmltree::Document::parse(&parts[path]).unwrap();
        let root = if role == "header" { "hdr" } else { "ftr" };
        assert!(part.root_element().has_tag_name((W, root)), "{path} root");
        story_text(part.root_element())
    };

    let mut paragraphs: Vec<String> = Vec::new();
    let mut sections: Vec<Section> = Vec::new();
    let mut refs = Vec::new();
    let close = |sect_pr: roxmltree::Node, last: usize, sections: &mut Vec<Section>| {
        let mut shown = BTreeMap::new();
        for role in ROLES {
            for variant in VARIANTS {
                let element = format!("{role}Reference");
                let own: Vec<_> = sect_pr
                    .children()
                    .filter(|n| n.has_tag_name((W, element.as_str())))
                    .filter(|n| n.attribute((W, "type")).unwrap_or("default") == variant)
                    .collect();
                assert!(
                    own.len() <= 1,
                    "more than one {variant} {role} in a section"
                );
                let text = match own.first() {
                    Some(reference) => story(*reference, role),
                    None => sections
                        .last()
                        .map(|previous| previous.shown[&(role, variant)].clone())
                        .unwrap_or_default(),
                };
                shown.insert((role, variant), text);
            }
        }
        let child = |name: &str| sect_pr.children().find(|n| n.has_tag_name((W, name)));
        let pg_sz = child("pgSz");
        let pg_mar = child("pgMar");
        sections.push(Section {
            last,
            layout: signature(sect_pr),
            start: child("type")
                .and_then(|n| n.attribute((W, "val")))
                .unwrap_or("nextPage")
                .to_string(),
            title_pg: child("titlePg")
                .is_some_and(|n| !matches!(n.attribute((W, "val")), Some("0" | "false" | "off"))),
            pg_num_type: child("pgNumType").map(|n| {
                let mut a: Vec<_> = n
                    .attributes()
                    .map(|a| format!("{}={}", a.name(), a.value()))
                    .collect();
                a.sort();
                a.join(",")
            }),
            page: (
                twips(pg_sz, "w"),
                twips(pg_sz, "h"),
                pg_sz.and_then(|n| n.attribute((W, "orient"))) == Some("landscape"),
            ),
            margins: ["top", "right", "bottom", "left"].map(|edge| twips(pg_mar, edge)),
            shown,
        });
    };
    for child in &children {
        if child.has_tag_name((W, "sectPr")) {
            assert!(!paragraphs.is_empty(), "final section has no paragraph");
            close(*child, paragraphs.len() - 1, &mut sections);
        } else {
            assert!(
                child.has_tag_name((W, "p")),
                "unexpected body child {:?}",
                child.tag_name()
            );
            let index = paragraphs.len();
            let mut text = String::new();
            for node in child.descendants() {
                if let Some(t) = node_text(node) {
                    text.push_str(t);
                } else if node.has_tag_name((W, "footnoteReference"))
                    || node.has_tag_name((W, "endnoteReference"))
                {
                    let kind = if node.has_tag_name((W, "footnoteReference")) {
                        NoteKind::Foot
                    } else {
                        NoteKind::End
                    };
                    let id = node.attribute((W, "id")).unwrap().to_string();
                    refs.push((kind, id, index, text.len()));
                }
            }
            paragraphs.push(text);
            if let Some(sect_pr) = child
                .children()
                .find(|n| n.has_tag_name((W, "pPr")))
                .and_then(|p| p.children().find(|n| n.has_tag_name((W, "sectPr"))))
            {
                close(sect_pr, index, &mut sections);
            }
        }
    }
    assert!(
        sections.len() < 2 || sections[sections.len() - 2].last < paragraphs.len() - 1,
        "the final paragraph holds a section mark, leaving the last section empty"
    );

    // Notes: every reference has exactly one substantive note and vice versa.
    let mut note_text = HashMap::new();
    for (kind, part, element) in [
        (NoteKind::Foot, "word/footnotes.xml", "footnote"),
        (NoteKind::End, "word/endnotes.xml", "endnote"),
    ] {
        let Some(xml) = parts.get(part) else { continue };
        let notes = roxmltree::Document::parse(xml).unwrap();
        for note in notes
            .root_element()
            .children()
            .filter(|n| n.has_tag_name((W, element)))
        {
            if note.attribute((W, "type")).is_some_and(|t| t != "normal") {
                continue;
            }
            let id = note.attribute((W, "id")).unwrap().to_string();
            let text = story_text(note);
            let text = text.strip_prefix(' ').unwrap_or(&text).to_string();
            assert!(
                note_text.insert((kind, id.clone()), text).is_none(),
                "duplicate {element} id {id}"
            );
        }
    }
    let mut seen = HashSet::new();
    let notes: Vec<_> = refs
        .into_iter()
        .map(|(kind, id, paragraph, offset)| {
            assert!(
                seen.insert((kind, id.clone())),
                "{kind:?} {id} referenced twice"
            );
            let text = note_text
                .get(&(kind, id.clone()))
                .unwrap_or_else(|| panic!("{kind:?} reference {id} has no note"))
                .clone();
            NoteRef {
                kind,
                id,
                text,
                paragraph,
                offset,
            }
        })
        .collect();
    let orphans: Vec<_> = note_text
        .keys()
        .filter(|key| !seen.contains(*key))
        .collect();
    assert!(orphans.is_empty(), "notes without a reference: {orphans:?}");

    // Reopen: the editor must read the same body, sections and numbering.
    let doc = block_on(WordDocument::load(bytes, &Options::default())).expect("reopen DOCX");
    let reader: Vec<String> = (0..paragraphs.len())
        .map(|index| {
            let surface = doc
                .paragraph_story_surface(&ParagraphStory::Body { index })
                .expect("body paragraph surface");
            doc.paragraph(surface)
                .unwrap()
                .runs
                .iter()
                .map(|r| r.text.as_str())
                .collect()
        })
        .collect();
    assert_eq!(
        reader, paragraphs,
        "independent XML text must match reader text"
    );
    assert_eq!(doc.section_count(), sections.len(), "reader section count");
    for (kind, mut positions) in [
        (NoteKind::Foot, doc.footnote_reference_positions()),
        (NoteKind::End, doc.endnote_reference_positions()),
    ] {
        let expected: Vec<_> = notes
            .iter()
            .filter(|n| n.kind == kind)
            .map(|n| n.id.clone())
            .collect();
        positions.sort_by_key(|p| (p.paragraph, p.offset));
        assert_eq!(
            positions
                .iter()
                .map(|p| p.note_id.clone())
                .collect::<Vec<_>>(),
            expected,
            "{kind:?} reference order after reopen"
        );
        for (number, position) in positions.iter().enumerate() {
            let surface = doc
                .paragraph_story_surface(&ParagraphStory::Body {
                    index: position.paragraph,
                })
                .unwrap();
            let rendered = doc.rendered_paragraph_text(surface);
            let marker = &rendered[position.offset..position.offset + position.length];
            assert_eq!(
                marker,
                note_marker(kind, number + 1),
                "{kind:?} {} must be numbered {} in document order",
                position.note_id,
                number + 1
            );
        }
    }
    Snapshot {
        paragraphs,
        sections,
        notes,
    }
}

/// Word's default number formats: arabic footnotes, lower-roman endnotes.
fn note_marker(kind: NoteKind, number: usize) -> String {
    match kind {
        NoteKind::Foot => number.to_string(),
        NoteKind::End => {
            let mut n = number;
            let mut out = String::new();
            for (value, digits) in [
                (1000, "m"),
                (900, "cm"),
                (500, "d"),
                (400, "cd"),
                (100, "c"),
                (90, "xc"),
                (50, "l"),
                (40, "xl"),
                (10, "x"),
                (9, "ix"),
                (5, "v"),
                (4, "iv"),
                (1, "i"),
            ] {
                while n >= value {
                    out.push_str(digits);
                    n -= value;
                }
            }
            out
        }
    }
}

// ---------------------------------------------------------------------------
// Edits

#[derive(Debug, Clone)]
enum Op {
    Insert(usize, usize, String),
    Split(usize, usize),
    Replace(usize, usize, usize, usize, String),
    /// 0..4 are Insert > Breaks' four section breaks; 4 is a break turned
    /// into a column break through ページ設定 (`w:type="nextColumn"`).
    Break(usize, usize, u8),
    /// Removes a section mark: Delete at the end of the section's last
    /// paragraph, Backspace at the next one's start, or a range deletion.
    DeleteMark(usize, u8),
    Link(usize, usize, usize, bool),
    /// Unlinks a later section's default header or footer, edits it, and
    /// optionally links it again.
    UnlinkEdit(usize, usize, String, bool),
    Variants(usize, bool, bool),
    Layout(usize, u8),
    Page(usize, u8),
    Note(usize, usize, String, bool),
    UpdateNote(usize, String),
    DeleteNote(usize),
    ConvertNote(usize),
}

fn text() -> impl Strategy<Value = String> {
    prop::collection::vec(
        prop_oneof![
            Just('a'),
            Just(' '),
            Just('&'),
            Just('<'),
            Just('日'),
            Just('😀'),
            Just('\t'),
            Just('\n'),
            Just('\u{ad}'),
        ],
        0..6,
    )
    .prop_map(|chars| chars.into_iter().collect())
}

fn label() -> impl Strategy<Value = String> {
    prop::collection::vec(
        prop_oneof![Just('a'), Just('Z'), Just('&'), Just('<'), Just('日')],
        1..6,
    )
    .prop_map(|chars| chars.into_iter().collect())
}

fn op() -> impl Strategy<Value = Op> {
    let n = any::<usize>;
    prop_oneof![
        3 => (n(), n(), text()).prop_map(|(p, o, t)| Op::Insert(p, o, t)),
        2 => (n(), n()).prop_map(|(p, o)| Op::Split(p, o)),
        2 => (n(), n(), n(), n(), text()).prop_map(|(p, o, q, e, t)| Op::Replace(p, o, q, e, t)),
        4 => (n(), n(), 0u8..5).prop_map(|(p, o, k)| Op::Break(p, o, k)),
        2 => (n(), 0u8..3).prop_map(|(s, k)| Op::DeleteMark(s, k)),
        2 => (n(), 0usize..2, 0usize..3, any::<bool>()).prop_map(|(s, r, v, l)| Op::Link(s, r, v, l)),
        2 => (n(), 0usize..2, label(), any::<bool>()).prop_map(|(s, r, t, l)| Op::UnlinkEdit(s, r, t, l)),
        1 => (n(), any::<bool>(), any::<bool>()).prop_map(|(s, f, e)| Op::Variants(s, f, e)),
        2 => (n(), 0u8..6).prop_map(|(s, k)| Op::Layout(s, k)),
        2 => (n(), 0u8..5).prop_map(|(s, k)| Op::Page(s, k)),
        3 => (n(), n(), label(), any::<bool>()).prop_map(|(p, o, t, e)| Op::Note(p, o, t, e)),
        1 => (n(), label()).prop_map(|(i, t)| Op::UpdateNote(i, t)),
        1 => n().prop_map(Op::DeleteNote),
        1 => n().prop_map(Op::ConvertNote),
    ]
}

fn boundary(text: &str, o: usize) -> usize {
    let boundaries: Vec<_> = text
        .char_indices()
        .map(|(i, _)| i)
        .chain(std::iter::once(text.len()))
        .collect();
    boundaries[o % boundaries.len()]
}

fn normalized(text: &str) -> String {
    text.replace("\r\n", "\n").replace('\r', "\n")
}

fn break_type(kind: u8) -> HeadlessSectionBreakType {
    match kind {
        1 => HeadlessSectionBreakType::Continuous,
        2 => HeadlessSectionBreakType::EvenPage,
        3 => HeadlessSectionBreakType::OddPage,
        _ => HeadlessSectionBreakType::NextPage,
    }
}

fn start_name(kind: u8) -> &'static str {
    [
        "nextPage",
        "continuous",
        "evenPage",
        "oddPage",
        "nextColumn",
    ][kind as usize]
}

/// One edit session: a document reopened from the last save, its history
/// and its caret.
struct Session {
    doc: WordDocument,
    executor: CommandExecutor,
    selection: Option<SelectionRange>,
}

impl Session {
    fn open(bytes: &[u8]) -> Self {
        Self {
            doc: block_on(WordDocument::load(bytes, &Options::default())).unwrap(),
            executor: CommandExecutor::default(),
            selection: None,
        }
    }

    fn surface(&self, body: usize) -> usize {
        self.doc
            .paragraph_story_surface(&ParagraphStory::Body { index: body })
            .expect("body paragraph surface")
    }

    /// Commands take rendered offsets, where each note reference shows its
    /// number; the model works in reader text, where references are empty.
    fn at(&self, body: usize, offset: usize) -> (usize, usize) {
        let surface = self.surface(body);
        let rendered = self
            .doc
            .model_to_rendered_text_position(TextPosition::new(surface, offset));
        (surface, rendered.offset)
    }

    fn caret_in(&self, body: usize) -> Option<SelectionRange> {
        Some(SelectionRange::collapsed(TextPosition::new(
            self.surface(body),
            0,
        )))
    }

    fn run(&mut self, command: HeadlessCommand) -> Result<(), String> {
        apply_headless_commands_with_executor_to_document(
            &mut self.doc,
            &mut self.executor,
            self.selection,
            &HeadlessEditRequest {
                commands: vec![command.clone()],
            },
        )
        .map(|selection| self.selection = selection)
        .map_err(|err| format!("{command:?}: {err}"))
    }

    fn save(&self) -> Vec<u8> {
        self.doc.export_docx().expect("export")
    }

    fn undo(&mut self) -> bool {
        self.executor
            .undo(&mut CommandContext::new(&mut self.doc, &mut self.selection))
            .unwrap()
    }

    fn redo(&mut self) -> bool {
        self.executor
            .redo(&mut CommandContext::new(&mut self.doc, &mut self.selection))
            .unwrap()
    }
}

fn shown_of(sections: &[Section]) -> Vec<Shown> {
    sections.iter().map(|s| s.shown.clone()).collect()
}

fn layouts(sections: &[Section]) -> Vec<(String, String)> {
    sections
        .iter()
        .map(|s| (s.layout.clone(), s.start.clone()))
        .collect()
}

/// What an edit must leave true, given the state before it.
enum Expect {
    /// The body text and section marks the edit produces, each section's
    /// layout, and (when predictable) what each section's stories show.
    Body {
        paragraphs: Vec<String>,
        ends: Vec<usize>,
        layouts: Vec<(String, String)>,
        shown: Option<Vec<Shown>>,
        notes: NotesExpect,
    },
    /// Only `section`'s properties may change.
    Layout { section: usize },
    /// Note edits: body and sections unchanged, notes as given.
    Notes(Vec<(NoteKind, String)>),
    /// Checked while applying.
    Checked,
}

enum NotesExpect {
    Same,
    /// A body range deletion: references strictly inside are gone, strictly
    /// outside kept, ones on the boundary may go either way.
    Deleted((usize, usize), (usize, usize)),
}

fn replace_expectation(
    before: &Snapshot,
    (p, o): (usize, usize),
    (q, e): (usize, usize),
    text: &str,
) -> Expect {
    let model = &before.paragraphs;
    let mut paragraphs = model.clone();
    paragraphs.splice(
        p..=q,
        [format!(
            "{}{}{}",
            &model[p][..o],
            normalized(text),
            &model[q][e..]
        )],
    );
    // A section mark inside the range goes; the merged text takes the
    // properties of the section the range ends in.
    let removed = |end: usize| p <= end && end < q;
    let ends = before
        .ends()
        .into_iter()
        .filter(|&end| !removed(end))
        .map(|end| if end >= q { end - (q - p) } else { end })
        .collect();
    let kept: Vec<_> = before
        .sections
        .iter()
        .filter(|s| !removed(s.last))
        .cloned()
        .collect();
    let merged = kept.len() != before.sections.len();
    Expect::Body {
        paragraphs,
        ends,
        layouts: layouts(&kept),
        shown: (!merged).then(|| shown_of(&kept)),
        notes: NotesExpect::Deleted((p, o), (q, e)),
    }
}

fn check_link(
    before: &Snapshot,
    after: &Snapshot,
    section: usize,
    key: (&'static str, &'static str),
    linked: bool,
) {
    assert_eq!(after.paragraphs, before.paragraphs);
    assert_eq!(layouts(&after.sections), layouts(&before.sections));
    for earlier in 0..section {
        assert_eq!(
            after.sections[earlier].shown, before.sections[earlier].shown,
            "linking section {section} changed section {earlier}"
        );
    }
    if linked {
        assert_eq!(
            after.sections[section].shown[&key],
            after.sections[section - 1].shown[&key],
            "relinked section {section} must show section {}'s {key:?}",
            section - 1
        );
    } else {
        assert_eq!(
            shown_of(&after.sections),
            shown_of(&before.sections),
            "unlinking section {section}'s {key:?} must keep what every section shows"
        );
    }
}

impl Session {
    fn replace(
        &mut self,
        before: &Snapshot,
        start: (usize, usize),
        end: (usize, usize),
        text: String,
    ) -> Result<Option<Expect>, String> {
        let expect = replace_expectation(before, start, end, &text);
        let ((start_paragraph, start_offset), (end_paragraph, end_offset)) = if start.0 == end.0 {
            let surface = self.surface(start.0);
            let (from, to) = self
                .doc
                .model_text_range_to_rendered(surface, start.1, end.1);
            ((surface, from), (surface, to))
        } else {
            (self.at(start.0, start.1), self.at(end.0, end.1))
        };
        self.run(HeadlessCommand::ReplaceRange {
            start_paragraph,
            start_offset,
            end_paragraph,
            end_offset,
            text,
        })?;
        Ok(Some(expect))
    }

    /// Applies `op`, checking any intermediate state it saves itself.
    /// Returns what the final state must satisfy, or `None` when the op does
    /// not apply to this document.
    fn apply(&mut self, before: &Snapshot, op: &Op) -> Result<Option<Expect>, String> {
        let model = &before.paragraphs;
        let ends = before.ends();
        let position = |p: usize, o: usize| {
            let p = p % model.len();
            (p, boundary(&model[p], o))
        };
        let sections = before.sections.len();
        match op.clone() {
            Op::Insert(p, o, text) => {
                let (p, o) = position(p, o);
                let mut paragraphs = model.clone();
                paragraphs[p] =
                    format!("{}{}{}", &model[p][..o], normalized(&text), &model[p][o..]);
                let (paragraph, offset) = self.at(p, o);
                self.run(HeadlessCommand::InsertText {
                    paragraph,
                    offset,
                    text,
                })?;
                Ok(Some(Expect::Body {
                    paragraphs,
                    ends,
                    layouts: layouts(&before.sections),
                    shown: Some(shown_of(&before.sections)),
                    notes: NotesExpect::Same,
                }))
            }
            Op::Split(p, o) | Op::Break(p, o, _) => {
                let (p, o) = position(p, o);
                let mut paragraphs = model.clone();
                paragraphs.splice(
                    p..=p,
                    [model[p][..o].to_string(), model[p][o..].to_string()],
                );
                let mut new_ends: Vec<_> = ends
                    .iter()
                    .map(|&e| if e >= p { e + 1 } else { e })
                    .collect();
                let mut new_layouts = layouts(&before.sections);
                let mut shown = shown_of(&before.sections);
                if let Op::Break(_, _, kind) = *op {
                    // The text before the caret becomes a section of its own
                    // with the split section's properties; the requested
                    // break type starts the text after it.
                    let section = before.section_of(p);
                    new_ends.insert(section, p);
                    new_layouts.insert(section, new_layouts[section].clone());
                    new_layouts[section + 1].1 = start_name(kind).to_string();
                    shown.insert(section, shown[section].clone());
                    let (paragraph, offset) = self.at(p, o);
                    self.run(HeadlessCommand::InsertSectionBreak {
                        paragraph,
                        offset,
                        break_type: break_type(kind),
                    })?;
                    if kind == 4 {
                        self.run(HeadlessCommand::SetSectionLayout {
                            scope: HeadlessSectionScope::Index { index: section + 1 },
                            patch: Box::new(HeadlessSectionLayoutPatch {
                                start: Some("nextColumn".into()),
                                ..Default::default()
                            }),
                        })?;
                    }
                } else {
                    let (paragraph, offset) = self.at(p, o);
                    self.run(HeadlessCommand::InsertParagraphBreak {
                        paragraph,
                        offset,
                        count: 1,
                    })?;
                }
                Ok(Some(Expect::Body {
                    paragraphs,
                    ends: new_ends,
                    layouts: new_layouts,
                    shown: Some(shown),
                    notes: NotesExpect::Same,
                }))
            }
            Op::Replace(p, o, q, e, text) => {
                let a = position(p, o);
                let b = position(q, e);
                let (start, end) = if a <= b { (a, b) } else { (b, a) };
                self.replace(before, start, end, text)
            }
            Op::DeleteMark(s, kind) => {
                // Without a section mark to remove, join two paragraphs.
                if sections < 2 && model.len() < 2 {
                    return Ok(None);
                }
                let p = if sections < 2 {
                    s % (model.len() - 1)
                } else {
                    ends[s % (sections - 1)]
                };
                let end = model[p].len();
                let expect = replace_expectation(before, (p, end), (p + 1, 0), "");
                match kind {
                    0 => self.run(HeadlessCommand::DeleteText {
                        paragraph: self.surface(p),
                        offset: self.doc.rendered_paragraph_len(self.surface(p)),
                        direction: HeadlessDeleteDirection::Forward,
                        count: 1,
                    })?,
                    1 => self.run(HeadlessCommand::DeleteText {
                        paragraph: self.surface(p + 1),
                        offset: 0,
                        direction: HeadlessDeleteDirection::Backward,
                        count: 1,
                    })?,
                    _ => return self.replace(before, (p, end), (p + 1, 0), String::new()),
                }
                Ok(Some(expect))
            }
            Op::Link(s, role, variant, linked) => {
                let section = s % sections;
                let result = self.run(HeadlessCommand::SetHeaderFooterLink {
                    section,
                    role: ROLES[role].into(),
                    variant: VARIANTS[variant].into(),
                    linked,
                });
                if section == 0 && linked {
                    assert!(
                        result.is_err(),
                        "the first section cannot link to a previous one"
                    );
                    return Ok(None);
                }
                result?;
                let after = inspect(&self.save());
                check_link(
                    before,
                    &after,
                    section,
                    (ROLES[role], VARIANTS[variant]),
                    linked,
                );
                Ok(Some(Expect::Checked))
            }
            Op::UnlinkEdit(s, role, text, relink) => {
                if sections < 2 {
                    return Ok(None);
                }
                let section = 1 + s % (sections - 1);
                let key = (ROLES[role], "default");
                self.run(HeadlessCommand::SetHeaderFooterLink {
                    section,
                    role: key.0.into(),
                    variant: key.1.into(),
                    linked: false,
                })?;
                let unlinked = inspect(&self.save());
                check_link(before, &unlinked, section, key, false);
                let previous = self.doc.hf_edit_section.replace(section);
                let result = self.run(if role == 0 {
                    HeadlessCommand::SetHeaderParagraphText {
                        paragraph: 0,
                        text: text.clone(),
                    }
                } else {
                    HeadlessCommand::SetFooterParagraphText {
                        paragraph: 0,
                        text: text.clone(),
                    }
                });
                self.doc.hf_edit_section = previous;
                result?;
                let edited = inspect(&self.save());
                assert_eq!(
                    edited.sections[section].shown[&key].split('\n').next(),
                    Some(text.as_str()),
                    "section {section}'s {} shows the edit",
                    key.0
                );
                for earlier in 0..section {
                    assert_eq!(
                        edited.sections[earlier].shown[&key], before.sections[earlier].shown[&key],
                        "editing unlinked section {section}'s {} changed section {earlier}'s",
                        key.0
                    );
                }
                if relink {
                    self.run(HeadlessCommand::SetHeaderFooterLink {
                        section,
                        role: key.0.into(),
                        variant: key.1.into(),
                        linked: true,
                    })?;
                    let relinked = inspect(&self.save());
                    check_link(&edited, &relinked, section, key, true);
                }
                Ok(Some(Expect::Checked))
            }
            Op::Variants(s, first, odd_even) => {
                let section = s % sections;
                self.run(HeadlessCommand::SetHeaderFooterVariants {
                    different_first_page: first,
                    different_odd_even_pages: odd_even,
                    section: Some(section),
                })?;
                let after = inspect(&self.save());
                assert_eq!(
                    after.sections[section].title_pg, first,
                    "titlePg of section {section}"
                );
                assert_eq!(after.paragraphs, before.paragraphs);
                assert_eq!(layouts(&after.sections), layouts(&before.sections));
                Ok(Some(Expect::Checked))
            }
            Op::Layout(s, kind) => {
                let section = s % sections;
                let patch = match kind {
                    0 => HeadlessSectionLayoutPatch {
                        landscape: Some(!before.sections[section].page.2),
                        ..Default::default()
                    },
                    1 => HeadlessSectionLayoutPatch {
                        margin_top: Some(50.0),
                        margin_left: Some(60.0),
                        gutter: Some(10.0),
                        ..Default::default()
                    },
                    2 => HeadlessSectionLayoutPatch {
                        columns: Some(HeadlessSectionColumns {
                            count: 2,
                            space: 18.0,
                            equal_width: true,
                            separator: true,
                            columns: vec![],
                        }),
                        ..Default::default()
                    },
                    3 => HeadlessSectionLayoutPatch {
                        page_numbering: Some(HeadlessPageNumbering {
                            format: "upperRoman".into(),
                            start: Some(3),
                            chapter_style: None,
                            chapter_separator: None,
                        }),
                        ..Default::default()
                    },
                    4 => HeadlessSectionLayoutPatch {
                        start: Some(start_name((section % 5) as u8).into()),
                        ..Default::default()
                    },
                    _ => HeadlessSectionLayoutPatch {
                        vertical_alignment: Some("center".into()),
                        ..Default::default()
                    },
                };
                self.run(HeadlessCommand::SetSectionLayout {
                    scope: HeadlessSectionScope::Index { index: section },
                    patch: Box::new(patch),
                })?;
                Ok(Some(Expect::Layout { section }))
            }
            Op::Page(s, kind) => {
                let section = s % sections;
                let caret = if section == 0 {
                    0
                } else {
                    ends[section - 1] + 1
                };
                self.selection = self.caret_in(caret);
                self.run(match kind {
                    0 => HeadlessCommand::SetPageOrientation {
                        landscape: !before.sections[section].page.2,
                    },
                    1 => HeadlessCommand::SetPageSize {
                        portrait_width: 515.9,
                        portrait_height: 728.5,
                    },
                    2 => HeadlessCommand::SetPageMargins {
                        top: Some(36.0),
                        bottom: None,
                        left: Some(90.0),
                        right: None,
                        header: Some(20.0),
                        footer: None,
                        gutter: None,
                    },
                    3 => HeadlessCommand::SetPageColumns {
                        count: 3,
                        space: 12.0,
                        separator: false,
                    },
                    _ => HeadlessCommand::SetPageColumns {
                        count: 1,
                        space: 36.0,
                        separator: false,
                    },
                })?;
                Ok(Some(Expect::Layout { section }))
            }
            Op::Note(p, o, text, endnote) => {
                let (p, o) = position(p, o);
                let (paragraph, offset) = self.at(p, o);
                self.run(if endnote {
                    HeadlessCommand::InsertEndnote {
                        paragraph,
                        offset,
                        text: text.clone(),
                    }
                } else {
                    HeadlessCommand::InsertFootnote {
                        paragraph,
                        offset,
                        text: text.clone(),
                    }
                })?;
                let after = inspect(&self.save());
                let kind = if endnote {
                    NoteKind::End
                } else {
                    NoteKind::Foot
                };
                let added: Vec<_> = after
                    .notes
                    .iter()
                    .filter(|n| {
                        !before
                            .notes
                            .iter()
                            .any(|b| b.kind == n.kind && b.id == n.id)
                    })
                    .collect();
                assert_eq!(added.len(), 1, "one note added");
                assert_eq!(
                    (added[0].kind, added[0].text.as_str(), added[0].paragraph),
                    (kind, text.as_str(), p)
                );
                let kept: Vec<_> = after
                    .notes
                    .iter()
                    .filter(|n| !(n.kind == kind && n.id == added[0].id))
                    .map(|n| (n.kind, n.text.clone()))
                    .collect();
                assert_eq!(
                    kept,
                    before.note_texts(),
                    "existing notes keep text and order"
                );
                Ok(Some(Expect::Notes(after.note_texts())))
            }
            Op::UpdateNote(i, text) => {
                if before.notes.is_empty() {
                    return Ok(None);
                }
                let index = i % before.notes.len();
                let target = &before.notes[index];
                self.run(match target.kind {
                    NoteKind::Foot => HeadlessCommand::UpdateFootnote {
                        footnote_id: target.id.clone(),
                        text: text.clone(),
                    },
                    NoteKind::End => HeadlessCommand::UpdateEndnote {
                        endnote_id: target.id.clone(),
                        text: text.clone(),
                    },
                })?;
                let mut notes = before.note_texts();
                notes[index].1 = text;
                Ok(Some(Expect::Notes(notes)))
            }
            Op::DeleteNote(i) => {
                if before.notes.is_empty() {
                    return Ok(None);
                }
                let index = i % before.notes.len();
                let target = &before.notes[index];
                self.run(match target.kind {
                    NoteKind::Foot => HeadlessCommand::DeleteFootnote {
                        footnote_id: target.id.clone(),
                    },
                    NoteKind::End => HeadlessCommand::DeleteEndnote {
                        endnote_id: target.id.clone(),
                    },
                })?;
                let mut notes = before.note_texts();
                notes.remove(index);
                Ok(Some(Expect::Notes(notes)))
            }
            Op::ConvertNote(i) => {
                if before.notes.is_empty() {
                    return Ok(None);
                }
                let index = i % before.notes.len();
                let target = &before.notes[index];
                self.run(match target.kind {
                    NoteKind::Foot => HeadlessCommand::ConvertFootnoteToEndnote {
                        footnote_id: target.id.clone(),
                    },
                    NoteKind::End => HeadlessCommand::ConvertEndnoteToFootnote {
                        endnote_id: target.id.clone(),
                    },
                })?;
                let mut notes = before.note_texts();
                notes[index].0 = match target.kind {
                    NoteKind::Foot => NoteKind::End,
                    NoteKind::End => NoteKind::Foot,
                };
                Ok(Some(Expect::Notes(notes)))
            }
        }
    }
}

fn check(before: &Snapshot, after: &Snapshot, expect: Expect, context: &str) {
    match expect {
        Expect::Body {
            paragraphs,
            ends,
            layouts: expected_layouts,
            shown,
            notes,
        } => {
            assert_eq!(after.paragraphs, paragraphs, "{context}: body text");
            assert_eq!(after.ends(), ends, "{context}: section marks");
            assert_eq!(
                layouts(&after.sections),
                expected_layouts,
                "{context}: section properties"
            );
            if let Some(shown) = shown {
                assert_eq!(
                    shown_of(&after.sections),
                    shown,
                    "{context}: headers and footers"
                );
            }
            match notes {
                NotesExpect::Same => {
                    assert_eq!(after.note_texts(), before.note_texts(), "{context}: notes")
                }
                NotesExpect::Deleted(start, end) => {
                    let at = |n: &NoteRef| (n.paragraph, n.offset);
                    let outside: Vec<_> = before
                        .notes
                        .iter()
                        .filter(|n| at(n) < start || at(n) > end)
                        .map(|n| (n.kind, n.text.clone()))
                        .collect();
                    let candidates: Vec<_> = before
                        .notes
                        .iter()
                        .filter(|n| at(n) <= start || at(n) >= end)
                        .map(|n| (n.kind, n.text.clone()))
                        .collect();
                    let survivors = after.note_texts();
                    // Survivors were outside or on the range's edge, in their
                    // old order, and every note outside survived.
                    let mut cursor = candidates.iter();
                    for note in &survivors {
                        assert!(
                            cursor.any(|k| k == note),
                            "{context}: note {note:?} inside the deleted range survived or moved"
                        );
                    }
                    let mut cursor = survivors.iter();
                    for note in &outside {
                        assert!(
                            cursor.any(|k| k == note),
                            "{context}: note {note:?} outside the deleted range was lost"
                        );
                    }
                }
            }
        }
        Expect::Layout { section } => {
            assert_eq!(after.paragraphs, before.paragraphs, "{context}: body text");
            assert_eq!(after.ends(), before.ends(), "{context}: section marks");
            for (index, (a, b)) in after.sections.iter().zip(&before.sections).enumerate() {
                if index != section {
                    assert_eq!(
                        a, b,
                        "{context}: section {index} changed by an edit of section {section}"
                    );
                }
            }
            assert_eq!(after.note_texts(), before.note_texts(), "{context}: notes");
        }
        Expect::Notes(notes) => {
            assert_eq!(after.paragraphs, before.paragraphs, "{context}: body text");
            assert_eq!(after.ends(), before.ends(), "{context}: section marks");
            assert_eq!(
                layouts(&after.sections),
                layouts(&before.sections),
                "{context}: section properties"
            );
            assert_eq!(after.note_texts(), notes, "{context}: notes");
        }
        Expect::Checked => {}
    }
}

fn config() -> ProptestConfig {
    ProptestConfig {
        cases: std::env::var("PROPTEST_CASES")
            .ok()
            .and_then(|value| value.parse().ok())
            .unwrap_or(64),
        failure_persistence: Some(Box::new(
            proptest::test_runner::FileFailurePersistence::WithSource("proptest-regressions"),
        )),
        ..ProptestConfig::default()
    }
}

/// Runs `ops` from `seed`, saving and reopening after every step.
fn run_saved(seed: &[u8], ops: &[Op]) {
    let mut bytes = seed.to_vec();
    let mut before = inspect(&bytes);
    for (step, op) in ops.iter().enumerate() {
        let mut session = Session::open(&bytes);
        let expect = session
            .apply(&before, op)
            .unwrap_or_else(|err| panic!("step {step}: {err}"));
        let Some(expect) = expect else { continue };
        bytes = session.save();
        let after = inspect(&bytes);
        check(&before, &after, expect, &format!("step {step} {op:?}"));
        before = after;
    }
}

proptest! {
    #![proptest_config(config())]

    #[test]
    fn section_story_and_note_edits_survive_every_save(
        seed in 0..SEEDS.len(),
        ops in prop::collection::vec(op(), 1..25),
    ) {
        run_saved(SEEDS[seed], &ops);
    }

    #[test]
    fn section_story_and_note_history_survives_every_save(
        seed in 0..SEEDS.len(),
        steps in prop::collection::vec(prop_oneof![3 => op().prop_map(Some), 1 => Just(None)], 1..25),
        redo_first in any::<bool>(),
    ) {
        let mut session = Session::open(SEEDS[seed]);
        let mut current = inspect(&session.save());
        let mut undo: Vec<Snapshot> = Vec::new();
        let mut redo: Vec<Snapshot> = Vec::new();
        for (step, op) in steps.into_iter().enumerate() {
            match op {
                Some(op) => {
                    let depth = session.executor.undo_depth();
                    session.selection = None;
                    session.executor.begin_group();
                    let expect = session.apply(&current, &op);
                    session.executor.end_group();
                    let expect = expect.unwrap_or_else(|err| panic!("step {step}: {err}"));
                    let after = inspect(&session.save());
                    if let Some(expect) = expect {
                        check(&current, &after, expect, &format!("history step {step} {op:?}"));
                    }
                    if session.executor.undo_depth() > depth {
                        prop_assert_eq!(session.executor.undo_depth(), depth + 1, "one history entry per edit");
                        undo.push(std::mem::replace(&mut current, after));
                        redo.clear();
                    } else {
                        prop_assert_eq!(&after, &current, "step {} changed the document without history", step);
                    }
                }
                None => {
                    if redo_first && !redo.is_empty() {
                        let expected = redo.pop().unwrap();
                        prop_assert!(session.redo(), "redo at step {}", step);
                        undo.push(std::mem::replace(&mut current, inspect(&session.save())));
                        prop_assert_eq!(&current, &expected, "redo at step {}", step);
                    } else if let Some(expected) = undo.pop() {
                        prop_assert!(session.undo(), "undo at step {}", step);
                        redo.push(std::mem::replace(&mut current, inspect(&session.save())));
                        prop_assert_eq!(&current, &expected, "undo at step {}", step);
                    } else {
                        prop_assert!(!session.undo(), "undo with empty history at step {}", step);
                    }
                }
            }
        }
    }
}

#[test]
fn every_break_type_splits_without_changing_text_or_stories() {
    for seed in SEEDS {
        for kind in 0..5 {
            run_saved(seed, &[Op::Break(0, 3, kind), Op::Break(1, 1, kind)]);
        }
    }
}

#[test]
fn deleting_a_section_mark_gives_the_merged_text_the_following_sections_properties() {
    for kind in 0..3 {
        run_saved(
            SEEDS[1],
            &[Op::Layout(1, 0), Op::Layout(1, 2), Op::DeleteMark(0, kind)],
        );
    }
}

#[test]
fn word_keeps_the_footer_blank_after_replacing_a_section_and_unlinking() {
    let check = |session: &Session, word: &[u8], phase: &str| {
        let actual = inspect(&session.save());
        let word = inspect(word);
        assert_eq!(actual.sections.len(), word.sections.len(), "{phase}");
        for (actual, expected) in actual.sections.iter().zip(&word.sections) {
            for role in ROLES {
                assert_eq!(
                    actual.shown[&(role, "default")],
                    expected.shown[&(role, "default")],
                    "{phase}: {role}"
                );
            }
        }
        actual
    };
    for kind in 0..3 {
        let mut session = Session::open(SEEDS[1]);
        let original = inspect(&session.save());
        session.apply(&original, &Op::DeleteMark(0, kind)).unwrap();
        assert!(session.undo());
        let before = check(
            &session,
            include_bytes!("../../../public/fixtures/word-windows-edge-footer-unlink-before.docx"),
            "undo",
        );
        assert_eq!(before, original);
        session
            .apply(&before, &Op::Replace(0, 0, 4, 0, String::new()))
            .unwrap();
        let replaced = check(
            &session,
            include_bytes!(
                "../../../public/fixtures/word-windows-edge-footer-unlink-replaced.docx"
            ),
            "replace",
        );
        session
            .apply(&replaced, &Op::Insert(0, 0, String::new()))
            .unwrap();
        session.apply(&replaced, &Op::Break(0, 0, 0)).unwrap();
        check(
            &session,
            include_bytes!("../../../public/fixtures/word-windows-edge-footer-unlink-split.docx"),
            "insert section break",
        );

        session
            .run(HeadlessCommand::SetHeaderFooterLink {
                section: 1,
                role: "footer".into(),
                variant: "default".into(),
                linked: false,
            })
            .unwrap();
        check(
            &session,
            include_bytes!(
                "../../../public/fixtures/word-windows-edge-footer-unlink-unlinked.docx"
            ),
            "unlink",
        );
        let previous = session.doc.hf_edit_section.replace(1);
        session
            .run(HeadlessCommand::SetFooterParagraphText {
                paragraph: 0,
                text: "a".into(),
            })
            .unwrap();
        session.doc.hf_edit_section = previous;
        check(
            &session,
            include_bytes!("../../../public/fixtures/word-windows-edge-footer-unlink-edited.docx"),
            "edit footer",
        );
    }
}

#[test]
fn unlinked_story_edit_leaves_the_previous_section_alone() {
    for seed in SEEDS {
        for role in 0..2 {
            for relink in [false, true] {
                run_saved(
                    seed,
                    &[
                        Op::Break(0, 2, 0),
                        Op::UnlinkEdit(0, role, "Mine<&".into(), relink),
                    ],
                );
            }
        }
    }
}

#[test]
fn deleting_a_body_range_removes_the_notes_it_references() {
    run_saved(
        SEEDS[0],
        &[
            Op::Note(0, 1, "one".into(), false),
            Op::Note(0, 3, "two".into(), true),
            Op::Note(0, 4, "three".into(), false),
            Op::Replace(0, 2, 0, 4, String::new()),
        ],
    );
}

#[test]
fn notes_convert_keeping_text_and_order() {
    run_saved(
        SEEDS[0],
        &[
            Op::Note(0, 1, "one".into(), false),
            Op::Note(0, 3, "two".into(), true),
            Op::Note(0, 4, "three".into(), false),
            Op::ConvertNote(0),
            Op::ConvertNote(1),
            Op::UpdateNote(2, "upd".into()),
            Op::DeleteNote(1),
        ],
    );
}

/// Recorded, not asserted: whether a split copies `w:titlePg` and
/// `w:pgNumType` to both halves, and whether turning the page rotates the
/// margins with the paper.
#[test]
fn record_split_and_orientation_behaviour() {
    let mut session = Session::open(SEEDS[1]);
    session
        .run(HeadlessCommand::SetSectionLayout {
            scope: HeadlessSectionScope::Index { index: 0 },
            patch: Box::new(HeadlessSectionLayoutPatch {
                page_numbering: Some(HeadlessPageNumbering {
                    format: "lowerRoman".into(),
                    start: Some(5),
                    chapter_style: None,
                    chapter_separator: None,
                }),
                margin_top: Some(10.0),
                margin_right: Some(20.0),
                margin_bottom: Some(30.0),
                margin_left: Some(40.0),
                ..Default::default()
            }),
        })
        .unwrap();
    let before = inspect(&session.save());
    session
        .run(HeadlessCommand::InsertSectionBreak {
            paragraph: session.surface(1),
            offset: 3, // no notes: rendered and model offsets agree
            break_type: HeadlessSectionBreakType::NextPage,
        })
        .unwrap();
    let split = inspect(&session.save());
    eprintln!(
        "split: titlePg {:?} -> {:?}/{:?}; pgNumType {:?} -> {:?}/{:?}",
        before.sections[0].title_pg,
        split.sections[0].title_pg,
        split.sections[1].title_pg,
        before.sections[0].pg_num_type,
        split.sections[0].pg_num_type,
        split.sections[1].pg_num_type,
    );
    session.selection = session.caret_in(0);
    session
        .run(HeadlessCommand::SetPageOrientation { landscape: true })
        .unwrap();
    let turned = inspect(&session.save());
    eprintln!(
        "set_page_orientation: page {:?} margins {:?} -> page {:?} margins {:?}",
        split.sections[0].page,
        split.sections[0].margins,
        turned.sections[0].page,
        turned.sections[0].margins,
    );
    session
        .run(HeadlessCommand::SetSectionLayout {
            scope: HeadlessSectionScope::Index { index: 0 },
            patch: Box::new(HeadlessSectionLayoutPatch {
                landscape: Some(false),
                ..Default::default()
            }),
        })
        .unwrap();
    let back = inspect(&session.save());
    eprintln!(
        "set_section_layout portrait: page {:?} margins {:?}",
        back.sections[0].page, back.sections[0].margins,
    );
}

/// Regression: a body paragraph lists its footnotes right after itself, and
/// Delete at its end, Backspace at the next paragraph's start, and a range
/// deletion across its mark treated those footnote paragraphs as the
/// neighbour. Delete and Backspace did nothing; the range deletion cleared
/// the text but left both paragraphs (and their section marks) in place.
#[test]
fn joining_a_paragraph_that_references_a_footnote_with_the_next_one() {
    for seed in SEEDS {
        for first in [Op::Split(0, 2), Op::Break(0, 2, 0), Op::Break(0, 2, 1)] {
            for join in 0..3 {
                for (paragraph, offset) in [(0, 1), (0, 2), (1, 0)] {
                    run_saved(
                        seed,
                        &[
                            first.clone(),
                            Op::Note(paragraph, offset, "kept".into(), false),
                            Op::DeleteMark(0, join),
                        ],
                    );
                }
            }
        }
        run_saved(
            seed,
            &[
                Op::Split(0, 1),
                Op::Split(1, 1),
                Op::Note(0, 1, "a".into(), false),
                Op::Note(1, 1, "b".into(), false),
                Op::Replace(0, 0, 2, 0, "x".into()),
            ],
        );
    }
}

/// Regression: turning on different odd and even pages in a package without
/// `word/settings.xml` failed instead of adding the part Word keeps
/// `w:evenAndOddHeaders` in.
#[test]
fn odd_and_even_headers_in_a_package_without_settings() {
    run_saved(
        SEEDS[1],
        &[Op::Variants(0, false, true), Op::Variants(1, true, true)],
    );
    let mut session = Session::open(SEEDS[1]);
    session
        .run(HeadlessCommand::SetHeaderFooterVariants {
            different_first_page: false,
            different_odd_even_pages: true,
            section: Some(1),
        })
        .unwrap();
    let parts = parts(&session.save());
    assert!(parts["word/settings.xml"].contains("evenAndOddHeaders"));
    assert!(parts["word/_rels/document.xml.rels"].contains("relationships/settings"));
}

/// Regression: header and footer text edits were left out of the history, so
/// undoing the edit before one restored a snapshot taken before it and took
/// the header text back as well.
#[test]
fn undoing_an_earlier_edit_keeps_a_later_header_edit() {
    for header in [true, false] {
        let mut session = Session::open(SEEDS[0]);
        session
            .run(HeadlessCommand::SetSectionLayout {
                scope: HeadlessSectionScope::Index { index: 0 },
                patch: Box::new(HeadlessSectionLayoutPatch {
                    vertical_alignment: Some("center".into()),
                    ..Default::default()
                }),
            })
            .unwrap();
        let before = inspect(&session.save());
        session
            .run(if header {
                HeadlessCommand::SetHeaderParagraphText {
                    paragraph: 0,
                    text: "EDITED".into(),
                }
            } else {
                HeadlessCommand::SetFooterParagraphText {
                    paragraph: 0,
                    text: "EDITED".into(),
                }
            })
            .unwrap();
        let edited = inspect(&session.save());
        let key = (if header { "header" } else { "footer" }, "default");
        assert_eq!(edited.sections[0].shown[&key], "EDITED");
        assert!(session.undo());
        assert_eq!(
            inspect(&session.save()),
            before,
            "undo takes back the text edit"
        );
        assert!(session.redo());
        assert_eq!(inspect(&session.save()), edited, "redo replays it");
    }
}

/// Regression: a section break copies the split section's story references,
/// so three sections from two breaks shared one header part. Unlinking the
/// middle one moved only it to a copy; the last section stayed on the part
/// the first one shows, reported itself as not linked, and editing its
/// header after "unlinking" it rewrote the first section's header.
#[test]
fn sections_linked_to_an_unlinked_story_follow_its_copy() {
    for seed in SEEDS {
        let ops = [
            Op::Break(0, 0, 0),
            Op::Break(0, 0, 0),
            Op::UnlinkEdit(0, 0, "one".into(), false),
        ];
        run_saved(seed, &ops);
        let mut bytes = seed.to_vec();
        for op in &ops {
            let before = inspect(&bytes);
            let mut session = Session::open(&bytes);
            session.apply(&before, op).unwrap();
            bytes = session.save();
        }
        // Sections 0–2 come from the first section; section 1 was unlinked.
        let shown = inspect(&bytes);
        assert_eq!(
            shown.sections[2].shown[&("header", "default")],
            "one",
            "section 2 is still linked to section 1"
        );
        run_saved(&bytes, &[Op::UnlinkEdit(1, 0, "two".into(), false)]);
    }
}

/// Five paragraphs `W`, `o`, `r`, `l`, `d` with a footnote on `W`, whose
/// paragraph is listed right after `W`'s.
fn footnoted_paragraphs() -> Vec<u8> {
    let mut bytes = SEEDS[0].to_vec();
    for op in [
        Op::Split(0, 1),
        Op::Split(1, 1),
        Op::Split(2, 1),
        Op::Split(3, 1),
        Op::Note(0, 1, "note".into(), false),
    ] {
        let before = inspect(&bytes);
        let mut session = Session::open(&bytes);
        session.apply(&before, &op).unwrap();
        bytes = session.save();
    }
    assert_eq!(inspect(&bytes).paragraphs, ["W", "o", "r", "l", "d"]);
    bytes
}

/// Regression: a snapshot batch planned a join as the paragraph after in
/// the paragraph list, which is the footnote's: Delete at the end of `W`
/// followed by typing at the start of `r` (both in snapshot coordinates)
/// typed into `l`.
#[test]
fn snapshot_batches_join_past_a_footnote() {
    use jade_docx_document_core::headless_api::apply_snapshot_headless_commands_with_executor_to_document;
    let bytes = footnoted_paragraphs();
    for delete in [
        // Delete at the end of `W`, Backspace at the start of `o`, a range.
        |s: &Session| HeadlessCommand::DeleteText {
            paragraph: s.surface(0),
            offset: s.doc.rendered_paragraph_len(s.surface(0)),
            direction: HeadlessDeleteDirection::Forward,
            count: 1,
        },
        |s: &Session| HeadlessCommand::DeleteText {
            paragraph: s.surface(1),
            offset: 0,
            direction: HeadlessDeleteDirection::Backward,
            count: 1,
        },
        |s: &Session| HeadlessCommand::ReplaceRange {
            start_paragraph: s.surface(0),
            start_offset: s.doc.rendered_paragraph_len(s.surface(0)),
            end_paragraph: s.surface(1),
            end_offset: 0,
            text: String::new(),
        },
    ] {
        let mut session = Session::open(&bytes);
        let commands = vec![
            delete(&session),
            HeadlessCommand::InsertText {
                paragraph: session.surface(2),
                offset: 0,
                text: "Z".into(),
            },
            // The footnote's own paragraph stays where it is.
            HeadlessCommand::InsertText {
                paragraph: 1,
                offset: session.doc.rendered_paragraph_len(1),
                text: "N".into(),
            },
        ];
        apply_snapshot_headless_commands_with_executor_to_document(
            &mut session.doc,
            &mut session.executor,
            None,
            &HeadlessEditRequest { commands },
        )
        .unwrap();
        let after = inspect(&session.save());
        assert_eq!(after.paragraphs, ["Wo", "Zr", "l", "d"]);
        assert_eq!(after.note_texts(), [(NoteKind::Foot, "noteN".to_string())]);
    }
}

/// Regression: with changes tracked, Delete at the end of a paragraph
/// holding a footnote reference (or Backspace at the next one's start)
/// failed instead of marking the paragraph mark deleted, as Word does.
#[test]
fn tracked_join_past_a_footnote_marks_the_paragraph_mark_deleted() {
    for backward in [false, true] {
        let mut session = Session::open(&footnoted_paragraphs());
        session
            .run(HeadlessCommand::StartChangeTracking {
                author: Some("Reviewer".into()),
                initials: None,
                date: Some("2026-12-01T00:00:00Z".into()),
                date_utc: None,
            })
            .unwrap();
        session
            .run(if backward {
                HeadlessCommand::DeleteText {
                    paragraph: session.surface(1),
                    offset: 0,
                    direction: HeadlessDeleteDirection::Backward,
                    count: 1,
                }
            } else {
                HeadlessCommand::DeleteText {
                    paragraph: session.surface(0),
                    offset: session.doc.rendered_paragraph_len(session.surface(0)),
                    direction: HeadlessDeleteDirection::Forward,
                    count: 1,
                }
            })
            .unwrap();
        let tracked = session.save();
        let snapshot = inspect(&tracked);
        assert_eq!(snapshot.paragraphs, ["W", "o", "r", "l", "d"]);
        let document = roxmltree::Document::parse(&parts(&tracked)["word/document.xml"])
            .unwrap()
            .descendants()
            .find(|n| n.has_tag_name((W, "p")))
            .map(|p| {
                p.descendants().any(|n| {
                    n.has_tag_name((W, "del"))
                        && n.parent().is_some_and(|r| r.has_tag_name((W, "rPr")))
                })
            });
        assert_eq!(document, Some(true), "W's paragraph mark is a deletion");
        session
            .run(HeadlessCommand::AcceptRevisions {
                kind: None,
                start_paragraph: None,
                end_paragraph: None,
                revision_id: None,
                revision_ids: None,
                revision_targets: None,
            })
            .unwrap();
        let accepted = inspect(&session.save());
        assert_eq!(accepted.paragraphs, ["Wo", "r", "l", "d"]);
        assert_eq!(
            accepted.note_texts(),
            [(NoteKind::Foot, "note".to_string())]
        );
    }
}

/// Regression: undoing a settings switch turned off in a package without
/// `word/settings.xml` wrote a settings part nothing referenced.
#[test]
fn undoing_a_setting_in_a_package_without_settings() {
    for enabled in [false, true] {
        let mut session = Session::open(SEEDS[1]);
        session
            .run(HeadlessCommand::SetDocumentSetting {
                name: "w:mirrorMargins".into(),
                enabled,
            })
            .unwrap();
        while session.undo() {}
        let saved = session.save();
        inspect(&saved);
        let parts = parts(&saved);
        if let Some(settings) = parts.get("word/settings.xml") {
            assert!(!settings.contains("mirrorMargins"));
            assert!(parts["word/_rels/document.xml.rels"].contains("relationships/settings"));
        }
    }
}
