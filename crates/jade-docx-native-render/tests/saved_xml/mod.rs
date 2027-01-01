//! Reads the characters of a saved document straight from its XML, and builds
//! small documents to edit. Nothing here asks the editor what an offset is:
//! a test that did would repeat the editor's own mistakes about it.

use std::collections::HashMap;
use std::io::{Read, Write};
use unicode_segmentation::UnicodeSegmentation;

// ---- reading ---------------------------------------------------------------

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Kind {
    Text,
    /// A picture or a text box in the line.
    Object,
    Note,
    /// A field the caret steps over as one: its code and any result.
    Field,
    /// A note's own number, at the start of the note.
    Number,
    /// A paragraph mark.
    Mark,
}

/// One character of the document as a person counts them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Atom {
    pub kind: Kind,
    /// The character, or a name that tells an object from the others.
    pub text: String,
    pub deleted: bool,
    /// Who inserted it with changes tracked.
    pub inserted: Option<String>,
    /// Formatted as hidden text.
    pub hidden: bool,
    /// Its phonetic guide.
    pub ruby: Option<String>,
    /// The code of the field whose result it is part of. A paragraph mark is
    /// in the one that goes on in the next paragraph.
    pub field: Option<String>,
    /// Its length in document offsets.
    pub len: usize,
    /// The note or the text box it is in, as that one's `text`.
    pub story: Option<String>,
}

#[derive(Debug, Default)]
struct Element {
    name: String,
    attributes: HashMap<String, String>,
    children: Vec<Node>,
}

#[derive(Debug)]
enum Node {
    Element(Element),
    Text(String),
}

impl Element {
    fn elements(&self) -> impl Iterator<Item = &Element> {
        self.children.iter().filter_map(|node| match node {
            Node::Element(element) => Some(element),
            Node::Text(_) => None,
        })
    }

    fn child(&self, name: &str) -> Option<&Element> {
        self.elements().find(|element| element.name == name)
    }

    fn has(&self, names: &[&str]) -> bool {
        names.iter().any(|name| self.child(name).is_some())
    }

    fn attribute(&self, name: &str) -> &str {
        self.attributes.get(name).map_or("", String::as_str)
    }

    fn text(&self) -> String {
        self.children
            .iter()
            .map(|node| match node {
                Node::Text(text) => text.clone(),
                Node::Element(element) => element.text(),
            })
            .collect()
    }

    fn find<'a>(&'a self, name: &str, found: &mut Vec<&'a Element>) {
        for element in self.elements() {
            if element.name == "mc:Fallback" {
                continue;
            }
            if element.name == name {
                found.push(element);
            } else {
                element.find(name, found);
            }
        }
    }
}

fn unescape(text: &str) -> String {
    text.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&amp;", "&")
}

fn parse(xml: &str) -> Element {
    let mut open = vec![Element::default()];
    let mut rest = xml;
    while let Some(start) = rest.find('<') {
        if start > 0 {
            let text = unescape(&rest[..start]);
            open.last_mut().unwrap().children.push(Node::Text(text));
        }
        let end = start + rest[start..].find('>').expect("a closed tag");
        let tag = &rest[start + 1..end];
        rest = &rest[end + 1..];
        if tag.starts_with('?') || tag.starts_with('!') {
            continue;
        }
        if tag.starts_with('/') {
            let element = open.pop().unwrap();
            open.last_mut()
                .unwrap()
                .children
                .push(Node::Element(element));
            continue;
        }
        let empty = tag.ends_with('/');
        let tag = tag.trim_end_matches('/');
        let name_end = tag.find(char::is_whitespace).unwrap_or(tag.len());
        let mut element = Element {
            name: tag[..name_end].to_string(),
            ..Element::default()
        };
        let mut attributes = &tag[name_end..];
        while let Some(equals) = attributes.find('=') {
            let name = attributes[..equals].trim().to_string();
            let quote = attributes[equals + 1..].chars().next().unwrap();
            let value = &attributes[equals + 2..];
            let close = value.find(quote).unwrap();
            element.attributes.insert(name, unescape(&value[..close]));
            attributes = &value[close + 1..];
        }
        if empty {
            open.last_mut()
                .unwrap()
                .children
                .push(Node::Element(element));
        } else {
            open.push(element);
        }
    }
    open.pop().unwrap()
}

