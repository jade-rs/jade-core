//! Word fields as a whole — the machinery behind 挿入 › フィールド, F9,
//! ⌥F9/⇧F9, ⌘F11/⌘⇧F11 and ⌘⇧F9:
//!
//! - **update** ([`update_fields`]): every field in the document, or those
//!   the selection touches, is evaluated as Word does (see [`eval`]) and its
//!   result written back, nested fields first;
//! - **lock / unlock** ([`set_fields_locked`]) and **unlink**
//!   ([`unlink_fields`], the result kept as plain text);
//! - **insert** ([`insert_field`]) and **edit** ([`edit_field_code`]) a
//!   field from its code, nested `{ }` fields included;
//! - **show codes** ([`field_code_display`]): what each run shows while
//!   field codes are on;
//! - **prompts** ([`field_prompts`]): what ASK and FILLIN will ask;
//! - **properties** ([`document_properties`], [`set_document_properties`])
//!   and document variables, which the property fields read.
//!
//! Each edit works on the package: the stories' XML is rewritten, the
//! package rebuilt, and the document reloaded from it — one atomic,
//! undoable replacement, as a browser import is.

mod eval;
mod formula;
pub(crate) mod paragraph_numbers;
mod picture;
pub mod properties;
mod scan;
mod write;

pub use properties::{CustomProperty, CustomValue, DocumentProperties};

/// What a PAGE field shows on one laid-out page: its section's `w:start`
/// applied (`value`, which a field's own numeric switches format), and
/// that section's numeral format and chapter prefix applied too (`text`),
/// which PAGEREF and a table of contents show.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PageLabel {
    pub value: usize,
    pub text: String,
}

use crate::commands::{Command, CommandContext, CommandError, CommandResult};
use crate::docx_xml::{DocxXmlDocument, XmlElement, XmlNode, XmlNodeId};
use crate::word::references::citations::{self, BibliographyStyle};
use crate::word::references::index;
use crate::word::references::toc;
use crate::word_document::{FieldBlock, FieldBlockLine, WordDocument, WordDocumentSnapshot};
use eval::{DocumentData, Evaluation, Outcome, StoryKind};
use jade_docx_layout::selection::{SelectionRange, TextPosition};
use jade_docx_reader::field_datetime::FieldDateTime;
use jade_docx_reader::field_format::FieldCode;
use scan::{Role, Story};
use std::collections::{HashMap, HashSet};
use write::NewResult;

/// Reads a file a field names, relative to the document's folder.
pub type FileReader = Box<dyn Fn(&str) -> Option<Vec<u8>>>;

/// What field evaluation needs from outside the document.
pub struct FieldEnvironment {
    /// Local date and time now (DATE, TIME).
    pub now: FieldDateTime,
    /// The local zone's offset east of UTC, for package timestamps
    /// (CREATEDATE, SAVEDATE, PRINTDATE).
    pub utc_offset_seconds: i64,
    /// The user information of the app's settings (USERNAME, …).
    pub user_name: String,
    pub user_initials: String,
    pub user_address: String,
    /// The document's file name and full path, when it has been saved
    /// (FILENAME).
    pub file_name: Option<String>,
    pub file_path: Option<String>,
    /// The saved file's size in bytes (FILESIZE).
    pub file_size: Option<u64>,
    /// Pages in the laid-out document (NUMPAGES).
    pub page_count: Option<usize>,
    /// The page (1-based) each paragraph starts on, by paragraph index.
    pub paragraph_pages: HashMap<usize, usize>,
    /// What a PAGE field on each physical page shows at the last layout,
    /// page 1 first. Empty without a layout: PAGE and PAGEREF then number
    /// from the physical page and the story's section starts.
    pub page_labels: Vec<PageLabel>,
    /// Whether `page_labels` comes from a layout. A page past its end is
    /// then one the layout did not finish (a layout that stopped partway,
    /// possibly before any page), and a PAGE, PAGEREF, INDEX or TOA that
    /// needs it keeps its result.
    pub page_labels_from_layout: bool,
    /// Answers to ASK and FILLIN prompts, by [`FieldPrompt::key`].
    pub prompt_answers: HashMap<String, String>,
    pub update: FieldUpdate,
    /// Reads a local file a field names (INCLUDETEXT), relative to the
    /// document's folder.
    pub read_file: Option<FileReader>,
    /// Whether results and messages are Japanese (Word's language).
    pub japanese: bool,
    /// The merge a mail-merge main document previews, and the recipient (an
    /// index into its records): MERGEFIELD, ADDRESSBLOCK, GREETINGLINE,
    /// MERGEREC and MERGESEQ evaluate through the mail-merge evaluator for
    /// it. Without one they show their «names».
    pub merge: Option<(crate::word_document::mail_merge::MergeRequest, usize)>,
}

impl Default for FieldEnvironment {
    fn default() -> Self {
        Self {
            now: FieldDateTime {
                year: 2000,
                month: 1,
                day: 1,
                hour: 0,
                minute: 0,
                second: 0,
                weekday: 6,
            },
            utc_offset_seconds: 0,
            user_name: String::new(),
            user_initials: String::new(),
            user_address: String::new(),
            file_name: None,
            file_path: None,
            file_size: None,
            page_count: None,
            paragraph_pages: HashMap::new(),
            page_labels: Vec::new(),
            page_labels_from_layout: false,
            prompt_answers: HashMap::new(),
            update: FieldUpdate::All,
            read_file: None,
            japanese: true,
            merge: None,
        }
    }
}

pub(crate) fn undefined_bookmark_message(japanese: bool) -> &'static str {
    if japanese {
        "エラー! ブックマークが定義されていません。"
    } else {
        "Error! Bookmark not defined."
    }
}

/// What an update does to the fields in its scope.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FieldUpdate {
    #[default]
    All,
    /// All but the entries of the tables of contents, whose page numbers
    /// alone are updated: ページ番号だけを更新する.
    TablePageNumbers,
    /// Page numbers alone, which the rest of an update can have changed.
    PageNumbers,
}

/// Which fields an operation reaches.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FieldScope {
    /// Every field of every story: body, headers, footers and notes.
    Document,
    /// The fields the selection touches; the one at a caret.
    Selection(SelectionRange),
}

/// A prompt an update will show.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FieldPrompt {
    /// What the answer is filed under in [`FieldEnvironment::prompt_answers`].
    pub key: String,
    /// `ASK` or `FILLIN`.
    pub field: String,
    pub prompt: String,
    pub default: String,
    /// The bookmark an ASK assigns.
    pub bookmark: Option<String>,
}

/// A field the selection touches.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FieldInfo {
    /// The code as Word shows it, nested fields in braces.
    pub code: String,
    /// The field name (`DATE`, `=`, …).
    pub name: String,
    pub result: String,
    pub locked: bool,
}

/// Which fields show their codes.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FieldCodeView {
    /// ⌥F9: every field.
    pub all: bool,
    /// ⇧F9: these fields, by the id of their first run (see
    /// [`FieldCodeToggle`]) — each toggled against `all`.
    pub toggled: HashSet<XmlNodeId>,
}

/// The ids ⇧F9 toggles: the fields the selection touches, by their first
/// run.
pub fn field_toggle_ids(doc: &WordDocument, range: SelectionRange) -> Vec<XmlNodeId> {
    let Some(raw) = doc.raw_document.as_ref() else {
        return Vec::new();
    };
    let story = scan::scan_document(raw.root());
    let selected = selected_fields(doc, &story, range);
    selected
        .into_iter()
        .filter_map(|index| field_anchor(&story.fields[index]))
        .collect()
}

/// For the view toggled by ⇧F9: a field's identity is the id of its first
/// run (or its simple field element).
pub type FieldCodeToggle = XmlNodeId;

fn field_anchor(field: &scan::ScannedField) -> Option<XmlNodeId> {
    field.simple.or(field.begin.map(|marker| marker.run))
}

