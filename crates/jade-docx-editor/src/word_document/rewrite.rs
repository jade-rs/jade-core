//! Edits that change the shape of `word/document.xml` itself — a content
//! control wrapped around runs, a merge field's result rewritten, a form
//! field put in — written to the round-trip XML and read back as Word would
//! open the file.
//!
//! The body model treats `w:sdt` and complex fields as wrappers around runs
//! it edits in place, so a new wrapper has nowhere to go but the XML. The
//! command below applies an XML edit to a copy of the tree, writes the
//! package with it, and loads the result: the model, the surfaces and the
//! XML ids are then exactly what a reopened file has. It is a click, not a
//! keystroke, so the cost of a load is affordable. Undo puts the whole
//! document back.

use super::*;
use crate::commands::text_edit::FieldChars;
use crate::commands::{Command, CommandContext, CommandError, CommandResult};

/// Where the caret goes after a rewrite, worked out once the document is
/// read back.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CaretAfter {
    /// Where it was.
    Keep,
    /// A model position.
    At(TextPosition),
    /// The whole content of the content control at this index in document
    /// order — a placeholder, selected, so typing replaces it.
    SelectControl(usize),
    /// Just after the content control at this index.
    AfterControl(usize),
}

/// The XML edit a [`RewriteCommand`] makes: it gets a copy of the tree to
/// change and the document, whose other parts it may write (a picture, a
/// style, the settings), and returns where the caret goes.
pub type XmlRewrite =
    Box<dyn FnMut(&mut DocxXmlDocument, &mut WordDocument) -> Result<CaretAfter, String>>;

/// Runs a future that never waits — loading a package reads from memory —
/// to completion.
#[cfg(test)]
pub(crate) fn run_ready<F: std::future::Future>(future: F) -> F::Output {
    let mut future = std::pin::pin!(future);
    let waker = std::task::Waker::noop();
    let mut context = std::task::Context::from_waker(waker);
    loop {
        if let std::task::Poll::Ready(output) = future.as_mut().poll(&mut context) {
            return output;
        }
    }
}

impl WordDocument {
    /// The round-trip XML as it is now, building it first when the document
    /// was opened for display only.
    pub(crate) fn current_raw_document(&mut self) -> Result<&DocxXmlDocument, String> {
        self.ensure_roundtrip_xml()
            .map_err(|error| format!("the document XML is unavailable: {error}"))?;
        self.raw_document
            .as_ref()
            .ok_or_else(|| "the document XML is unavailable".to_string())
    }

    /// The bytes of the package with `document_xml` as its main part and every other
    /// part as this document has it.
    pub(crate) fn package_bytes_with(&self, document_xml: String) -> Result<Vec<u8>, String> {
        let package = self
            .package
            .as_ref()
            .ok_or_else(|| "the document has no package".to_string())?;
        let mut overrides = HashMap::new();
        overrides.insert("word/document.xml".to_string(), document_xml.into_bytes());
        for (path, part) in &self.parts {
            if path == "word/document.xml" {
                continue;
            }
            let updated = part.content.as_bytes();
            let unchanged = package
                .files
                .get(path)
                .is_some_and(|original| original.as_slice() == updated);
            if !unchanged {
                overrides.insert(path.clone(), schema_valid_part(path, &part.content));
            }
        }
        for (path, bytes) in &self.binary_parts {
            overrides.insert(path.clone(), bytes.clone());
        }
        jade_docx_writer::write_docx_with_removed(&package.files, &overrides, &self.removed_parts)
            .map_err(|error| format!("the document could not be written: {error}"))
    }

    /// [`Self::package_bytes_with`] as the parts, not zipped.
    fn package_with(&self, document_xml: String) -> Result<OpenXmlPackage, String> {
        let package = self
            .package
            .as_ref()
            .ok_or_else(|| "the document has no package".to_string())?;
        let main = self.main_part_path();
        let mut files: HashMap<String, Vec<u8>> = package
            .files
            .iter()
            .filter(|(path, _)| {
                **path != main
                    && !self.removed_parts.contains(*path)
                    && !self.binary_parts.contains_key(*path)
            })
            .map(|(path, bytes)| (path.clone(), bytes.clone()))
            .collect();
        for (path, part) in &self.parts {
            if *path == main
                || files
                    .get(path)
                    .is_some_and(|b| b == part.content.as_bytes())
            {
                continue;
            }
            files.insert(path.clone(), schema_valid_part(path, &part.content));
        }
        for (path, bytes) in &self.binary_parts {
            files.insert(path.clone(), bytes.clone());
        }
        files.insert(main, document_xml.into_bytes());
        Ok(OpenXmlPackage {
            files: std::sync::Arc::new(files),
            relationships: self.relationships.clone(),
            original_size_bytes: package.original_size_bytes,
        })
    }