/// The parts of a package as text, by name.
pub struct Package(HashMap<String, String>);

impl Package {
    pub fn read(bytes: &[u8]) -> Self {
        let mut archive = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
        let mut parts = HashMap::new();
        for index in 0..archive.len() {
            let mut file = archive.by_index(index).unwrap();
            let name = file.name().unwrap().to_string();
            let mut content = String::new();
            if file.read_to_string(&mut content).is_ok() {
                parts.insert(name, content);
            }
        }
        Self(parts)
    }

    fn part(&self, name: &str) -> Element {
        self.0
            .get(name)
            .map_or_else(Element::default, |xml| parse(xml))
    }
}

/// The state a run's characters share.
#[derive(Clone, Debug, Default)]
struct Change {
    deleted: bool,
    /// Who deleted it.
    by: Option<String>,
    inserted: Option<String>,
}

#[derive(Default)]
struct Reader {
    notes: HashMap<String, Element>,
    /// Every paragraph, in the order the editor counts them.
    paragraphs: Vec<Vec<Atom>>,
    references: usize,
    /// The number of the note being read.
    note: usize,
    /// The note or the text box being read.
    story: Option<String>,
    /// The fields open in it. A paragraph break in a result leaves one open.
    fields: Vec<OpenField>,
}

/// A field being read: whether its result has begun, and its result's state.
struct OpenField {
    /// How many paragraphs were read where it begins.
    paragraph: usize,
    in_result: bool,
    instruction: String,
    /// Whether the code that opens it is deleted.
    deleted: bool,
    state: Option<(Change, bool)>,
    /// Who deleted each character of a result that can be edited.
    characters: Vec<Option<String>>,
}

impl OpenField {
    /// Whether the caret steps over it whole, result and all.
    fn is_unit(&self) -> bool {
        is_unit(&self.instruction)
    }

    /// The editor deletes the codes with the last of the result. `A` may have
    /// deleted all that another edit left. A field a paragraph break went into
    /// keeps its codes, which are not in the paragraph of the last character.
    fn check(&self) {
        let by_editor = |author: &Option<String>| author.as_deref() == Some("B");
        let struck = !self.characters.is_empty() && self.characters.iter().all(by_editor);
        assert!(self.deleted || !struck, "the codes of {}", self.instruction);
    }
}

fn is_unit(instruction: &str) -> bool {
    !instruction.trim().starts_with("REF")
}

impl Reader {
    fn blocks(&mut self, parent: &Element) {
        for element in parent.elements() {
            if element.name == "w:p" {
                self.paragraph(element);
            } else if element.name != "w:sectPr" {
                self.blocks(element);
            }
        }
    }

    /// The code of the field open here, in a result that can be edited.
    fn open_result(&self) -> Option<String> {
        let open = self.fields.last().filter(|open| open.in_result)?;
        (!open.is_unit()).then(|| open.instruction.trim().to_string())
    }

