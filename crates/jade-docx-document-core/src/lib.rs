//! Renderer-independent DOCX parsing, editing, querying, and serialization.
//!
//! `jade-docx-document-core` owns the mutable document model used by both native
//! headless integrations and the browser editor. It intentionally has no
//! dependency on `jade-docx-layout`, `wasm-bindgen`, `web-sys`, or a canvas API.
//!
//! Most headless consumers should use the higher-level
//! `jade-docx-headless-editor` facade. Consumers embedding a long-lived parsed
//! document can use [`word_document::WordDocument`] and [`headless_api`]
//! directly to avoid repeated ZIP parsing and serialization.

// Shared implementation files historically import selection primitives via
// `jade_docx_layout::selection`. Alias this crate under that name so production
// builds resolve those imports without linking the layout engine.
extern crate self as jade_docx_layout;

/// Cache-key hashing shared with the layout engine (64-bit on wasm32). It
/// depends only on `rustc-hash`, so compiling the file here keeps production
/// builds free of the layout engine.
#[path = "../../jade-docx-layout/src/key_hasher.rs"]
pub mod key_hasher;

/// Native ChartML parsing, authoring, embedded data, and portable previews.
#[path = "../../jade-docx-editor/src/chart.rs"]
pub(crate) mod chart;

/// Editing commands and undo/redo execution infrastructure.
#[path = "../../jade-docx-editor/src/commands/mod.rs"]
pub mod commands;

/// Patching a drawing object's XML in place.
#[path = "../../jade-docx-editor/src/drawing_xml.rs"]
pub mod drawing_xml;

/// Pixel work on pictures: colour adjustments, soft edges, background
/// removal.
#[path = "../../jade-docx-editor/src/picture_effects.rs"]
pub mod picture_effects;

/// The art borders' names, which the document model tells borders by.
#[path = "../../jade-docx-editor/src/art_border_names.rs"]
pub(crate) mod art_border_names;

/// SmartArt laid out from its data, and its parts written.
#[path = "../../jade-docx-editor/src/smartart.rs"]
pub mod smartart;

/// Parsed WordprocessingML document model.
pub mod document {
    pub use jade_docx_reader::document::*;
}

pub use jade_docx_reader::{
    comments, common, docx_xml, field_datetime, numbering, parser, settings, styles, theme,
};

/// Renderer-independent command and query adapters for headless callers.
#[path = "../../jade-docx-editor/src/headless_api.rs"]
pub mod headless_api;

/// The lines of an index and a table of authorities.
#[path = "../../jade-docx-editor/src/index_lines.rs"]
#[allow(dead_code)]
pub(crate) mod index_lines;

#[path = "../../jade-docx-editor/src/fields/paragraph_numbers.rs"]
#[allow(dead_code)]
mod paragraph_numbers;

/// The part of field evaluation the document model asks for by itself.
pub(crate) mod fields {
    pub(crate) use super::paragraph_numbers;
}

/// Article numbers, article titles, chunks and cross-references — the second
/// structure Japanese contracts carry on top of the OOXML one.
#[path = "../../jade-docx-editor/src/legal_structure.rs"]
pub(crate) mod legal_structure;

/// Shared Word number formatting used by note editing coordinates.
#[path = "../../jade-docx-editor/src/number_format.rs"]
pub(crate) mod number_format;

/// Helpers that serialize the in-memory document model.
#[path = "../../jade-docx-editor/src/revision_clock.rs"]
pub mod revision_clock;

#[path = "../../jade-docx-editor/src/serializer/mod.rs"]
pub mod serializer;

/// A paragraph's text as a view shows it.
// Shared with the browser editor, whose Find and Replace use most of it.
#[path = "../../jade-docx-editor/src/shown_text.rs"]
#[allow(dead_code)]
pub(crate) mod shown_text;

/// DOCX package loader, mutable document aggregate, and exporter.
#[path = "../../jade-docx-editor/src/text_box_fit.rs"]
// Shared with the renderer, which uses the layout half.
#[allow(dead_code)]
pub(crate) mod text_box_fit;

#[path = "../../jade-docx-editor/src/word_document.rs"]
pub mod word_document;

// The shared loader records text pieces only for a renderer. Headless
// documents have no print pass and need no layout data or extra scans.
#[derive(Debug, Clone)]
pub(crate) struct PrintPieces;

impl PrintPieces {
    pub(crate) fn with_stories<'a>(
        _document: &document::Document,
        _styles: Option<&styles::StylesPart>,
        _numbering: Option<&numbering::NumberingPart>,
        _header: bool,
        _lookup: impl Fn(&str) -> Option<&'a document::Body>,
    ) -> Option<Self> {
        None
    }

    pub(crate) fn for_source(self, _document: &std::rc::Rc<document::Document>) -> Self {
        self
    }
}