    fn main_part_path(&self) -> String {
        self.document_part
            .as_ref()
            .map_or_else(|| "word/document.xml".to_string(), |part| part.path.clone())
    }

    /// Applies `rewrite` to a copy of the XML and replaces this document
    /// with what reading it back gives. Returns where the caret goes, as a
    /// rendered selection.
    pub(crate) fn rewrite_document_xml(
        &mut self,
        rewrite: &mut XmlRewrite,
    ) -> Result<Option<SelectionRange>, String> {
        let mut xml = self.current_raw_document()?.clone();
        let caret = rewrite(&mut xml, self)?;
        xml.rebuild_index();
        let document_xml = xml
            .to_string()
            .map_err(|error| format!("the document XML could not be written: {error:?}"))?;
        *self = self.read_back(document_xml, Some(&xml))?;
        Ok(self.caret_after(caret))
    }

    /// The document read anew with `document_xml`, whose elements have the
    /// ids of `written`, as its main part. It takes over the other parts and
    /// the history of this one.
    ///
    /// The document stays the one that was opened, with parts of its own
    /// where they differ from the file's: the history then holds one copy of
    /// the file for all its steps.
    fn read_back(
        &mut self,
        document_xml: String,
        written: Option<&DocxXmlDocument>,
    ) -> Result<Self, String> {
        let package = self.package_with(document_xml)?;
        let mut reloaded = WordDocument::read_package(package, &Options::default(), true, written)
            .map_err(|error| format!("the edited document could not be read: {error}"))?;
        reloaded.revision_session = self.revision_session.take();
        reloaded.hf_edit_section = self.hf_edit_section;
        reloaded.is_story_part = self.is_story_part;
        reloaded.protection_lifted = self.protection_lifted;
        reloaded.opened_read_only = self.opened_read_only;
        // The renderer goes on saying here what it shows and leaves out.
        reloaded.rendered_field_lengths = self.rendered_field_lengths.clone();
        reloaded.left_out = self.left_out.clone();
        reloaded.share_states_with(self);
        reloaded.package = self.package.take();
        reloaded.source_archive = self.source_archive.take();
        reloaded.binary_parts = std::mem::take(&mut self.binary_parts);
        reloaded.removed_parts = std::mem::take(&mut self.removed_parts);
        let main = self.main_part_path();
        for (path, part) in std::mem::take(&mut self.parts) {
            if path == main {
                // The tree is what the main part is saved from.
                if let Some(read) = reloaded.parts.get_mut(&path) {
                    read.content.clone_from(&part.content);
                }
                if let Some(read) = reloaded.document_part.as_mut() {
                    read.content = part.content;
                }
            } else {
                reloaded.parts.entry(path).or_insert(part);
            }
        }
        Ok(reloaded)
    }

    /// Reads the model anew from the XML, whose elements keep their ids.
    pub(super) fn read_model_back(&mut self) -> Result<(), String> {
        let xml = self.current_raw_document()?.clone();
        let document_xml = xml
            .to_string()
            .map_err(|error| format!("the document XML could not be written: {error:?}"))?;
        *self = self.read_back(document_xml, Some(&xml))?;
        Ok(())
    }

    /// Every part as the document has it now, for an edit that writes some of
    /// them anew and gives them to [`Self::replace_files`].
    ///
    /// This is no save: [`Self::export_docx`] leaves out what the text no
    /// longer uses, which undo, and the changes still to be recorded for the
    /// edit, need.
    #[allow(dead_code, reason = "the document core works no field out")]
    pub(crate) fn working_files(&self) -> Result<HashMap<String, Vec<u8>>, String> {
        let document_xml = match (&self.raw_document, &self.document_part) {
            (Some(raw), _) => {
                raw.to_string_with_revision_ids_above(u64::from(
                    self.next_revision_id.saturating_sub(1),
                ))
                .map_err(|error| format!("the document XML could not be written: {error:?}"))?
                .0
            }
            (None, Some(part)) => part.content.to_string(),
            (None, None) => return Err("the document XML is unavailable".into()),
        };
        let files = self.package_with(document_xml)?.files;
        Ok(std::sync::Arc::try_unwrap(files).unwrap_or_else(|files| (*files).clone()))
    }