/// What each body run shows while codes are on: every run of a shown field
/// maps to the field (by its first run) and its `{ CODE }`, which the
/// renderer draws once, at the first of them it lays out. A field over
/// several paragraphs has its code in the first; its runs in the others map
/// to no text, and the paragraphs whose mark is in it are in the map too, as
/// Word hides those marks with the result.
pub fn field_code_display(
    doc: &WordDocument,
    view: &FieldCodeView,
) -> crate::canvas_renderer::FieldCodeDisplay {
    let mut display = HashMap::new();
    let Some(raw) = doc.raw_document.as_ref() else {
        return display;
    };
    let story = scan::scan_document(raw.root());
    for (index, field) in story.fields.iter().enumerate() {
        // Nested fields show inside their parent's code.
        if matches!(field.parent, Some((_, Role::Operand))) {
            continue;
        }
        let Some(anchor) = field_anchor(field) else {
            continue;
        };
        let shown = view.all != view.toggled.contains(&anchor);
        // A field inside another's shown result is hidden with it.
        let in_shown_result = story.fields.iter().enumerate().any(|(other, outer)| {
            other != index
                && story.in_result_of(index, other)
                && field_anchor(outer)
                    .is_some_and(|anchor| view.all != view.toggled.contains(&anchor))
        });
        if !shown || in_shown_result {
            continue;
        }
        let code: std::rc::Rc<str> =
            format!("{{ {} }}", field.display_code(&story.fields).trim()).into();
        let runs: Vec<XmlNodeId> = field
            .simple
            .map(|simple| {
                write::find_element(raw.root(), simple)
                    .map(|element| {
                        element
                            .children
                            .iter()
                            .filter_map(|child| match child {
                                XmlNode::Element(run) if run.name == "w:r" => Some(run.id),
                                _ => None,
                            })
                            .collect()
                    })
                    .unwrap_or_default()
            })
            .unwrap_or_else(|| field.span_runs.clone());
        let opening = &story.paragraphs[field.paragraph];
        let mut first = HashSet::new();
        if field.paragraph != field.end_paragraph {
            if let Some(paragraph) = write::find_element(raw.root(), opening.id) {
                element_ids(paragraph, &mut first);
            }
            for paragraph in &story.paragraphs[field.paragraph..field.end_paragraph] {
                display.insert(paragraph.id, (anchor, code.clone()));
            }
        }
        let nothing: std::rc::Rc<str> = "".into();
        for run in runs {
            let shows = field.paragraph == field.end_paragraph || first.contains(&run);
            let text = if shows { &code } else { &nothing };
            display.insert(run, (anchor, text.clone()));
        }
    }
    display
}

fn element_ids(element: &jade_docx_reader::docx_xml::XmlElement, ids: &mut HashSet<XmlNodeId>) {
    ids.insert(element.id);
    for child in &element.children {
        if let XmlNode::Element(child) = child {
            element_ids(child, ids);
        }
    }
}

/// フィールドの網かけ's 選択時に表示する: the body runs of the fields the
/// selection touches (the outermost, with what is nested in them), for
/// `CanvasRenderer::set_field_shading`.
pub fn field_shading_runs(doc: &WordDocument, range: SelectionRange) -> HashSet<XmlNodeId> {
    let Some(raw) = doc.raw_document.as_ref() else {
        return HashSet::new();
    };
    let story = scan::scan_document(raw.root());
    let mut runs = HashSet::new();
    for index in selected_fields(doc, &story, range) {
        let mut top = index;
        while let Some((parent, _)) = story.fields[top].parent {
            top = parent;
        }
        let field = &story.fields[top];
        runs.extend(field.span_runs.iter().copied());
        if let Some(simple) = field.simple {
            runs.insert(simple);
            if let Some(element) = write::find_element(raw.root(), simple) {
                runs.extend(element.children.iter().filter_map(|child| match child {
                    XmlNode::Element(run) if run.name == "w:r" => Some(run.id),
                    _ => None,
                }));
            }
        }
    }
    runs
}

/// The fields the selection touches, in order.
pub fn fields_at(doc: &WordDocument, range: SelectionRange) -> Vec<FieldInfo> {
    let Some(raw) = doc.raw_document.as_ref() else {
        return Vec::new();
    };
    let story = scan::scan_document(raw.root());
    let fields = selected_fields(doc, &story, range);
    let mut shown = field_infos(&story, fields);
    for notes in selected_note_fields(doc, range) {
        shown.extend(field_infos(&notes.story, notes.fields));
    }
    shown
}

fn field_infos(story: &Story, fields: Vec<usize>) -> Vec<FieldInfo> {
    (fields.into_iter())
        .map(|index| {
            let field = &story.fields[index];
            let code = field.display_code(&story.fields).trim().to_string();
            let name = FieldCode::parse(&field.instruction_with(|_| String::new()))
                .map(|code| code.name)
                .unwrap_or_default();
            FieldInfo {
                code,
                name,
                result: field.result_text.clone(),
                locked: field.locked,
            }
        })
        .collect()
}

/// Fields the selection touches in a notes part.
struct NoteFields {
    part: String,
    story: Story,
    fields: Vec<usize>,
}

/// The fields a selection inside a note touches, or, when all of the body is
/// selected, those of every note.
fn selected_note_fields(doc: &WordDocument, range: SelectionRange) -> Vec<NoteFields> {
    let (start, end) = ordered(range);
    let notes = || (0..doc.paragraph_count()).filter(|&index| doc.is_note_paragraph_surface(index));
    if !doc.is_note_paragraph_surface(start.paragraph) {
        let last = (0..doc.paragraph_count())
            .rev()
            .find(|&index| !doc.is_note_paragraph_surface(index));
        let is_all = start == TextPosition::new(0, 0)
            && last.is_some_and(|last| {
                end >= TextPosition::new(last, doc.rendered_paragraph_len(last))
            });
        if !is_all {
            return Vec::new();
        }
        let mut parts: Vec<NoteFields> = Vec::new();
        for index in notes() {
            let Some((part, raw, _)) = doc.note_paragraph_xml(index) else {
                continue;
            };
            if parts.iter().any(|notes| notes.part == part) {
                continue;
            }
            let story = scan::scan_story(raw.root());
            let fields = (0..story.fields.len())
                .filter(|&index| !matches!(story.fields[index].parent, Some((_, Role::Operand))))
                .collect();
            parts.push(NoteFields {
                part,
                story,
                fields,
            });
        }
        return parts;
    }
    if !doc.paragraphs_share_a_story(start.paragraph, end.paragraph) {
        return Vec::new();
    }
    let Some((part, raw, _)) = doc.note_paragraph_xml(start.paragraph) else {
        return Vec::new();
    };
    let story = scan::scan_story(raw.root());
    let start = doc.rendered_to_model_text_position(start);
    let end = doc.rendered_to_model_text_position(end);
    let surfaces: HashMap<XmlNodeId, usize> = (start.paragraph..=end.paragraph)
        .filter_map(|index| Some((doc.note_paragraph_xml(index)?.2, index)))
        .collect();
    let mut fields = Vec::new();
    for (index, field) in story.fields.iter().enumerate() {
        let surface = |paragraph: usize| {
            (story.paragraphs.get(paragraph)).and_then(|own| surfaces.get(&own.id).copied())
        };
        let touched = match (surface(field.paragraph), surface(field.end_paragraph)) {
            (Some(from), Some(to)) => {
                (from, field.start_offset) <= (end.paragraph, end.offset)
                    && (to, field.end_offset) >= (start.paragraph, start.offset)
            }
            (from, to) => from.or(to).is_some(),
        };
        if touched {
            let mut top = index;
            while let Some((parent, Role::Operand)) = story.fields[top].parent {
                top = parent;
            }
            if !fields.contains(&top) {
                fields.push(top);
            }
        }
    }
    vec![NoteFields {
        part,
        story,
        fields,
    }]
}

/// Body runs and paragraphs the selection covers, by XML id.
fn selected_ids(
    doc: &WordDocument,
    range: SelectionRange,
) -> (HashSet<XmlNodeId>, HashSet<XmlNodeId>) {
    let (start, end) = ordered(range);
    let start = doc.rendered_to_model_text_position(start);
    let end = doc.rendered_to_model_text_position(end);
    let mut runs = HashSet::new();
    let mut paragraphs = HashSet::new();
    for index in start.paragraph..=end.paragraph {
        if doc.is_note_paragraph_surface(index) {
            continue;
        }
        let Some(paragraph) = doc.paragraph(index) else {
            continue;
        };
        let from = if index == start.paragraph {
            start.offset
        } else {
            0
        };
        let to = if index == end.paragraph {
            end.offset
        } else {
            usize::MAX
        };
        let mut offset = 0;
        let length: usize = paragraph.runs.iter().map(|run| run.text.len()).sum();
        for run in &paragraph.runs {
            let run_end = offset + run.text.len();
            if offset <= to && run_end >= from {
                if let Some(id) = run.node_id {
                    runs.insert(id);
                }
            }
            offset = run_end;
        }
        if from == 0 && to >= length && start != end {
            if let Some(id) = paragraph.node_id {
                paragraphs.insert(id);
            }
        }
    }
    (runs, paragraphs)
}

fn ordered(range: SelectionRange) -> (TextPosition, TextPosition) {
    let (a, b) = (range.anchor, range.focus);
    if (a.paragraph, a.offset) <= (b.paragraph, b.offset) {
        (a, b)
    } else {
        (b, a)
    }
}