/// Logical selection primitives shared with the visual layout layer.
pub mod selection {
    pub use jade_selection::{CellRectSelection, GridCell, SelectionRange, TextPosition};
}

// Page-setup validation uses the same pure geometry rules as rendering. Share
// their dependency-free source without linking the layout engine into the core.
#[path = "../../jade-docx-layout/src/section_transition.rs"]
pub mod section_transition;

// The renderer-free editor uses the widths stored in the document.
pub(crate) fn windows_nested_resize_grid(
    _elements: &[document::BodyElement],
    _table: &document::Table,
    _text_width: f32,
) -> Option<(Vec<f32>, f32)> {
    None
}

// Without a font resolver, reserve half and full cells at the TOC style's
// point size. The built-in Japanese TOC styles use a 10.5 pt character.
pub(crate) fn windows_toc_label_width_twips(
    style: Option<&document::RunProperties>,
    _east_asia: Option<&str>,
    label: &str,
) -> i64 {
    let em = style.and_then(|r| r.font_size).unwrap_or(10.5);
    let half_cells: usize = label
        .chars()
        .map(|c| if c.is_ascii() { 1 } else { 2 })
        .sum();
    (half_cells as f64 * f64::from(em) * 10.0).round() as i64
}

// The document core stays layout-free: fontTable substitutes are parsed into
// `WordDocument::font_table_part` here, and the editor installs them into the
// font resolver at its own boundary.

// The shared document-model unit tests include a small number of layout
// assertions. Keep that dependency test-only; it is absent from normal
// headless builds and published runtime dependency graphs.
#[cfg(test)]
pub mod font_measurer {
    pub use jade_docx_layout_engine::font_measurer::*;
}

#[cfg(test)]
pub mod font_resolver {
    pub use jade_docx_layout_engine::font_resolver::*;
}

#[cfg(test)]
pub mod line_metrics {
    pub use jade_docx_layout_engine::line_metrics::*;
}

#[cfg(test)]
pub mod text_extract {
    pub use jade_docx_layout_engine::text_extract::*;
}

/// Options that affect parsing and editing without involving rendering.
#[derive(Clone, Debug)]
pub struct Options {
    /// Whether footnote parts should be parsed into the document model.
    pub render_footnotes: bool,
    /// Whether endnote parts should be parsed into the document model.
    pub render_endnotes: bool,
    /// Whether HTML `w:altChunk` parts should become sanitized document blocks.
    pub render_alt_chunks: bool,
    record_changes: bool,
    revision_author: Option<String>,
    revision_date: Option<String>,
    revision_date_utc: Option<String>,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            render_footnotes: true,
            render_endnotes: true,
            render_alt_chunks: true,
            record_changes: false,
            revision_author: None,
            revision_date: None,
            revision_date_utc: None,
        }
    }
}

impl Options {
    /// Enables or disables tracked-change recording for subsequent edits.
    pub fn set_record_changes(&mut self, value: bool) {
        self.record_changes = value;
    }

    /// Sets the author stored on newly recorded revisions.
    pub fn set_revision_author(&mut self, value: Option<String>) {
        self.revision_author = value;
    }

    /// Sets the revision date string stored on newly recorded revisions.
    pub fn set_revision_date(&mut self, value: Option<String>) {
        self.revision_date = value;
    }

    /// Sets the UTC revision date string stored on newly recorded revisions.
    pub fn set_revision_date_utc(&mut self, value: Option<String>) {
        self.revision_date_utc = value;
    }

    pub(crate) fn record_changes_enabled(&self) -> bool {
        self.record_changes
    }

    pub(crate) fn revision_author_internal(&self) -> Option<String> {
        self.revision_author.clone()
    }

    pub(crate) fn revision_date_internal(&self) -> Option<String> {
        self.revision_date.clone()
    }

    pub(crate) fn revision_date_utc_internal(&self) -> Option<String> {
        self.revision_date_utc.clone()
    }
}

/// The document core does not work fields out.
#[cfg(test)]
pub(crate) fn field_command(
    _kind: &str,
    _range: jade_docx_layout::selection::SelectionRange,
) -> Option<Box<dyn commands::Command>> {
    None
}

/// Nor does it make tables of contents or references.
#[cfg(test)]
pub(crate) fn reference_edit(
    _kind: &str,
    _document: &mut word_document::WordDocument,
    _selection: jade_docx_layout::selection::SelectionRange,
) -> Option<Result<(), String>> {
    None
}

#[cfg(test)]
// Shared document tests also exercise the pure font-dialog state.
#[allow(dead_code)]
#[path = "../../jade-docx-editor/src/font_format.rs"]
pub(crate) mod font_format;

#[cfg(test)]
pub mod line_wrap {
    pub use jade_docx_layout_engine::line_wrap::*;
}