    /// Makes this the document that `files`, [`Self::working_files`] as an
    /// edit changed them, hold.
    #[allow(dead_code, reason = "the document core works no field out")]
    pub(crate) fn replace_files(
        &mut self,
        mut files: HashMap<String, Vec<u8>>,
    ) -> Result<(), String> {
        let main = self.main_part_path();
        let document_xml = files
            .remove(&main)
            .and_then(|xml| String::from_utf8(xml).ok())
            .ok_or("the edited document has no main part")?;
        let known_package = self.package_with(String::new())?;
        for (path, bytes) in files {
            if known_package.files.get(&path) == Some(&bytes) {
                continue;
            }
            if path == "_rels/.rels" {
                self.relationships = known_package
                    .parse_relationships(&bytes)
                    .map_err(|error| error.to_string())?;
            }
            self.removed_parts.remove(&path);
            if path.ends_with(".xml") || path.ends_with(".rels") {
                self.binary_parts.remove(&path);
                let content = String::from_utf8(bytes).map_err(|error| error.to_string())?;
                self.upsert_xml_part_content(&path, content);
            } else {
                self.binary_parts.insert(path, bytes);
            }
        }
        let snapshot = self
            .read_back(document_xml, None)?
            .snapshot_for_replacement()
            .ok_or("the edited document has no body")?;
        self.restore_snapshot(snapshot);
        Ok(())
    }

    fn caret_after(&self, caret: CaretAfter) -> Option<SelectionRange> {
        let rendered = |position: TextPosition| self.model_to_rendered_text_position(position);
        match caret {
            CaretAfter::Keep => None,
            CaretAfter::At(position) => Some(SelectionRange::collapsed(rendered(position))),
            CaretAfter::SelectControl(index) => {
                let control = self.content_controls().into_iter().nth(index)?;
                Some(SelectionRange::new(control.start, control.end))
            }
            CaretAfter::AfterControl(index) => {
                let control = self.content_controls().into_iter().nth(index)?;
                Some(SelectionRange::collapsed(control.end))
            }
        }
    }
}

/// An edit to the shape of `word/document.xml`, one undo step.
pub struct RewriteCommand {
    name: &'static str,
    rewrite: XmlRewrite,
    snapshot: Option<WordDocumentSnapshot>,
    previous_selection: Option<SelectionRange>,
}

/// The fields that `nodes` hold a part of: how many end in them and begin
/// before, and begin in them and end behind.
pub(super) fn cut_fields(nodes: &[XmlNode]) -> FieldChars {
    fn add(nodes: &[XmlNode], cut: &mut FieldChars) {
        for node in nodes {
            let XmlNode::Element(element) = node else {
                continue;
            };
            if element.name != "w:fldChar" {
                add(&element.children, cut);
                continue;
            }
            match content_controls::attribute(element, "w:fldCharType") {
                Some("begin") => cut.opens += 1,
                Some("end") if cut.opens > 0 => cut.opens -= 1,
                Some("end") => cut.closes += 1,
                _ => {}
            }
        }
    }
    let mut cut = FieldChars::default();
    add(nodes, &mut cut);
    cut
}

impl RewriteCommand {
    /// One that would leave half a field behind is refused.
    pub fn new(
        name: &'static str,
        mut rewrite: impl FnMut(&mut DocxXmlDocument, &mut WordDocument) -> Result<CaretAfter, String>
            + 'static,
    ) -> Self {
        let cut = |xml: &DocxXmlDocument| cut_fields(&xml.root().children);
        let rewrite = move |xml: &mut DocxXmlDocument, document: &mut WordDocument| {
            let before = cut(xml);
            let caret = rewrite(xml, document)?;
            if before == FieldChars::default() && cut(xml) != before {
                return Err("the edit would leave a part of a field".to_string());
            }
            Ok(caret)
        };
        Self {
            name,
            rewrite: Box::new(rewrite),
            snapshot: None,
            previous_selection: None,
        }
    }
}