/// The fields (outermost, not nested operands) the selection touches.
fn selected_fields(doc: &WordDocument, story: &Story, range: SelectionRange) -> Vec<usize> {
    let (runs, paragraphs) = selected_ids(doc, range);
    let (start, end) = ordered(range);
    let start = doc.rendered_to_model_text_position(start);
    let end = doc.rendered_to_model_text_position(end);
    let surfaces: HashMap<_, _> = (0..doc.paragraph_count())
        .filter(|&index| !doc.is_note_paragraph_surface(index))
        .filter_map(|index| {
            let paragraph = doc.paragraph(index)?;
            let text: String = paragraph.runs.iter().map(|run| run.text.as_str()).collect();
            paragraph.node_id.map(|id| (id, (index, text)))
        })
        .collect();
    let position = |paragraph: usize, offset: usize| {
        story
            .paragraphs
            .get(paragraph)
            .and_then(|paragraph| {
                surfaces
                    .get(&paragraph.id)
                    .filter(|(_, text)| *text == paragraph.text)
            })
            .map(|(surface, _)| (*surface, offset))
    };
    let mut selected = Vec::new();
    for (index, field) in story.fields.iter().enumerate() {
        // Offsets distinguish fields sharing a run. Keep the XML-id path for
        // paragraphs whose model text includes objects the story scanner omits.
        let touched = position(field.paragraph, field.start_offset)
            .zip(position(field.end_paragraph, field.end_offset))
            .filter(|_| field.simple.is_some() || field.end.is_some())
            .map_or_else(
                || {
                    field.span_runs.iter().any(|run| runs.contains(run))
                        || story
                            .paragraphs
                            .get(field.paragraph)
                            .is_some_and(|paragraph| paragraphs.contains(&paragraph.id))
                        || field.simple.is_some_and(|simple| {
                            write::find_element(
                                doc.raw_document
                                    .as_ref()
                                    .map(|raw| raw.root())
                                    .expect("raw"),
                                simple,
                            )
                            .is_some_and(|element| {
                                element.children.iter().any(
                        |child| matches!(child, XmlNode::Element(run) if runs.contains(&run.id)),
                    )
                            })
                        })
                },
                |(from, to)| {
                    from <= (end.paragraph, end.offset) && to >= (start.paragraph, start.offset)
                },
            );
        if !touched {
            continue;
        }
        // An operand is reached through its outermost field.
        let mut top = index;
        while let Some((parent, Role::Operand)) = story.fields[top].parent {
            top = parent;
        }
        if !selected.contains(&top) {
            selected.push(top);
        }
    }
    selected
}

/// The operands nested (at any depth) in `field`'s code.
fn with_operands(story: &Story, fields: &[usize]) -> HashSet<usize> {
    let mut all: HashSet<usize> = fields.iter().copied().collect();
    let mut changed = true;
    while changed {
        changed = false;
        for (index, field) in story.fields.iter().enumerate() {
            if let Some((parent, Role::Operand)) = field.parent {
                if all.contains(&parent) && all.insert(index) {
                    changed = true;
                }
            }
        }
    }
    all
}

/// Makes `files` the document, where it gained a field with this result at
/// this place.
fn replace_with_inserted(
    doc: &mut WordDocument,
    files: HashMap<String, Vec<u8>>,
    inserted: Option<(TextPosition, &str)>,
) -> Result<(), String> {
    let shown = doc.shown_field_values();
    doc.replace_files(files)?;
    doc.carry_shown_field_values(shown, inserted);
    Ok(())
}

fn parse_part(files: &HashMap<String, Vec<u8>>, path: &str) -> Option<DocxXmlDocument> {
    DocxXmlDocument::parse(&String::from_utf8_lossy(files.get(path)?)).ok()
}

fn serialize(doc: &DocxXmlDocument) -> Result<Vec<u8>, String> {
    doc.to_string()
        .map(String::into_bytes)
        .map_err(|error| format!("{error:?}"))
}

/// The stories besides the body: headers, footers and notes.
fn other_stories(files: &HashMap<String, Vec<u8>>) -> Vec<String> {
    let mut parts: Vec<String> = files
        .keys()
        .filter(|path| {
            let name = path.strip_prefix("word/").unwrap_or_default();
            !name.contains('/')
                && name.ends_with(".xml")
                && (name.starts_with("header")
                    || name.starts_with("footer")
                    || name == "footnotes.xml"
                    || name == "endnotes.xml")
        })
        .cloned()
        .collect();
    parts.sort();
    parts
}

fn root_mut(doc: &mut DocxXmlDocument) -> &mut XmlElement {
    let id = doc.root().id;
    doc.element_mut(id).expect("a parsed document has a root")
}

fn glossary(files: &HashMap<String, Vec<u8>>) -> HashMap<String, String> {
    let mut entries = HashMap::new();
    let Some(doc) = parse_part(files, "word/glossary/document.xml") else {
        return entries;
    };
    fn walk(element: &XmlElement, entries: &mut HashMap<String, String>) {
        if element.name == "w:docPart" {
            let name = scan::child_element(element, "w:docPartPr")
                .and_then(|pr| scan::child_element(pr, "w:name"))
                .and_then(|name| {
                    name.attributes
                        .iter()
                        .find(|attribute| attribute.name == "w:val")
                        .map(|attribute| attribute.value.clone())
                });
            if let (Some(name), Some(body)) = (name, scan::child_element(element, "w:docPartBody"))
            {
                let story = scan::scan_story(body);
                let text = story
                    .paragraphs
                    .iter()
                    .map(|paragraph| paragraph.text.as_str())
                    .collect::<Vec<_>>()
                    .join("\n");
                entries.insert(name.to_lowercase(), text);
            }
            return;
        }
        for child in &element.children {
            if let XmlNode::Element(child) = child {
                walk(child, entries);
            }
        }
    }
    walk(doc.root(), &mut entries);
    entries
}

fn document_data(
    doc: &WordDocument,
    files: &HashMap<String, Vec<u8>>,
    body: &Story,
) -> DocumentData {
    let mut data = DocumentData {
        properties: DocumentProperties::read(files),
        variables: properties::read_variables(files),
        glossary: glossary(files),
        sources: doc.citation_sources(),
        note_marks: [true, false]
            .into_iter()
            .flat_map(|footnote| {
                doc.note_marks_without_layout(footnote)
                    .into_iter()
                    .map(move |(id, mark)| ((footnote, id), mark))
            })
            .collect(),
        paragraph_numbers: paragraph_numbers::paragraph_numbers(doc),
        ..DocumentData::default()
    };
    if !data.sources.is_empty()
        || body.fields.iter().any(|field| {
            field
                .instruction_with(|_| String::new())
                .split_whitespace()
                .next()
                .is_some_and(|name| name.eq_ignore_ascii_case("BIBLIOGRAPHY"))
        })
    {
        data.citation_style = doc
            .bibliography_style()
            .map_or(Some(BibliographyStyle::Apa), |name| {
                BibliographyStyle::from_name(&name)
            });
        data.citation_order = citations::citation_order(doc, &data.sources);
    }
    let metrics = doc.document_text_metrics();
    data.words = metrics.words;
    data.characters = metrics.chars_no_space;
    data.characters_with_spaces = metrics.chars_with_space;
    if let Some(styles) = doc.styles_part.as_ref() {
        for style in styles.paragraph_style_definitions() {
            data.style_ids.insert(
                eval::normalize_style_name(&style.style_id),
                style.style_id.clone(),
            );
            if let Some(name) = &style.name {
                data.style_ids
                    .insert(eval::normalize_style_name(name), style.style_id.clone());
            }
            if let Some(level) = styles
                .resolve_paragraph_properties(&style.style_id)
                .and_then(|properties| properties.outline_level)
            {
                data.style_outline.insert(style.style_id.clone(), level);
            }
        }
    }
    data
}