    fn paragraph(&mut self, paragraph: &Element) {
        let index = self.paragraphs.len();
        self.paragraphs.push(Vec::new());
        let mut atoms = Vec::new();
        let mut boxes = Vec::new();
        let mut notes = Vec::new();
        self.inline(
            paragraph,
            &Change::default(),
            None,
            &mut atoms,
            &mut boxes,
            &mut notes,
        );
        let mark = paragraph
            .child("w:pPr")
            .and_then(|properties| properties.child("w:rPr"));
        atoms.push(Atom {
            kind: Kind::Mark,
            text: "¶".into(),
            deleted: mark.is_some_and(|mark| mark.has(&["w:del", "w:moveFrom"])),
            inserted: mark
                .and_then(|mark| mark.child("w:ins").or(mark.child("w:moveTo")))
                .map(|change| change.attribute("w:author").to_string()),
            hidden: mark.is_some_and(is_hidden),
            ruby: None,
            field: self.open_result(),
            len: 0,
            story: None,
        });
        for atom in &mut atoms {
            atom.story = self.story.clone();
        }
        self.paragraphs[index] = atoms;
        let around = self.story.take();
        let open = std::mem::take(&mut self.fields);
        for (name, content) in boxes {
            self.story = Some(name);
            self.blocks(content);
            assert!(self.fields.is_empty(), "a field is not closed");
        }
        for (id, number) in notes {
            self.note = number;
            self.story = Some(format!("note {id}"));
            if let Some(note) = self.notes.remove(&id) {
                for paragraph in note.elements().filter(|element| element.name == "w:p") {
                    self.paragraph(paragraph);
                }
            }
            assert!(self.fields.is_empty(), "a field is not closed");
        }
        self.fields = open;
        self.story = around;
    }