impl Command for RewriteCommand {
    fn name(&self) -> &'static str {
        self.name
    }

    fn apply(&mut self, ctx: &mut CommandContext<'_>) -> CommandResult<()> {
        ctx.document
            .ensure_roundtrip_xml()
            .map_err(|error| CommandError::Custom(error.to_string()))?;
        let snapshot = ctx
            .document
            .snapshot_for_replacement()
            .ok_or(CommandError::DocumentUnavailable)?;
        let previous_selection = *ctx.selection;
        match ctx.document.rewrite_document_xml(&mut self.rewrite) {
            Ok(caret) => {
                self.snapshot = Some(snapshot);
                self.previous_selection = previous_selection;
                if let Some(caret) = caret {
                    *ctx.selection = Some(caret);
                }
                Ok(())
            }
            Err(error) => {
                ctx.document.restore_snapshot(snapshot);
                *ctx.selection = previous_selection;
                Err(CommandError::Custom(error))
            }
        }
    }

    fn undo(&mut self, ctx: &mut CommandContext<'_>) -> CommandResult<()> {
        let snapshot = self.snapshot.take().ok_or_else(|| {
            CommandError::Custom("the document before the edit is missing".into())
        })?;
        ctx.document.restore_snapshot(snapshot);
        *ctx.selection = self.previous_selection;
        Ok(())
    }
}

/// Builds detached XML from text: `fragment` is parsed inside a root that
/// declares the WordprocessingML prefixes, and its elements are given ids
/// of `target`.
pub(crate) fn xml_fragment(target: &mut DocxXmlDocument, fragment: &str) -> Vec<XmlNode> {
    let wrapped = format!(
        "<root xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\" \
         xmlns:w14=\"http://schemas.microsoft.com/office/word/2010/wordml\" \
         xmlns:w15=\"http://schemas.microsoft.com/office/word/2012/wordml\" \
         xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\" \
         xmlns:wp=\"http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing\" \
         xmlns:a=\"http://schemas.openxmlformats.org/drawingml/2006/main\" \
         xmlns:pic=\"http://schemas.openxmlformats.org/drawingml/2006/picture\">{fragment}</root>"
    );
    let Ok(parsed) = DocxXmlDocument::parse(&wrapped) else {
        return Vec::new();
    };
    parsed
        .root()
        .children
        .iter()
        .filter_map(|node| match node {
            XmlNode::Element(element) => Some(XmlNode::Element(target.create_element(
                element.name.clone(),
                element.attributes.clone(),
                element.children.clone(),
            ))),
            XmlNode::Text(text) if !text.trim().is_empty() => Some(XmlNode::Text(text.clone())),
            _ => None,
        })
        .collect()
}

/// Escapes text for an XML attribute or text node.
pub(crate) fn xml_escape(text: &str) -> String {
    let mut escaped = String::with_capacity(text.len());
    for ch in text.chars() {
        match ch {
            '&' => escaped.push_str("&amp;"),
            '<' => escaped.push_str("&lt;"),
            '>' => escaped.push_str("&gt;"),
            '"' => escaped.push_str("&quot;"),
            other => escaped.push(other),
        }
    }
    escaped
}

/// An element as XML text: its attributes, children and text escaped.
pub(crate) fn element_xml(element: &XmlElement) -> String {
    fn write(element: &XmlElement, out: &mut String) {
        out.push('<');
        out.push_str(&element.name);
        for attribute in &element.attributes {
            out.push(' ');
            out.push_str(&attribute.name);
            out.push_str("=\"");
            out.push_str(&xml_escape(&attribute.value));
            out.push('"');
        }
        if element.children.is_empty() {
            out.push_str("/>");
            return;
        }
        out.push('>');
        for node in &element.children {
            match node {
                XmlNode::Element(child) => write(child, out),
                XmlNode::Text(text) => out.push_str(&xml_escape(text)),
                XmlNode::CData(data) => {
                    out.push_str("<![CDATA[");
                    out.push_str(data);
                    out.push_str("]]>");
                }
                XmlNode::Comment(_) => {}
            }
        }
        out.push_str("</");
        out.push_str(&element.name);
        out.push('>');
    }
    let mut out = String::new();
    write(element, &mut out);
    out
}