/// Evaluates and writes one story's fields.
#[allow(clippy::too_many_arguments)]
fn update_story(
    root: &mut XmlElement,
    story: &Story,
    data: &DocumentData,
    env: &FieldEnvironment,
    kind: StoryKind,
    part: &str,
    page_of: &dyn Fn(usize) -> Option<usize>,
    selected: Option<&HashSet<usize>>,
    files: &mut HashMap<String, Vec<u8>>,
) -> Result<(usize, Vec<(String, String)>), String> {
    let mut evaluation = Evaluation::new(story, data, env, kind, part, page_of, selected);
    evaluation.run();
    let outcomes = std::mem::take(&mut evaluation.outcomes);
    let mut written = 0;
    let paragraphs = write::paragraph_paths(root);
    // Last first: a write only moves what follows it.
    for (index, outcome) in outcomes.into_iter().enumerate().rev() {
        let Some(Outcome {
            result,
            format,
            symbol_font,
        }) = outcome
        else {
            continue;
        };
        // A field inside the result of one rewritten here went with it.
        let field = &story.fields[index];
        if field.end.is_none() && field.simple.is_none() {
            continue;
        }
        if unchanged(field, &result) {
            continue;
        }
        // A text result is written within its paragraph: looked for in the
        // whole story, each field's runs cost a walk of all before them.
        let paragraph = story.paragraphs.get(field.paragraph).map(|p| p.id);
        let own = paragraph
            .filter(|_| {
                field.paragraph == field.end_paragraph && matches!(result, NewResult::Text(_))
            })
            .and_then(|id| paragraphs.get(&id))
            .filter(|path| write::at_path(root, path).map(|p| p.id) == paragraph)
            .cloned()
            .unwrap_or_default();
        let root = write::at_path_mut(root, &own).ok_or("field paragraph not found")?;
        let mut rpr = write::result_properties(root, field, format.char_format());
        if let Some((font, size)) = symbol_font {
            rpr = Some(symbol_properties(rpr, font.as_deref(), size));
        }
        let prepared = match &result {
            NewResult::Text(text) if format.merge_format() && field.result_runs.len() > 1 => {
                Some(write::merge_format_runs(root, field, text))
            }
            _ => None,
        };
        let result = match result {
            NewResult::Picture { bytes, name } => NewResult::Runs(vec![picture::picture_run(
                files,
                part,
                root,
                &bytes,
                &name,
                rpr.as_ref(),
            )?]),
            other => other,
        };
        write::write_result(root, field, result, rpr.as_ref(), prepared)?;
        written += 1;
    }
    Ok((written, evaluation.property_changes))
}

/// Whether two forms of a part differ at most in the attribute that keeps
/// space, which a result written again gives its text.
fn says_the_same(one: &[u8], other: &[u8]) -> bool {
    let bare = |xml: &[u8]| String::from_utf8_lossy(xml).replace(" xml:space=\"preserve\"", "");
    one == other || bare(one) == bare(other)
}

fn unchanged(field: &scan::ScannedField, result: &NewResult) -> bool {
    match result {
        NewResult::Text(text) => {
            *text == field.result_text && !field.result_runs.is_empty() && !text.is_empty()
        }
        _ => false,
    }
}

fn symbol_properties(rpr: Option<XmlElement>, font: Option<&str>, size: Option<f32>) -> XmlElement {
    let mut rpr = rpr.unwrap_or_else(|| XmlElement {
        id: XmlNodeId::new(0),
        name: "w:rPr".to_string(),
        attributes: Vec::new(),
        children: Vec::new(),
    });
    let element = |name: &str, attributes: Vec<(&str, String)>| {
        XmlNode::Element(XmlElement {
            id: XmlNodeId::new(0),
            name: name.to_string(),
            attributes: attributes
                .into_iter()
                .map(|(name, value)| crate::docx_xml::XmlAttribute {
                    name: name.to_string(),
                    value,
                })
                .collect(),
            children: Vec::new(),
        })
    };
    if let Some(font) = font {
        rpr.children
            .retain(|child| !matches!(child, XmlNode::Element(e) if e.name == "w:rFonts"));
        rpr.children.insert(
            0,
            element(
                "w:rFonts",
                vec![
                    ("w:ascii", font.to_string()),
                    ("w:hAnsi", font.to_string()),
                    ("w:eastAsia", font.to_string()),
                    ("w:cs", font.to_string()),
                ],
            ),
        );
    }
    if let Some(size) = size {
        rpr.children.retain(
            |child| !matches!(child, XmlNode::Element(e) if e.name == "w:sz" || e.name == "w:szCs"),
        );
        let half_points = ((size * 2.0).round() as u32).to_string();
        rpr.children
            .push(element("w:sz", vec![("w:val", half_points.clone())]));
        rpr.children
            .push(element("w:szCs", vec![("w:val", half_points)]));
    }
    rpr
}

/// The tables of contents (by their order) an update of `scope` makes
/// again: those not locked, all or the ones the selection touches.
pub(crate) fn tables_of_contents_in_scope(doc: &WordDocument, scope: FieldScope) -> Vec<usize> {
    doc.tables_of_contents()
        .iter()
        .enumerate()
        .filter(|(_, block)| match scope {
            FieldScope::Document => true,
            FieldScope::Selection(range) => {
                let (start, end) = range.normalized();
                block.start <= end.paragraph && start.paragraph <= block.end
            }
        })
        .filter(|(_, block)| !doc.is_field_block_locked(block))
        .map(|(index, _)| index)
        .collect()
}

/// Updates fields: every field of every story, or those the selection
/// touches. Returns how many results changed.
pub fn update_fields(
    doc: &mut WordDocument,
    scope: FieldScope,
    env: &FieldEnvironment,
) -> Result<usize, String> {
    update_fields_in_scope(doc, scope, env, None)
}

/// The page paragraph `index` of `story` starts on. A display equation is no
/// paragraph of the editor's, and takes the page of the one it follows.
fn page_of_paragraph(
    story: &scan::Story,
    index: usize,
    surfaces: &HashMap<XmlNodeId, usize>,
    env: &FieldEnvironment,
) -> Option<usize> {
    let through = story.paragraphs.get(..=index)?;
    let surface = through
        .iter()
        .rev()
        .find_map(|paragraph| surfaces.get(&paragraph.id))?;
    env.paragraph_pages.get(surface).copied()
}

/// The fields among `selected` (all, without it) that show a page's number or
/// how many pages there are.
fn page_fields(story: &Story, selected: Option<&HashSet<usize>>) -> HashSet<usize> {
    let shown = |index: &usize| {
        let field = &story.fields[*index];
        !matches!(field.parent, Some((_, Role::Operand)))
            && selected.is_none_or(|selected| selected.contains(index))
            && code_reads_pages(&field.instruction_with(|_| String::new()))
    };
    let fields: Vec<usize> = (0..story.fields.len()).filter(shown).collect();
    with_operands(story, &fields)
}

/// How many references to references one update follows.
const REFERENCE_PASSES: usize = 4;