    #[allow(clippy::too_many_arguments)]
    fn inline<'a>(
        &mut self,
        parent: &'a Element,
        change: &Change,
        ruby: Option<&str>,
        atoms: &mut Vec<Atom>,
        boxes: &mut Vec<(String, &'a Element)>,
        notes: &mut Vec<(String, usize)>,
    ) {
        for element in parent.elements() {
            match element.name.as_str() {
                "w:pPr" => {}
                "w:r" => self.run(element, change, ruby, atoms, boxes, notes),
                "w:del" | "w:moveFrom" => {
                    let change = Change {
                        deleted: true,
                        by: Some(element.attribute("w:author").to_string()),
                        ..change.clone()
                    };
                    self.inline(element, &change, ruby, atoms, boxes, notes);
                }
                "w:ins" | "w:moveTo" => {
                    let change = Change {
                        inserted: Some(element.attribute("w:author").to_string()),
                        ..change.clone()
                    };
                    self.inline(element, &change, ruby, atoms, boxes, notes);
                }
                "w:fldSimple" if !is_unit(element.attribute("w:instr")) => {
                    self.fields.push(OpenField {
                        paragraph: self.paragraphs.len(),
                        in_result: true,
                        instruction: element.attribute("w:instr").to_string(),
                        deleted: false,
                        state: None,
                        characters: Vec::new(),
                    });
                    self.inline(element, change, ruby, atoms, boxes, notes);
                    let field = self.fields.pop().unwrap();
                    assert!(!field.characters.is_empty(), "a field without its result");
                }
                "w:fldSimple" => {
                    let mut inner = Vec::new();
                    self.inline(element, change, ruby, &mut inner, boxes, notes);
                    let state = inner.first().map_or_else(
                        || (change.clone(), false),
                        |atom| {
                            (
                                Change {
                                    deleted: atom.deleted,
                                    by: None,
                                    inserted: atom.inserted.clone(),
                                },
                                atom.hidden,
                            )
                        },
                    );
                    let unit = field(element.attribute("w:instr"), state);
                    atoms.push(Atom {
                        field: self.open_result(),
                        ..unit
                    });
                }
                _ => self.inline(element, change, ruby, atoms, boxes, notes),
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn run<'a>(
        &mut self,
        run: &'a Element,
        change: &Change,
        ruby: Option<&str>,
        atoms: &mut Vec<Atom>,
        boxes: &mut Vec<(String, &'a Element)>,
        notes: &mut Vec<(String, usize)>,
    ) {
        let hidden = run.child("w:rPr").is_some_and(is_hidden);
        let inside = self.open_result();
        let atom = |kind, text: String, len| Atom {
            kind,
            text,
            deleted: change.deleted,
            inserted: change.inserted.clone(),
            hidden,
            ruby: ruby.map(str::to_string),
            field: inside.clone(),
            len,
            story: None,
        };
        let from = atoms.len();
        for element in run.elements() {
            match element.name.as_str() {
                "w:fldChar" => match element.attribute("w:fldCharType") {
                    "begin" => self.fields.push(OpenField {
                        paragraph: self.paragraphs.len(),
                        in_result: false,
                        instruction: String::new(),
                        deleted: change.deleted,
                        state: None,
                        characters: Vec::new(),
                    }),
                    "separate" => self.fields.last_mut().unwrap().in_result = true,
                    _ => {
                        let open = self.fields.pop().unwrap();
                        if open.paragraph == self.paragraphs.len() {
                            open.check();
                        }
                        if open.characters.is_empty() {
                            let state = open.state.unwrap_or((change.clone(), hidden));
                            let unit = field(&open.instruction, state);
                            atoms.push(Atom {
                                field: self.open_result(),
                                ..unit
                            });
                        }
                    }
                },
                "w:instrText" | "w:delInstrText" => {
                    if let Some(field) = self.fields.last_mut() {
                        field.instruction.push_str(&element.text());
                    }
                }
                _ if self.fields.last().is_some() && inside.is_none() => {
                    if element.name != "w:rPr" {
                        let field = self.fields.last_mut().unwrap();
                        if field.in_result && field.state.is_none() {
                            field.state = Some((change.clone(), hidden));
                        }
                    }
                }
                "w:t" | "w:delText" => {
                    for text in element.text().graphemes(true) {
                        atoms.push(atom(Kind::Text, text.to_string(), text.len()));
                    }
                }
                "w:tab" => atoms.push(atom(Kind::Text, "\t".into(), 1)),
                "w:br" | "w:cr" => atoms.push(atom(Kind::Text, "\n".into(), 1)),
                "w:footnoteReference" => {
                    let id = element.attribute("w:id").to_string();
                    self.references += 1;
                    let len = self.references.to_string().len();
                    atoms.push(atom(Kind::Note, format!("note {id}"), len));
                    notes.push((id, self.references));
                }
                "w:footnoteRef" => {
                    let len = self.note.to_string().len();
                    atoms.push(atom(Kind::Number, "#".into(), len));
                }
                "w:ruby" => {
                    let guide = element.child("w:rt").map(Element::text);
                    let base = element.child("w:rubyBase").unwrap();
                    let from = atoms.len();
                    self.inline(base, change, guide.as_deref(), atoms, boxes, notes);
                    // The guide goes with a base deleted as a whole.
                    if !change.deleted && atoms[from..].iter().all(|atom| atom.deleted) {
                        for atom in &mut atoms[from..] {
                            atom.ruby.as_mut().unwrap().push_str(" left behind");
                        }
                    }
                }
                "w:drawing" | "w:pict" | "mc:AlternateContent" => {
                    let mut names = Vec::new();
                    element.find("wp:docPr", &mut names);
                    let mut name = names[0].attribute("name").to_string();
                    if self.story.as_ref().is_some_and(|it| it.starts_with("note")) {
                        // Joining two of a note's paragraphs writes a picture
                        // again, under another name.
                        name = "picture".into();
                    }
                    let mut inside = Vec::new();
                    element.find("w:txbxContent", &mut inside);
                    let mut anchors = Vec::new();
                    element.find("wp:anchor", &mut anchors);
                    let len = if anchors.is_empty() { 3 } else { 0 };
                    atoms.push(atom(Kind::Object, name.clone(), len));
                    boxes.extend(inside.into_iter().map(|inside| (name.clone(), inside)));
                }
                _ => {}
            }
        }
        if inside.is_some() {
            if let Some(field) = self.fields.last_mut() {
                (field.characters).extend(atoms[from..].iter().map(|_| change.by.clone()));
            }
        }
    }
}

fn is_hidden(properties: &Element) -> bool {
    properties
        .child("w:vanish")
        .is_some_and(|vanish| !matches!(vanish.attribute("w:val"), "0" | "false"))
}

fn field(instruction: &str, (change, hidden): (Change, bool)) -> Atom {
    Atom {
        kind: Kind::Field,
        text: format!("{{{}}}", instruction.trim()),
        deleted: change.deleted,
        inserted: change.inserted,
        hidden,
        ruby: None,
        field: None,
        // These documents have one page.
        len: match instruction.split_whitespace().next() {
            Some("DATE") => 4,
            Some("EQ") => 3,
            _ => 1,
        },
        story: None,
    }
}

/// The paragraphs of a saved document, in the order the editor counts them:
/// each followed by those of its text boxes and of its notes.
pub fn paragraphs(bytes: &[u8]) -> Vec<Vec<Atom>> {
    let package = Package::read(bytes);
    let mut reader = Reader::default();
    let notes = package.part("word/footnotes.xml");
    let mut found = Vec::new();
    notes.find("w:footnote", &mut found);
    let ids: Vec<String> = found
        .iter()
        .map(|note| note.attribute("w:id").to_string())
        .collect();
    drop(found);
    for id in ids {
        let mut notes = package.part("word/footnotes.xml");
        let root = notes.children.pop();
        let Some(Node::Element(root)) = root else {
            continue;
        };
        let note = root.children.into_iter().find_map(|node| match node {
            Node::Element(note) if note.attribute("w:id") == id => Some(note),
            _ => None,
        });
        if let Some(note) = note {
            reader.notes.insert(id, note);
        }
    }
    reader.blocks(&package.part("word/document.xml"));
    assert!(reader.fields.is_empty(), "a field is not closed");
    reader.paragraphs
}

/// `甲[-消][+足]{PAGE}¶`, for a failure to show.
pub fn show(atoms: &[Atom]) -> String {
    let mut out = String::new();
    let mut open = String::new();
    let mut inside: Option<&String> = None;
    for atom in atoms {
        let mut state = String::new();
        if inside != atom.field.as_ref() {
            if inside.is_some() {
                out.push('}');
            }
            if let Some(field) = &atom.field {
                out.push_str(&format!("{{{field}|"));
            }
            inside = atom.field.as_ref();
        }
        if atom.deleted {
            state.push('-');
        }
        if let Some(author) = &atom.inserted {
            state.push_str(&format!("+{author}"));
        }
        if atom.hidden {
            state.push('h');
        }
        if state != open {
            if !open.is_empty() {
                out.push(']');
            }
            if !state.is_empty() {
                out.push_str(&format!("[{state} "));
            }
            open = state;
        }
        match atom.kind {
            Kind::Object | Kind::Note => out.push_str(&format!("<{}>", atom.text)),
            _ => out.push_str(&atom.text),
        }
        if let Some(ruby) = &atom.ruby {
            out.push_str(&format!("({ruby})"));
        }
    }
    if inside.is_some() {
        out.push('}');
    }
    if !open.is_empty() {
        out.push(']');
    }
    out
}

// ---- writing ---------------------------------------------------------------

const NAMESPACES: &str = r#"xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" xmlns:wp="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:pic="http://schemas.openxmlformats.org/drawingml/2006/picture" xmlns:wps="http://schemas.microsoft.com/office/word/2010/wordprocessingShape" xmlns:mc="http://schemas.openxmlformats.org/markup-compatibility/2006""#;
const PNG: &[u8] = &[
    0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44, 0x52,
    0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1f, 0x15, 0xc4,
    0x89, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x44, 0x41, 0x54, 0x78, 0xda, 0x63, 0x64, 0xf8, 0xcf, 0x50,
    0x0f, 0x00, 0x03, 0x86, 0x01, 0x80, 0x5a, 0x34, 0x7d, 0x6b, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45,
    0x4e, 0x44, 0xae, 0x42, 0x60, 0x82,
];

/// A part of a paragraph.
#[derive(Clone, Copy, Debug)]
pub enum Piece {
    Text(&'static str),
    Hidden(&'static str),
    Tab,
    Break,
    Ruby(&'static str, &'static str),
    Picture,
    Note,
    Page,
    /// The same as `w:fldSimple`.
    SimplePage,
    /// A page number never updated, without a result.
    NewPage,
    /// The year now, saved with an older one.
    Date,
    /// An equation field.
    Equation,
    /// A reference, whose result can be edited.
    Reference(&'static str),
    SimpleReference(&'static str),
    /// A reference with all but the first character of its result deleted.
    CutReference(&'static str),
}

/// How the reviewer `A` changed a piece or a paragraph's mark.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Plain,
    Deleted,
    Inserted,
    InsertedThenDeleted,
}

#[derive(Clone, Debug)]
pub struct Paragraph {
    pub pieces: Vec<(Piece, State)>,
    pub mark: State,
}

/// Where the paragraphs of a document are.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Place {
    Body,
    Cell,
    TextBox,
    Footnote,
}

#[derive(Default)]
struct Writer {
    ids: usize,
    notes: Vec<String>,
}

impl Writer {
    fn change(&mut self) -> String {
        self.ids += 1;
        format!(
            r#"w:id="{}" w:author="A" w:date="2026-01-01T00:00:00Z""#,
            self.ids + 100
        )
    }

    fn piece(&mut self, piece: Piece, state: State) -> String {
        let deleted = matches!(state, State::Deleted | State::InsertedThenDeleted);
        let tag = if deleted { "delText" } else { "t" };
        let text = |text: &str| format!(r#"<w:{tag} xml:space="preserve">{text}</w:{tag}>"#);
        let field = |code: &str, result: Option<String>| {
            let instruction = if deleted { "delInstrText" } else { "instrText" };
            let char = |kind: &str| format!(r#"<w:r><w:fldChar w:fldCharType="{kind}"/></w:r>"#);
            let result = result.map(|result| format!("{}{result}", char("separate")));
            format!(
                r#"{}<w:r><w:{instruction} xml:space="preserve">{code}</w:{instruction}></w:r>{}{}"#,
                char("begin"),
                result.unwrap_or_default(),
                char("end")
            )
        };
        let xml = match piece {
            Piece::Text(content) => format!("<w:r>{}</w:r>", text(content)),
            Piece::Hidden(content) => {
                format!("<w:r><w:rPr><w:vanish/></w:rPr>{}</w:r>", text(content))
            }
            Piece::Tab => "<w:r><w:tab/></w:r>".into(),
            Piece::Break => "<w:r><w:br/></w:r>".into(),
            Piece::Ruby(base, guide) => format!(
                r#"<w:r><w:ruby><w:rubyPr><w:rubyAlign w:val="distributeSpace"/><w:hps w:val="10"/><w:hpsRaise w:val="18"/><w:hpsBaseText w:val="21"/><w:lid w:val="ja-JP"/></w:rubyPr><w:rt><w:r><w:t>{guide}</w:t></w:r></w:rt><w:rubyBase><w:r>{}</w:r></w:rubyBase></w:ruby></w:r>"#,
                text(base)
            ),
            Piece::Picture => {
                self.ids += 1;
                let id = self.ids;
                format!(
                    r#"<w:r><w:drawing><wp:inline distT="0" distB="0" distL="0" distR="0"><wp:extent cx="190500" cy="190500"/><wp:docPr id="{id}" name="picture {id}"/><a:graphic><a:graphicData uri="http://schemas.openxmlformats.org/drawingml/2006/picture"><pic:pic><pic:nvPicPr><pic:cNvPr id="0" name="p"/><pic:cNvPicPr/></pic:nvPicPr><pic:blipFill><a:blip r:embed="rImg"/><a:stretch><a:fillRect/></a:stretch></pic:blipFill><pic:spPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="190500" cy="190500"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom></pic:spPr></pic:pic></a:graphicData></a:graphic></wp:inline></w:drawing></w:r>"#
                )
            }
            Piece::Note => {
                let id = self.notes.len() + 1;
                self.notes.push(
                    "<w:p><w:r><w:footnoteRef/></w:r><w:r><w:t>注</w:t></w:r></w:p>".to_string(),
                );
                format!(r#"<w:r><w:footnoteReference w:id="{id}"/></w:r>"#)
            }
            Piece::Page => field(" PAGE ", Some(format!("<w:r>{}</w:r>", text("77")))),
            Piece::NewPage => field(" PAGE ", None),
            Piece::Date => {
                let result = format!("<w:r>{}</w:r>", text("1999"));
                field(r#" DATE \@ "yyyy" "#, Some(result))
            }
            Piece::Equation => field(r" EQ \f(1,2) ", Some(String::new())),
            Piece::Reference(result) => {
                self.ids += 1;
                let code = format!(r" REF _Ref{} \h ", self.ids);
                field(&code, Some(format!("<w:r>{}</w:r>", text(result))))
            }
            Piece::CutReference(result) => {
                self.ids += 1;
                let code = format!(r" REF _Ref{} \h ", self.ids);
                let first = result.chars().next().unwrap();
                let rest = &result[first.len_utf8()..];
                let rest = if deleted {
                    format!("<w:r>{}</w:r>", text(rest))
                } else {
                    let rest = format!("<w:r><w:delText>{rest}</w:delText></w:r>");
                    format!("<w:del {}>{rest}</w:del>", self.change())
                };
                let first = text(&first.to_string());
                field(&code, Some(format!("<w:r>{first}</w:r>{rest}")))
            }
            Piece::SimplePage | Piece::SimpleReference(_) => {
                self.ids += 1;
                let (code, result) = match piece {
                    Piece::SimpleReference(result) => (format!(r"REF _Ref{} \h", self.ids), result),
                    _ => ("PAGE".to_string(), "77"),
                };
                let result = format!("<w:r>{}</w:r>", text(result));
                if state != State::Plain {
                    // It cannot be in a deletion, and a deletion in one
                    // inserted takes the text out of it.
                    field(&code, Some(result))
                } else {
                    format!(r#"<w:fldSimple w:instr="{code}">{result}</w:fldSimple>"#)
                }
            }
        };
        self.changed(xml, state)
    }

    fn changed(&mut self, xml: String, state: State) -> String {
        match state {
            State::Plain => xml,
            State::Deleted => format!("<w:del {}>{xml}</w:del>", self.change()),
            State::Inserted => format!("<w:ins {}>{xml}</w:ins>", self.change()),
            State::InsertedThenDeleted => {
                let (outer, inner) = (self.change(), self.change());
                format!("<w:ins {outer}><w:del {inner}>{xml}</w:del></w:ins>")
            }
        }
    }

    fn paragraph(&mut self, paragraph: &Paragraph, lead: &str) -> String {
        let mark = match paragraph.mark {
            State::Plain => String::new(),
            State::Deleted => format!("<w:del {}/>", self.change()),
            State::Inserted => format!("<w:ins {}/>", self.change()),
            State::InsertedThenDeleted => {
                format!("<w:ins {}/><w:del {}/>", self.change(), self.change())
            }
        };
        let properties = if mark.is_empty() {
            mark
        } else {
            format!("<w:pPr><w:rPr>{mark}</w:rPr></w:pPr>")
        };
        let content: String = (paragraph.pieces.iter())
            .map(|&(piece, state)| self.piece(piece, state))
            .collect();
        format!("<w:p>{properties}{lead}{content}</w:p>")
    }
}

/// A document whose paragraphs are in `place`, between a first and a last
/// body paragraph of their own.
pub fn package(paragraphs: &[Paragraph], place: Place) -> Vec<u8> {
    let mut writer = Writer::default();
    let lead = "<w:r><w:footnoteRef/></w:r>";
    let mut xml: String = (paragraphs.iter().enumerate())
        .map(|(index, paragraph)| {
            let first_of_note = place == Place::Footnote && index == 0;
            writer.paragraph(paragraph, if first_of_note { lead } else { "" })
        })
        .collect();
    let mut body = match place {
        Place::Body => xml,
        Place::Cell => {
            let cell = |xml: &str| {
                format!(r#"<w:tc><w:tcPr><w:tcW w:w="4000" w:type="dxa"/></w:tcPr>{xml}</w:tc>"#)
            };
            format!(
                r#"<w:tbl><w:tblPr><w:tblW w:w="8000" w:type="dxa"/></w:tblPr><w:tblGrid><w:gridCol w:w="4000"/><w:gridCol w:w="4000"/></w:tblGrid><w:tr>{}{}</w:tr></w:tbl>"#,
                cell(&xml),
                cell("<w:p><w:r><w:t>隣</w:t></w:r></w:p>")
            )
        }
        Place::TextBox => format!(
            r#"<w:p><w:r><mc:AlternateContent><mc:Choice Requires="wps"><w:drawing><wp:inline distT="0" distB="0" distL="0" distR="0"><wp:extent cx="2857500" cy="2762000"/><wp:docPr id="90" name="box"/><a:graphic><a:graphicData uri="http://schemas.microsoft.com/office/word/2010/wordprocessingShape"><wps:wsp><wps:cNvSpPr txBox="1"/><wps:spPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="2857500" cy="2762000"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom></wps:spPr><wps:txbx><w:txbxContent>{xml}</w:txbxContent></wps:txbx><wps:bodyPr/></wps:wsp></a:graphicData></a:graphic></wp:inline></w:drawing></mc:Choice></mc:AlternateContent></w:r></w:p>"#
        ),
        Place::Footnote => {
            writer.notes.push(std::mem::take(&mut xml));
            r#"<w:p><w:r><w:t>本文</w:t></w:r><w:r><w:footnoteReference w:id="1"/></w:r></w:p>"#
                .into()
        }
    };
    body = format!("<w:p><w:r><w:t>始</w:t></w:r></w:p>{body}<w:p><w:r><w:t>終</w:t></w:r></w:p>");
    let separator = |id: i32, kind: &str, element: &str| {
        format!(
            r#"<w:footnote w:type="{kind}" w:id="{id}"><w:p><w:r><w:{element}/></w:r></w:p></w:footnote>"#
        )
    };
    let notes: String = (writer.notes.iter().enumerate())
        .map(|(index, note)| format!(r#"<w:footnote w:id="{}">{note}</w:footnote>"#, index + 1))
        .collect();
    let types = "application/vnd.openxmlformats-officedocument.wordprocessingml";
    let office = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
    let relationships = "http://schemas.openxmlformats.org/package/2006/relationships";
    let parts: Vec<(&str, Vec<u8>)> = vec![
        (
            "[Content_Types].xml",
            format!(
                r#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="png" ContentType="image/png"/><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/word/document.xml" ContentType="{types}.document.main+xml"/><Override PartName="/word/footnotes.xml" ContentType="{types}.footnotes+xml"/></Types>"#
            )
            .into(),
        ),
        (
            "_rels/.rels",
            format!(
                r#"<Relationships xmlns="{relationships}"><Relationship Id="rId1" Type="{office}/officeDocument" Target="word/document.xml"/></Relationships>"#
            )
            .into(),
        ),
        (
            "word/_rels/document.xml.rels",
            format!(
                r#"<Relationships xmlns="{relationships}"><Relationship Id="rImg" Type="{office}/image" Target="media/i.png"/><Relationship Id="rFn" Type="{office}/footnotes" Target="footnotes.xml"/></Relationships>"#
            )
            .into(),
        ),
        (
            "word/footnotes.xml",
            format!(
                "<w:footnotes {NAMESPACES}>{}{}{notes}</w:footnotes>",
                separator(-1, "separator", "separator"),
                separator(0, "continuationSeparator", "continuationSeparator")
            )
            .into(),
        ),
        (
            "word/document.xml",
            format!(
                r#"<w:document {NAMESPACES}><w:body>{body}<w:sectPr><w:pgSz w:w="11906" w:h="16838"/><w:pgMar w:top="1985" w:right="1701" w:bottom="1701" w:left="1701" w:header="851" w:footer="992" w:gutter="0"/></w:sectPr></w:body></w:document>"#
            )
            .into(),
        ),
        ("word/media/i.png", PNG.to_vec()),
    ];
    let mut out = Vec::new();
    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(&mut out));
    for (name, content) in parts {
        zip.start_file(name, zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.write_all(&content).unwrap();
    }
    zip.finish().unwrap();
    out
}