fn update_fields_in_scope(
    doc: &mut WordDocument,
    scope: FieldScope,
    env: &FieldEnvironment,
    edited_field: Option<usize>,
) -> Result<usize, String> {
    let mut files = doc.working_files()?;
    let mut body = match doc.raw_document.clone() {
        Some(raw) => raw,
        None => parse_part(&files, "word/document.xml").ok_or("the document has no body")?,
    };
    let unchanged_body = serialize(&body)?;
    let story = scan::scan_document(body.root());
    let data = document_data(doc, &files, &story);
    let mut surfaces = HashMap::new();
    for index in 0..doc.paragraph_count() {
        if let Some(id) = doc.paragraph(index).and_then(|paragraph| paragraph.node_id) {
            surfaces.insert(id, index);
        }
    }
    let page_of_story =
        |story: &scan::Story, paragraph: usize| page_of_paragraph(story, paragraph, &surfaces, env);
    let page_of = |paragraph: usize| page_of_story(&story, paragraph);
    let selected = match scope {
        FieldScope::Document => None,
        FieldScope::Selection(range) => {
            let top = edited_field
                .map(|index| vec![index])
                .unwrap_or_else(|| selected_fields(doc, &story, range));
            Some(with_operands(&story, &top))
        }
    };
    let selected = match env.update {
        FieldUpdate::PageNumbers => Some(page_fields(&story, selected.as_ref())),
        _ => selected,
    };
    let mut block_indices = HashMap::<String, usize>::new();
    // An index's entry shows its page as the layout labels it.
    let entry_page = |paragraph: usize| {
        let page = *env.paragraph_pages.get(&paragraph)?;
        let label = env.page_labels.get(page.checked_sub(1)?);
        Some((
            page,
            label.map_or_else(|| page.to_string(), |label| label.text.clone()),
        ))
    };
    // Fields whose result is made as a block, not from the evaluator.
    let mut generated = HashSet::new();
    let block_targets: Vec<(String, usize, Option<Vec<FieldBlockLine>>)> = doc
        .field_blocks()
        .iter()
        .filter_map(|block| {
            let name = block.name();
            if !matches!(name.as_str(), "TOC" | "BIBLIOGRAPHY" | "INDEX" | "TOA") {
                return None;
            }
            let next = block_indices.entry(name.clone()).or_default();
            let index = *next;
            *next += 1;
            let stays = match env.update {
                FieldUpdate::All => false,
                FieldUpdate::TablePageNumbers => name == "TOC",
                FieldUpdate::PageNumbers => matches!(name.as_str(), "TOC" | "BIBLIOGRAPHY"),
            };
            if stays {
                return None;
            }
            if name == "BIBLIOGRAPHY"
                && (data.citation_style.is_none()
                    || !citations::supported_bibliography(&block.instruction))
            {
                return None;
            }
            let indexed = matches!(name.as_str(), "INDEX" | "TOA");
            if indexed && !index::generates(&block.instruction) {
                return None;
            }
            if !matches!(doc.validate_field_block(block), Ok(false)) {
                return None;
            }
            let field = story.fields.iter().enumerate().find_map(|(index, field)| {
                (field.parent.is_none()
                    && !field.locked
                    && selected
                        .as_ref()
                        .is_none_or(|selected| selected.contains(&index))
                    && story
                        .paragraphs
                        .get(field.paragraph)
                        .and_then(|paragraph| surfaces.get(&paragraph.id))
                        == Some(&block.start)
                    && field.instruction_with(|_| String::new()).trim() == block.instruction)
                    .then_some(index)
            })?;
            if !indexed {
                return Some((name, index, None));
            }
            let unlaid = std::cell::Cell::new(false);
            let lines =
                index::generated_lines(doc, &block.instruction, env.japanese, &|paragraph| {
                    let page = entry_page(paragraph);
                    unlaid.set(unlaid.get() || page.is_none());
                    page
                })?;
            generated.insert(field);
            // An entry past the pages the layout finished has no number:
            // the result stays as it is.
            (!(unlaid.get() && env.page_labels_from_layout)).then_some((name, index, Some(lines)))
        })
        .collect();
    let selected = if generated.is_empty() {
        selected
    } else {
        Some(
            (0..story.fields.len())
                .filter(|index| {
                    selected
                        .as_ref()
                        .is_none_or(|selected| selected.contains(index))
                        && !generated.contains(index)
                })
                .collect(),
        )
    };
    let (mut written, mut changes) = update_story(
        root_mut(&mut body),
        &story,
        &data,
        env,
        StoryKind::Body,
        "word/document.xml",
        &page_of,
        selected.as_ref(),
        &mut files,
    )?;
    if edited_field.is_none() && written > 0 {
        // A REF above what it names (図 2 further down) was evaluated with
        // that text as it was; it reads the text just written.
        for _ in 0..REFERENCE_PASSES {
            body.rebuild_index();
            let count = story.fields.len();
            let story = scan::scan_document(body.root());
            // The selected ones are told by their order.
            if selected.is_some() && story.fields.len() != count {
                break;
            }
            let references: HashSet<usize> = story
                .fields
                .iter()
                .enumerate()
                .filter(|(index, _)| {
                    (selected.as_ref()).is_none_or(|selected| selected.contains(index))
                })
                .filter(|(_, field)| field.parent.is_none() && !field.locked)
                .filter(|(_, field)| {
                    let instruction = field.instruction_with(|_| String::new());
                    let mut words = instruction.split_whitespace();
                    // What SET and ASK assign was read in document order.
                    words
                        .next()
                        .is_some_and(|name| name.eq_ignore_ascii_case("REF"))
                        && words.next().is_some_and(|name| {
                            story
                                .bookmarks
                                .get(&name.trim_matches('"').to_lowercase())
                                .is_some_and(|bookmark| bookmark.assignment.is_none())
                        })
                })
                .map(|(index, _)| index)
                .collect();
            if references.is_empty() {
                break;
            }
            let page_of = |paragraph: usize| page_of_story(&story, paragraph);
            let (again, _) = update_story(
                root_mut(&mut body),
                &story,
                &data,
                env,
                StoryKind::Body,
                "word/document.xml",
                &page_of,
                Some(&references),
                &mut files,
            )?;
            if again == 0 {
                break;
            }
        }
    }
    if written > 0 {
        body.rebuild_index();
        let updated = serialize(&body)?;
        // A result written again as it was (SET's bookmark) changes nothing.
        if says_the_same(&updated, &unchanged_body) {
            written = 0;
        } else {
            files.insert("word/document.xml".to_string(), updated);
        }
    }
    let other_parts: Vec<(String, Option<HashSet<usize>>)> = match scope {
        FieldScope::Document => (other_stories(&files).into_iter())
            .map(|part| (part, None))
            .collect(),
        FieldScope::Selection(_) if edited_field.is_some() => Vec::new(),
        FieldScope::Selection(range) => (selected_note_fields(doc, range).into_iter())
            .map(|notes| {
                let fields = with_operands(&notes.story, &notes.fields);
                (notes.part, Some(fields))
            })
            .collect(),
    };
    if !other_parts.is_empty() {
        let mut header_data = data.clone();
        let body_story = scan::scan_document(body.root());
        header_data.body = Some(eval::BodyStory {
            pages: (0..body_story.paragraphs.len())
                .map(|paragraph| page_of_story(&body_story, paragraph))
                .collect(),
            story: body_story,
        });
        for (part, selected) in other_parts {
            let Some(mut doc_part) = parse_part(&files, &part) else {
                continue;
            };
            let part_story = scan::scan_story(doc_part.root());
            if part_story.fields.is_empty() {
                continue;
            }
            let selected = match env.update {
                FieldUpdate::PageNumbers => Some(page_fields(&part_story, selected.as_ref())),
                _ => selected,
            };
            let unchanged_part = serialize(&doc_part)?;
            let kind = if part.contains("notes") {
                StoryKind::Notes
            } else {
                StoryKind::HeaderFooter
            };
            let no_pages = |_: usize| None;
            let (count, part_changes) = update_story(
                root_mut(&mut doc_part),
                &part_story,
                &header_data,
                env,
                kind,
                &part,
                &no_pages,
                selected.as_ref(),
                &mut files,
            )?;
            if count > 0 {
                doc_part.rebuild_index();
                let updated = serialize(&doc_part)?;
                if !says_the_same(&updated, &unchanged_part) {
                    files.insert(part.clone(), updated);
                    written += count;
                }
            }
            changes.extend(part_changes);
        }
    }
    if !changes.is_empty() {
        let mut properties = data.properties.clone();
        for (field, value) in &changes {
            properties.set_by_field_name(field, value);
        }
        properties.write(&mut files)?;
    }
    if written == 0 && changes.is_empty() && block_targets.is_empty() {
        return Ok(0);
    }
    // An entry whose page number was written since has its text without the
    // attribute that a new one gives every text.
    let body_xml = |doc: &WordDocument| {
        let xml = doc.raw_document.as_ref()?.to_string().ok()?;
        Some(xml.replace(r#" xml:space="preserve""#, ""))
    };
    // With only blocks to make again, they can come out as they were.
    let before = if written > 0 || !changes.is_empty() {
        replace_with_inserted(doc, files, None)?;
        written = written.max(1);
        None
    } else {
        body_xml(doc)
    };
    let has_bibliography = block_targets
        .iter()
        .any(|(name, _, _)| name == "BIBLIOGRAPHY");
    let mut bibliography_lines = if has_bibliography {
        data.citation_style
            .map(|style| citations::bibliography_lines(doc, style))
            .unwrap_or_default()
    } else {
        Vec::new()
    };
    if has_bibliography && bibliography_lines.is_empty() {
        bibliography_lines.push(FieldBlockLine {
            text: if env.japanese {
                "現在の文書には資料文献がありません。"
            } else {
                "There are no sources in the current document."
            }
            .into(),
            ..FieldBlockLine::default()
        });
    }
    // Regenerate the last block first; paragraph growth then leaves the
    // earlier blocks, including interleaved TOCs and bibliographies, stable.
    //
    // Each regenerated block, as (start, end after, paragraphs before), the
    // latest (earliest in the document) last: what maps a paragraph back to
    // the layout's numbering, for a table's page numbers.
    let mut regenerated: Vec<(usize, usize, usize)> = Vec::new();
    for (name, index, lines) in block_targets.into_iter().rev() {
        let blocks_named = |doc: &WordDocument| {
            doc.field_blocks()
                .into_iter()
                .filter(|block| block.name() == name)
                .nth(index)
        };
        let before = blocks_named(doc);
        if name == "TOC" {
            // An entry whose page the layout did not reach keeps the number
            // it had, as a PAGEREF does.
            let previous = if env.page_labels_from_layout {
                toc::toc_page_results_at(doc, index)
            } else {
                HashMap::new()
            };
            let paragraphs = doc.paragraph_count();
            doc.update_table_of_contents_at(index)?;
            if env.page_labels_from_layout {
                let added = doc.paragraph_count() as isize - paragraphs as isize;
                let rebuilt = &regenerated;
                // The rebuilt entries' PAGEREFs get the number their
                // heading's page displays at the last layout, as 目次の更新
                // writes them, rather than the generated placeholders.
                toc::label_rebuilt_toc(doc, index, added, &previous, |paragraph| {
                    let paragraph = paragraph_in_layout(paragraph, rebuilt)?;
                    let page = env.paragraph_pages.get(&paragraph)?;
                    env.page_labels
                        .get(page.checked_sub(1)?)
                        .map(|label| label.text.clone())
                })?;
            }
        } else if let Some(lines) = &lines {
            let block = before.clone().ok_or("the index is unavailable")?;
            doc.replace_field_block(&block, &block.instruction, lines)?;
        } else {
            let block = before.clone().ok_or("the bibliography is unavailable")?;
            citations::replace_bibliography(doc, &block, &bibliography_lines)?;
        }
        if let (Some(before), Some(after)) = (before, blocks_named(doc)) {
            regenerated.push((after.start, after.end, before.end + 1 - before.start));
        }
        written += 1;
    }
    if before.is_some() && before == body_xml(doc) {
        return Ok(0);
    }
    Ok(written)
}

/// Whether a field code (its nested fields too) reads what only a layout
/// knows — a page's number, the page count, a table's or an index's page
/// numbers — so that inserting or editing it lays the document out
/// through its end first. Matches words of the code, so a false positive
/// (a `DOCPROPERTY` named "Page") only costs that layout.
pub fn code_reads_pages(code: &str) -> bool {
    code.split(|character: char| !character.is_ascii_alphanumeric())
        .any(|word| {
            [
                "PAGE",
                "PAGEREF",
                "NUMPAGES",
                "SECTIONPAGES",
                // DOCPROPERTY Pages, INFO NumPages.
                "PAGES",
                "TOC",
                "INDEX",
                "TOA",
            ]
            .iter()
            .any(|name| word.eq_ignore_ascii_case(name))
        })
}

/// Where `paragraph` was at the last layout, after the blocks in
/// `regenerated` (see [`update_fields_in_scope`]) were made again: `None`
/// for a new line of a regenerated block. Its last paragraph can be the
/// document's own, holding the field's end alone.
fn paragraph_in_layout(
    mut paragraph: usize,
    regenerated: &[(usize, usize, usize)],
) -> Option<usize> {
    for &(start, end, removed) in regenerated.iter().rev() {
        if paragraph < start {
            return Some(paragraph);
        }
        if paragraph < end {
            return None;
        }
        paragraph = paragraph + removed - (end + 1 - start);
    }
    Some(paragraph)
}

/// The prompts ASK and FILLIN fields in scope will show, in order.
pub fn field_prompts(doc: &WordDocument, scope: FieldScope) -> Vec<FieldPrompt> {
    let mut prompts = Vec::new();
    let Ok(files) = doc.working_files() else {
        return prompts;
    };
    let body = doc
        .raw_document
        .clone()
        .or_else(|| parse_part(&files, "word/document.xml"));
    let Some(body) = body else {
        return prompts;
    };
    let story = scan::scan_document(body.root());
    let mut stories = vec![("word/document.xml".to_string(), story, None)];
    match scope {
        FieldScope::Document => {
            for part in other_stories(&files) {
                if let Some(part_doc) = parse_part(&files, &part) {
                    stories.push((part.clone(), scan::scan_story(part_doc.root()), None));
                }
            }
        }
        FieldScope::Selection(range) => {
            let (_, story, selected) = &mut stories[0];
            let top = selected_fields(doc, story, range);
            *selected = Some(with_operands(story, &top));
            stories.extend(selected_note_fields(doc, range).into_iter().map(|notes| {
                let fields = with_operands(&notes.story, &notes.fields);
                (notes.part, notes.story, Some(fields))
            }));
        }
    }
    for (part, story, selected) in &stories {
        for (index, field) in story.fields.iter().enumerate() {
            if field.locked {
                continue;
            }
            if selected.as_ref().is_some_and(|s| !s.contains(&index)) {
                continue;
            }
            let instruction =
                field.instruction_with(|child| story.fields[child].result_text.clone());
            let Some(code) = FieldCode::parse(&instruction) else {
                continue;
            };
            let (bookmark, prompt) = match code.name.as_str() {
                "ASK" => (code.operand(0).map(str::to_string), code.operand(1)),
                "FILLIN" => (None, code.operand(0)),
                _ => continue,
            };
            prompts.push(FieldPrompt {
                key: Evaluation::prompt_key(part, index),
                field: code.name.clone(),
                prompt: prompt.unwrap_or_default().to_string(),
                default: code
                    .switch_value("d")
                    .map(str::to_string)
                    .unwrap_or_else(|| field.result_text.clone()),
                bookmark,
            });
        }
    }
    prompts
}

/// Applies `edit` to the fields in scope of every story it reaches, and
/// reloads. Returns how many fields it changed.
fn edit_fields(
    doc: &mut WordDocument,
    scope: FieldScope,
    mut edit: impl FnMut(&mut XmlElement, &scan::ScannedField, usize) -> Result<bool, String>,
) -> Result<usize, String> {
    let mut files = doc.working_files()?;
    let mut body = doc
        .raw_document
        .clone()
        .or_else(|| parse_part(&files, "word/document.xml"))
        .ok_or("the document has no body")?;
    let story = scan::scan_document(body.root());
    let targets: Vec<usize> = match scope {
        FieldScope::Document => (0..story.fields.len()).collect(),
        FieldScope::Selection(range) => {
            let top = selected_fields(doc, &story, range);
            // Fields inside a selected field's result go with it.
            let mut targets: Vec<usize> = (0..story.fields.len())
                .filter(|&index| {
                    top.contains(&index)
                        || top.iter().any(|&outer| story.in_result_of(index, outer))
                })
                .collect();
            targets.sort_unstable();
            targets
        }
    };
    let mut changed = 0;
    {
        let root = root_mut(&mut body);
        for &index in targets.iter().rev() {
            if matches!(story.fields[index].parent, Some((_, Role::Operand))) {
                continue;
            }
            if edit(root, &story.fields[index], index)? {
                changed += 1;
            }
        }
    }
    if changed > 0 {
        body.rebuild_index();
        files.insert("word/document.xml".to_string(), serialize(&body)?);
    }
    if scope == FieldScope::Document {
        for part in other_stories(&files) {
            let Some(mut part_doc) = parse_part(&files, &part) else {
                continue;
            };
            let part_story = scan::scan_story(part_doc.root());
            let mut part_changed = 0;
            {
                let root = root_mut(&mut part_doc);
                for (index, field) in part_story.fields.iter().enumerate().rev() {
                    if matches!(field.parent, Some((_, Role::Operand))) {
                        continue;
                    }
                    if edit(root, field, index)? {
                        part_changed += 1;
                    }
                }
            }
            if part_changed > 0 {
                part_doc.rebuild_index();
                files.insert(part.clone(), serialize(&part_doc)?);
                changed += part_changed;
            }
        }
    }
    if changed > 0 {
        doc.replace_files(files)?;
    }
    Ok(changed)
}

/// Locks (⌘F11) or unlocks (⌘⇧F11) the fields in scope.
pub fn set_fields_locked(
    doc: &mut WordDocument,
    scope: FieldScope,
    locked: bool,
) -> Result<usize, String> {
    edit_fields(doc, scope, |root, field, _| {
        if field.locked == locked {
            return Ok(false);
        }
        Ok(write::set_locked(root, field, locked))
    })
}

/// Replaces the fields in scope with their results (⌘⇧F9).
pub fn unlink_fields(doc: &mut WordDocument, scope: FieldScope) -> Result<usize, String> {
    edit_fields(doc, scope, |root, field, _| {
        write::unlink(root, field)?;
        Ok(true)
    })
}

/// XML 1.0's Char production. Rust chars already exclude surrogates.
/// https://www.w3.org/TR/xml/#charsets
fn is_xml_character(character: char) -> bool {
    !matches!(
        character,
        '\u{0}'..='\u{8}' | '\u{b}' | '\u{c}' | '\u{e}'..='\u{1f}' | '\u{fffe}' | '\u{ffff}'
    )
}

/// A single balanced outer pair is optional. A nested field at the end of
/// an unwrapped instruction must retain its closing brace.
pub(crate) fn unwrapped_code(code: &str) -> Result<&str, String> {
    let code = code.trim();
    let mut depth = 0usize;
    let mut outer_end = None;
    let mut quoted = false;
    let mut chars = code.char_indices().peekable();
    while let Some((index, character)) = chars.next() {
        if !is_xml_character(character) {
            return Err("the field code contains a character XML cannot carry".to_string());
        }
        match character {
            '\\' if quoted && chars.peek().is_some_and(|(_, c)| *c == '"') => {
                chars.next();
            }
            '"' => quoted = !quoted,
            '{' if !quoted => depth += 1,
            '}' if !quoted => {
                depth = depth
                    .checked_sub(1)
                    .ok_or("unbalanced braces in field code")?;
                if depth == 0 && outer_end.is_none() {
                    outer_end = Some(index);
                }
            }
            _ => {}
        }
    }
    if depth != 0 {
        return Err("unbalanced braces in field code".to_string());
    }
    Ok(
        if code.starts_with('{') && outer_end == Some(code.len() - 1) {
            code[1..code.len() - 1].trim()
        } else {
            code
        },
    )
}

/// Replaces the code of the field at the selection and updates it.
pub fn edit_field_code(
    doc: &mut WordDocument,
    range: SelectionRange,
    code: &str,
    env: &FieldEnvironment,
) -> Result<(), String> {
    let code = unwrapped_code(code)?;
    if code.is_empty() {
        return Err("the field code is empty".to_string());
    }
    let mut edited_field = None;
    let changed = edit_fields(doc, FieldScope::Selection(range), |root, field, index| {
        if edited_field.is_some() {
            return Ok(false);
        }
        write::replace_code(root, field, code)?;
        edited_field = Some(index);
        Ok(true)
    })?;
    if changed == 0 {
        return Err("there is no field at the selection".to_string());
    }
    // Changing from an editable result to a computed field can change model
    // offsets. Its preorder index survives replacing its own instruction and
    // operands, so update that field rather than reinterpreting the old caret.
    update_fields_in_scope(doc, FieldScope::Selection(range), env, edited_field)?;
    Ok(())
}

const PLACEHOLDER: &str = "\u{E000}jade-field\u{E001}";

fn insertion_placeholder(doc: &mut WordDocument) -> Result<String, String> {
    doc.ensure_roundtrip_xml()
        .map_err(|error| error.to_string())?;
    fn collect(element: &XmlElement, text: &mut String) {
        for child in &element.children {
            match child {
                XmlNode::Element(child) => collect(child, text),
                XmlNode::Text(value) => text.push_str(value),
                _ => {}
            }
        }
    }
    // Inspect the live tree, including computed results and text split over
    // runs, without another package export. Insertion edits the body before
    // searching the auxiliary stories.
    let mut text = String::new();
    if let Some(raw) = &doc.raw_document {
        collect(raw.root(), &mut text);
    }
    let mut placeholder = PLACEHOLDER.to_string();
    let mut suffix = 0usize;
    while text.contains(&placeholder) {
        placeholder = format!("{PLACEHOLDER}{suffix}");
        suffix += 1;
    }
    Ok(placeholder)
}

/// Inserts a field with `code` (nested fields in `{ }`) at the selection,
/// replacing what it selects, and evaluates it. Returns where the caret
/// goes: after the field.
pub fn insert_field(
    doc: &mut WordDocument,
    selection: &mut Option<SelectionRange>,
    code: &str,
    env: &FieldEnvironment,
) -> Result<(), String> {
    let code = unwrapped_code(code)?.to_string();
    if code.is_empty() {
        return Err("the field code is empty".to_string());
    }
    let range = selection.ok_or("there is no insertion point")?;
    let (start, _) = ordered(range);
    let placeholder = insertion_placeholder(doc)?;
    {
        let mut insert = crate::commands::inline_objects::DeleteInlineObjectsCommand::replacing(
            doc,
            range,
            placeholder.clone(),
        );
        let mut ctx = CommandContext::new(doc, selection);
        insert
            .apply(&mut ctx)
            .map_err(|error| format!("{error:?}"))?;
    }
    let mut files = doc.working_files()?;
    let mut parts = vec!["word/document.xml".to_string()];
    parts.extend(other_stories(&files));
    let mut inserted = None;
    for part in parts {
        if !files
            .get(&part)
            .is_some_and(|bytes| String::from_utf8_lossy(bytes).contains(&placeholder))
        {
            continue;
        }
        // The body's live tree keeps the ids the model's paragraphs have,
        // which page lookup goes through.
        let part_doc = if part == "word/document.xml" {
            doc.raw_document
                .clone()
                .or_else(|| parse_part(&files, &part))
        } else {
            parse_part(&files, &part)
        };
        let Some(mut part_doc) = part_doc else {
            continue;
        };
        let new_field = place_field(root_mut(&mut part_doc), &code, &placeholder)?;
        part_doc.rebuild_index();
        // Evaluate the new field where it now stands.
        let story = if part == "word/document.xml" {
            scan::scan_document(part_doc.root())
        } else {
            scan::scan_story(part_doc.root())
        };
        let index = story
            .fields
            .iter()
            .position(|field| field.begin.is_some_and(|marker| marker.run == new_field))
            .ok_or("the new field was not found")?;
        let mut data = document_data(doc, &files, &story);
        let selected = with_operands(&story, &[index]);
        let kind = if part == "word/document.xml" {
            StoryKind::Body
        } else {
            StoryKind::Notes
        };
        let no_pages = |_: usize| None;
        let surfaces: HashMap<XmlNodeId, usize> = (0..doc.paragraph_count())
            .filter_map(|surface| {
                doc.paragraph(surface)
                    .and_then(|paragraph| paragraph.node_id)
                    .map(|id| (id, surface))
            })
            .collect();
        let body_pages = |paragraph: usize| page_of_paragraph(&story, paragraph, &surfaces, env);
        if kind == StoryKind::Notes {
            data.body = doc.raw_document.as_ref().map(|raw| {
                let story = scan::scan_document(raw.root());
                eval::BodyStory {
                    pages: (0..story.paragraphs.len())
                        .map(|paragraph| page_of_paragraph(&story, paragraph, &surfaces, env))
                        .collect(),
                    story,
                }
            });
        }
        let page_of: &dyn Fn(usize) -> Option<usize> = if kind == StoryKind::Body {
            &body_pages
        } else {
            &no_pages
        };
        let (_, changes) = update_story(
            root_mut(&mut part_doc),
            &story,
            &data,
            env,
            kind,
            &part,
            page_of,
            Some(&selected),
            &mut files,
        )?;
        part_doc.rebuild_index();
        let result = scan::scan_story(part_doc.root());
        let result_text = result
            .fields
            .iter()
            .find(|field| field.begin.is_some_and(|marker| marker.run == new_field))
            .map(|field| field.result_text.clone())
            .unwrap_or_default();
        files.insert(part.clone(), serialize(&part_doc)?);
        if !changes.is_empty() {
            let mut properties = data.properties.clone();
            for (field, value) in &changes {
                properties.set_by_field_name(field, value);
            }
            properties.write(&mut files)?;
        }
        inserted = Some(result_text);
        break;
    }
    let result_text = inserted.ok_or("the insertion point was not found")?;
    replace_with_inserted(doc, files, Some((start, &result_text)))?;
    let caret = TextPosition::new(start.paragraph, start.offset + result_text.len());
    let caret = doc.clamp_rendered_text_position(caret).unwrap_or(start);
    *selection = Some(SelectionRange::collapsed(caret));
    Ok(())
}

/// Replaces the placeholder text in a run with a new field. Returns the id
/// the field's begin run will have once the tree is reindexed — a
/// placeholder id, so the caller finds it by the run it splits.
fn place_field(root: &mut XmlElement, code: &str, placeholder: &str) -> Result<XmlNodeId, String> {
    fn find(element: &XmlElement, path: &mut Vec<usize>, placeholder: &str) -> bool {
        for (index, child) in element.children.iter().enumerate() {
            let XmlNode::Element(child) = child else {
                continue;
            };
            path.push(index);
            if child.name == "w:r"
                && child.children.iter().any(|node| {
                    matches!(node, XmlNode::Element(t) if t.name == "w:t" && t.children.iter().any(|text| matches!(text, XmlNode::Text(text) if text.contains(placeholder))))
                })
            {
                return true;
            }
            if find(child, path, placeholder) {
                return true;
            }
            path.pop();
        }
        false
    }
    let mut path = Vec::new();
    if !find(root, &mut path, placeholder) {
        return Err("the insertion point was not found".to_string());
    }
    // Give the begin run a real id now so the caller can find the field;
    // the rest get theirs when the tree is reindexed, after it.
    fn max_id(element: &XmlElement) -> u32 {
        element
            .children
            .iter()
            .filter_map(|child| match child {
                XmlNode::Element(child) => Some(max_id(child)),
                _ => None,
            })
            .fold(element.id.raw(), u32::max)
    }
    let begin_id = XmlNodeId::new(max_id(root) + 1);
    let (parent_path, index) = path.split_at(path.len() - 1);
    let parent = write::at_path_mut(root, parent_path).ok_or("insertion run lost")?;
    let XmlNode::Element(run) = parent.children.remove(index[0]) else {
        return Err("insertion run lost".to_string());
    };
    let rpr = write::run_properties(&run).cloned();
    let mut before = run.clone();
    before.children.clear();
    let mut after = write::fresh_copy(&run);
    after.children.clear();
    if let Some(rpr) = &rpr {
        before
            .children
            .push(XmlNode::Element(write::fresh_copy(rpr)));
        after
            .children
            .push(XmlNode::Element(write::fresh_copy(rpr)));
    }
    let mut found = false;
    for child in run.children {
        if matches!(&child, XmlNode::Element(element) if element.name == "w:rPr") {
            continue;
        }
        if !found {
            if let XmlNode::Element(element) = &child {
                if element.name == "w:t" {
                    if let Some((prefix, suffix)) = element.children.iter().find_map(|node| {
                        if let XmlNode::Text(text) = node {
                            text.split_once(placeholder)
                        } else {
                            None
                        }
                    }) {
                        // Split only the insertion text. Other run children,
                        // including tabs, breaks and drawings, stay in order.
                        for (side, text) in [(&mut before, prefix), (&mut after, suffix)] {
                            side.children.extend(
                                write::text_runs(text, None)
                                    .into_iter()
                                    .flat_map(|run| run.children),
                            );
                        }
                        found = true;
                        continue;
                    }
                }
            }
        }
        if found {
            after.children.push(child);
        } else {
            before.children.push(child);
        }
    }
    if !found {
        return Err("insertion text lost".to_string());
    }
    let has_content = |run: &XmlElement| {
        run.children
            .iter()
            .any(|child| !matches!(child, XmlNode::Element(element) if element.name == "w:rPr"))
    };
    let mut runs = Vec::new();
    if has_content(&before) {
        runs.push(before);
    }
    let mut field = write::field_runs(code, "", rpr.as_ref());
    field[0].id = begin_id;
    runs.extend(field);
    if has_content(&after) {
        runs.push(after);
    }
    parent
        .children
        .splice(index[0]..index[0], runs.into_iter().map(XmlNode::Element));
    Ok(begin_id)
}

/// The document's properties, standard and custom.
pub fn document_properties(doc: &WordDocument) -> DocumentProperties {
    doc.working_files()
        .map(|files| DocumentProperties::read(&files))
        .unwrap_or_default()
}

/// Replaces the document's properties.
pub fn set_document_properties(
    doc: &mut WordDocument,
    properties: &DocumentProperties,
) -> Result<(), String> {
    let mut files = doc.working_files()?;
    properties.write(&mut files)?;
    doc.replace_files(files)
}

/// The document variables (`w:docVars`), in order.
pub fn document_variables(doc: &WordDocument) -> Vec<(String, String)> {
    doc.working_files()
        .map(|files| properties::read_variables(&files))
        .unwrap_or_default()
}

/// Replaces the document variables.
pub fn set_document_variables(
    doc: &mut WordDocument,
    variables: &[(String, String)],
) -> Result<(), String> {
    let mut files = doc.working_files()?;
    properties::write_variables(&mut files, variables)?;
    doc.replace_files(files)
}

/// Gives whether it changed the document.
type FieldOperation =
    Box<dyn FnOnce(&mut WordDocument, &mut Option<SelectionRange>) -> Result<bool, String>>;

/// A field edit as one undo step. The operation runs once; undo and redo
/// exchange the document with the state on the other side of the edit.
pub struct FieldCommand {
    name: &'static str,
    operation: Option<FieldOperation>,
    other: Option<Box<WordDocumentSnapshot>>,
    selection_before: Option<SelectionRange>,
    selection_after: Option<SelectionRange>,
}

impl FieldCommand {
    pub fn new(
        name: &'static str,
        operation: impl FnOnce(&mut WordDocument, &mut Option<SelectionRange>) -> Result<(), String>
            + 'static,
    ) -> Self {
        Self {
            name,
            operation: Some(Box::new(move |doc, selection| {
                operation(doc, selection).map(|()| true)
            })),
            other: None,
            selection_before: None,
            selection_after: None,
        }
    }

    /// F9: updates the fields in scope. No step when that changes nothing.
    pub fn update(scope: FieldScope, env: FieldEnvironment) -> Self {
        Self {
            name: "update_fields",
            operation: Some(Box::new(move |doc, selection| {
                let kept = *selection;
                let before = doc.field_blocks();
                let changed = update_fields(doc, scope, &env)? > 0;
                *selection = kept
                    .map(|range| moved_with_blocks(range, &before, &doc.field_blocks()))
                    .and_then(|range| clamp_range(doc, range));
                Ok(changed)
            })),
            other: None,
            selection_before: None,
            selection_after: None,
        }
    }

    /// ⌘F11 / ⌘⇧F11.
    pub fn lock(scope: FieldScope, locked: bool) -> Self {
        Self::new(
            if locked {
                "lock_fields"
            } else {
                "unlock_fields"
            },
            move |doc, selection| {
                let kept = *selection;
                set_fields_locked(doc, scope, locked)?;
                *selection = kept.and_then(|range| clamp_range(doc, range));
                Ok(())
            },
        )
    }

    /// ⌘⇧F9.
    pub fn unlink(scope: FieldScope) -> Self {
        Self::new("unlink_fields", move |doc, selection| {
            let kept = *selection;
            unlink_fields(doc, scope)?;
            *selection = kept.and_then(|range| clamp_range(doc, range));
            Ok(())
        })
    }

    /// 挿入 › フィールド.
    pub fn insert(code: String, env: FieldEnvironment) -> Self {
        Self::new("insert_field_code", move |doc, selection| {
            insert_field(doc, selection, &code, &env)
        })
    }

    /// フィールドの編集.
    pub fn edit(range: SelectionRange, code: String, env: FieldEnvironment) -> Self {
        Self::new("edit_field_code", move |doc, selection| {
            edit_field_code(doc, range, &code, &env)?;
            *selection = clamp_range(doc, range);
            Ok(())
        })
    }

    /// プロパティ.
    pub fn properties(properties: DocumentProperties) -> Self {
        Self::new("set_document_properties", move |doc, selection| {
            let kept = *selection;
            set_document_properties(doc, &properties)?;
            *selection = kept.and_then(|range| clamp_range(doc, range));
            Ok(())
        })
    }

    /// Document variables.
    pub fn variables(variables: Vec<(String, String)>) -> Self {
        Self::new("set_document_variables", move |doc, selection| {
            let kept = *selection;
            set_document_variables(doc, &variables)?;
            *selection = kept.and_then(|range| clamp_range(doc, range));
            Ok(())
        })
    }
}

/// Where `range` is once the blocks `before` were made again as `after`,
/// with other numbers of lines.
fn moved_with_blocks(
    range: SelectionRange,
    before: &[FieldBlock],
    after: &[FieldBlock],
) -> SelectionRange {
    if before.len() != after.len() {
        return range;
    }
    let moved = |mut position: TextPosition| {
        let nearest = (before.iter().zip(after))
            .take_while(|(block, _)| block.start <= position.paragraph)
            .last();
        if let Some((before, after)) = nearest {
            // The end is the paragraph the field ends in, often one after
            // its lines.
            position.paragraph =
                if position.paragraph >= before.end && position.paragraph > before.start {
                    position.paragraph - before.end + after.end
                } else {
                    (position.paragraph - before.start + after.start).min(after.end)
                };
        }
        position
    };
    SelectionRange::new(moved(range.anchor), moved(range.focus))
}

fn clamp_range(doc: &WordDocument, range: SelectionRange) -> Option<SelectionRange> {
    let last = doc.paragraph_count().checked_sub(1)?;
    let clamp = |position: TextPosition| {
        let position = TextPosition::new(position.paragraph.min(last), position.offset);
        doc.clamp_rendered_text_position(position)
            .unwrap_or(position)
    };
    Some(SelectionRange::new(clamp(range.anchor), clamp(range.focus)))
}

impl Command for FieldCommand {
    fn name(&self) -> &'static str {
        self.name
    }

    fn apply(&mut self, ctx: &mut CommandContext<'_>) -> CommandResult<()> {
        let Some(operation) = self.operation.take() else {
            crate::commands::exchange_snapshot(&mut self.other, ctx)?;
            *ctx.selection = self.selection_after;
            return Ok(());
        };
        let before = ctx
            .document
            .snapshot_for_replacement()
            .ok_or(CommandError::DocumentUnavailable)?;
        self.selection_before = *ctx.selection;
        let outcome = operation(ctx.document, ctx.selection);
        if !matches!(outcome, Ok(true)) {
            ctx.document.restore_snapshot(before);
            *ctx.selection = self.selection_before;
            return outcome.map(|_| ()).map_err(CommandError::Custom);
        }
        self.other = Some(Box::new(before));
        self.selection_after = *ctx.selection;
        Ok(())
    }

    fn should_record_history(&self) -> bool {
        self.other.is_some()
    }

    fn undo(&mut self, ctx: &mut CommandContext<'_>) -> CommandResult<()> {
        crate::commands::exchange_snapshot(&mut self.other, ctx)?;
        *ctx.selection = self.selection_before;
        Ok(())
    }
}

#[cfg(test)]
mod tests;
