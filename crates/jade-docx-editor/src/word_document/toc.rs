//! 目次 in the document model: entries generated from the headings in the
//! document's own `toc` styles, put in at the caret, updated in place, and
//! the gallery's tables — 自動作成の目次 and 手動作成目次 — which Word keeps
//! in a content control with their heading.

use super::content_controls::edit::next_sdt_id;
use super::reference_styles::child_element;
use super::references::FieldBlockSlot;
use super::rewrite::{CaretAfter, XmlRewrite};
use super::*;
use crate::commands::insert_paragraph_break::InsertParagraphBreakCommand;
use crate::commands::{Command, CommandContext};

/// The gallery a built-in table's content control names.
const GALLERY: &str = "Table of Contents";

/// A table of the 目次 gallery.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BuiltInToc {
    /// 自動作成の目次 1, headed 内容.
    Automatic1,
    /// 自動作成の目次 2, headed 目次.
    Automatic2,
    /// 手動作成目次: lines to type over, no field.
    Manual,
}

impl BuiltInToc {
    fn heading(self) -> &'static str {
        match self {
            Self::Automatic1 => "内容",
            Self::Automatic2 | Self::Manual => "目次",
        }
    }
}

/// A gallery table in the document: its content control and the paragraphs
/// and tables in it, as body elements.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct BuiltInTocRange {
    control: XmlNodeId,
    start: usize,
    end: usize,
}

/// The entries of a table about to go in: their `w:p` elements.
struct TocParagraphs {
    xml: String,
    /// Headings found: 0 when the one paragraph says there are none.
    entries: usize,
}

/// An update of a table that is already in the document.
#[derive(Clone, Copy)]
struct TocRefresh<'a> {
    instruction: &'a str,
    /// Word for Windows is opening a document whose table is marked dirty.
    /// The view it paints adds no styles, and closes the field on a line of
    /// its own, which counts for pagination and bookmark offsets.
    on_open: bool,
}

/// The list number of a heading, before its entry.
#[derive(Clone, Debug, PartialEq)]
struct HeadingNumber {
    label: String,
    suffix: NumberSuffix,
    /// The number's own fonts, which Word for Windows keeps. The tab and the
    /// heading's text use those of the entry's style.
    fonts: Option<RunFonts>,
}

#[derive(Clone)]
struct TocEntryXml<'a> {
    number: Option<&'a HeadingNumber>,
    style: &'a str,
    /// The paragraph's own left indent in twips.
    indent: Option<i64>,
    /// The paragraph's own tab stops (`w:tab` elements).
    tabs: &'a str,
    /// The field code, in the entry that opens the field.
    instruction: Option<&'a str>,
    closes_field: bool,
    hide_page_number: bool,
    /// The character style of links, for a table of links.
    link: Option<&'a str>,
    /// `\z`: tabs and page numbers are left out of Web Layout.
    web_hidden: bool,
    page_number_separator: Option<&'a str>,
    sequence_page_prefix: Option<&'a str>,
    /// The heading's symbols, by the character each reads as.
    symbols: HashMap<char, String>,
}

/// What stands between a heading's number and its text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum NumberSuffix {
    Tab,
    Space,
    Nothing,
}

impl TocEntryXml<'_> {
    fn build(self, entry: &TocEntry, bookmark: &str) -> String {
        let anchor = xml_escape_attr(bookmark);
        let begin = self.instruction.map_or_else(String::new, |instruction| {
            format!(
                "<w:r><w:fldChar w:fldCharType=\"begin\"/></w:r>\
                 <w:r><w:instrText xml:space=\"preserve\"> {} </w:instrText></w:r>\
                 <w:r><w:fldChar w:fldCharType=\"separate\"/></w:r>",
                xml_escape_text(instruction)
            )
        });
        let end = if self.closes_field {
            "<w:r><w:fldChar w:fldCharType=\"end\"/></w:r>"
        } else {
            ""
        };
        let text_properties = self.link.map_or_else(
            || "<w:rPr><w:noProof/></w:rPr>".to_string(),
            |style| {
                format!(
                    "<w:rPr><w:rStyle w:val=\"{}\"/><w:noProof/></w:rPr>",
                    xml_escape_attr(style)
                )
            },
        );
        let page_properties = if self.web_hidden {
            "<w:rPr><w:noProof/><w:webHidden/></w:rPr>"
        } else {
            "<w:rPr><w:noProof/></w:rPr>"
        };
        let mut contents = String::new();
        if let Some(number) = self.number {
            let label = &number.label;
            let fonts = number.fonts.as_ref().map(number_fonts_xml);
            match (&fonts, number.suffix) {
                (None, NumberSuffix::Space) => {
                    contents.push_str(&text_runs_xml(&format!("{label} "), &text_properties));
                }
                (None, _) => contents.push_str(&text_runs_xml(label, &text_properties)),
                (Some(fonts), suffix) => {
                    let properties =
                        text_properties.replace("<w:noProof/>", &format!("{fonts}<w:noProof/>"));
                    contents.push_str(&text_runs_xml(label, &properties));
                    if suffix == NumberSuffix::Space {
                        contents.push_str(&text_runs_xml(" ", &text_properties));
                    }
                }
            }
            if number.suffix == NumberSuffix::Tab {
                contents.push_str("<w:r><w:rPr><w:noProof/></w:rPr><w:tab/></w:r>");
            }
        }
        contents.push_str(&heading_runs_xml(
            &entry.text,
            &text_properties,
            &self.symbols,
        ));
        if !self.hide_page_number {
            contents.push_str(&match self.page_number_separator {
                None => format!("<w:r>{page_properties}<w:tab/></w:r>"),
                Some(separator) => text_runs_xml(separator, page_properties),
            });
            if let Some(prefix) = self.sequence_page_prefix {
                contents.push_str(&text_runs_xml(prefix, page_properties));
            }
            let switch = if self.link.is_some() { " \\h" } else { "" };
            contents.push_str(&format!(
                "<w:r>{page_properties}<w:fldChar w:fldCharType=\"begin\"/></w:r>\
                 <w:r>{page_properties}<w:instrText xml:space=\"preserve\"> PAGEREF {anchor}{switch} </w:instrText></w:r>\
                 <w:r>{page_properties}<w:fldChar w:fldCharType=\"separate\"/></w:r>\
                 <w:r>{page_properties}<w:t>1</w:t></w:r>\
                 <w:r>{page_properties}<w:fldChar w:fldCharType=\"end\"/></w:r>"
            ));
        }
        if self.link.is_some() {
            contents = format!(
                "<w:hyperlink w:anchor=\"{anchor}\" w:history=\"1\">{contents}</w:hyperlink>"
            );
        }
        let tabs = if self.tabs.is_empty() {
            String::new()
        } else {
            format!("<w:tabs>{}</w:tabs>", self.tabs)
        };
        let indent = self
            .indent
            .map_or_else(String::new, |left| format!("<w:ind w:left=\"{left}\"/>"));
        format!(
            "<w:p><w:pPr><w:pStyle w:val=\"{}\"/>{tabs}{indent}<w:rPr><w:noProof/></w:rPr></w:pPr>{begin}{contents}{end}</w:p>",
            xml_escape_attr(self.style),
        )
    }
}

fn number_fonts_xml(fonts: &RunFonts) -> String {
    let attributes: String = WordDocument::run_font_attributes(fonts)
        .into_iter()
        .filter_map(|(name, value)| Some(format!(" {name}=\"{}\"", xml_escape_attr(value?))))
        .collect();
    format!("<w:rFonts{attributes}/>")
}

/// `text` as runs. A tab or a line break kept from the heading (`\w`, `\x`)
/// is a run child of its own: in `w:t` it would lose its meaning when Word
/// opens the file.
fn text_runs_xml(text: &str, properties: &str) -> String {
    let mut xml = String::new();
    for piece in text.split_inclusive(['\t', '\n']) {
        let (plain, control) = match piece.strip_suffix('\t') {
            Some(plain) => (plain, "<w:tab/>"),
            None => match piece.strip_suffix('\n') {
                Some(plain) => (plain, "<w:br/>"),
                None => (piece, ""),
            },
        };
        if !plain.is_empty() {
            xml.push_str(&format!(
                "<w:r>{properties}<w:t xml:space=\"preserve\">{}</w:t></w:r>",
                xml_escape_text(plain)
            ));
        }
        if !control.is_empty() {
            xml.push_str(&format!("<w:r>{properties}{control}</w:r>"));
        }
    }
    xml
}

/// The `w:sym` of each symbol in `paragraph`, by the character it reads as.
fn symbol_elements(paragraph: &Paragraph) -> HashMap<char, String> {
    (paragraph.runs.iter().flat_map(|run| run.symbols()))
        .filter(|symbol| symbol.element_name() == "w:sym")
        .map(|symbol| {
            let attributes: String = (symbol.attributes.iter())
                .map(|(name, value)| format!(" {name}=\"{}\"", xml_escape_attr(value)))
                .collect();
            (symbol.character, format!("<w:sym{attributes}/>"))
        })
        .collect()
}

/// [`text_runs_xml`] of a heading's text, whose symbols keep their fonts.
fn heading_runs_xml(text: &str, properties: &str, symbols: &HashMap<char, String>) -> String {
    let mut xml = String::new();
    let mut from = 0;
    for (at, ch) in text.char_indices() {
        if let Some(symbol) = symbols.get(&ch) {
            xml.push_str(&text_runs_xml(&text[from..at], properties));
            xml.push_str(&format!("<w:r>{properties}{symbol}</w:r>"));
            from = at + ch.len_utf8();
        }
    }
    xml.push_str(&text_runs_xml(&text[from..], properties));
    xml
}

/// The `TOC` field code of `options`, as Word writes its switches.
fn toc_instruction(options: &TocOptions) -> String {
    let mut code = String::from("TOC");
    // A table of figures is sourced from matching SEQ caption fields, not
    // heading outline levels, so do not synthesize a conflicting `\o`. Nor
    // has a table of `\t`'s styles alone a range.
    if options.caption_label.is_none()
        && !options.use_toc_entry_fields
        && options.outline_max >= options.outline_min.max(1)
    {
        code.push_str(&format!(
            " \\o \"{}-{}\"",
            options.outline_min, options.outline_max
        ));
    }
    if options.hyperlinks {
        code.push_str(" \\h");
    }
    // `\z` only controls Web Layout visibility and does not alter our paged
    // output, but retaining Word's default generated switch improves
    // round-trip fidelity.
    code.push_str(" \\z");
    if let Some(caption_label) = &options.caption_label {
        let switch = if options.omit_caption_label_and_number {
            "\\a"
        } else {
            "\\c"
        };
        code.push_str(&format!(" {switch} \"{caption_label}\""));
    }
    if options.use_toc_entry_fields {
        code.push_str(" \\f");
        if let Some(identifier) = &options.toc_entry_identifier {
            code.push(' ');
            code.push_str(identifier);
        }
        if let Some((min, max)) = options.toc_entry_levels {
            code.push_str(&format!(" \\l \"{min}-{max}\""));
        }
    }
    if options.use_applied_outline_levels {
        code.push_str(" \\u");
    }
    if !options.custom_style_levels.is_empty() {
        let mapping = options
            .custom_style_levels
            .iter()
            .flat_map(|(style, level)| [style.clone(), level.to_string()])
            .collect::<Vec<_>>()
            .join(",");
        code.push_str(&format!(" \\t \"{mapping}\""));
    }
    if let Some(separator) = page_number_separator(options) {
        code.push_str(&format!(" \\p \"{separator}\""));
    }
    if let Some(sequence) = &options.sequence_page_number {
        code.push_str(&format!(" \\s \"{}\"", sequence.identifier));
        if let Some(separator) = &sequence.separator {
            code.push_str(&format!(" \\d \"{separator}\""));
        }
    }
    if options.preserve_tabs {
        code.push_str(" \\w");
    }
    if options.preserve_line_breaks {
        code.push_str(" \\x");
    }
    if let Some(bookmark_name) = &options.bookmark_name {
        code.push_str(&format!(" \\b \"{bookmark_name}\""));
    }
    if options.hide_page_numbers {
        code.push_str(" \\n");
    } else if let Some((min, max)) = options.hide_page_number_levels {
        code.push_str(&format!(" \\n \"{min}-{max}\""));
    }
    code
}

/// Word uses only the first `\p` character. Normalize programmatic command
/// input too, rather than relying only on the DOCX parser.
fn page_number_separator(options: &TocOptions) -> Option<String> {
    options
        .page_number_separator
        .as_deref()
        .map(|separator| separator.chars().take(1).collect())
}

fn has_switch(instruction: &str, switch: &str) -> bool {
    instruction
        .split_whitespace()
        .any(|word| word.eq_ignore_ascii_case(switch))
}

impl WordDocument {
    /// Inserts a generated table of contents after `after_paragraph`, a
    /// top-level body paragraph (the last one when out of range). See
    /// [`Self::insert_table_of_contents_with_leader`].
    pub fn insert_table_of_contents(
        &mut self,
        after_paragraph: usize,
        options: &TocOptions,
    ) -> Result<usize, String> {
        let after = after_paragraph.min(self.paragraph_count().saturating_sub(1));
        self.insert_table_of_contents_with_leader(after, options, "dot")
    }

    /// Inserts a table of contents after `after_paragraph`, whose entries'
    /// tabs have `leader` (`dot`, `hyphen`, `underscore`, `none`).
    ///
    /// Headings are collected via [`Document::generate_outline`]; each
    /// becomes a paragraph in the document's `toc N` style with a `PAGEREF`
    /// page number, and the whole is a `TOC` field an update finds again.
    /// Headings without a `_Toc…` bookmark get one. Returns the number of
    /// entries; without headings the field shows Word's placeholder.
    pub fn insert_table_of_contents_with_leader(
        &mut self,
        after_paragraph: usize,
        options: &TocOptions,
        leader: &str,
    ) -> Result<usize, String> {
        let slot = if self.paragraph_count() == 0 {
            self.toc_slot(0, None)
        } else {
            self.toc_slot_beside(self.toc_body_index(after_paragraph)?, true)
        };
        self.recording_new_blocks(slot.body_index, |document| {
            document.insert_toc_in(slot, options, leader, None)
        })
    }

    /// Inserts a table of contents at the caret, as Word does: before the
    /// paragraph when the caret is at its start or it is empty, after it at
    /// its end, and between its halves inside it. In another table the new
    /// one goes after that. Returns the entries and where the caret goes,
    /// after the table.
    pub fn insert_table_of_contents_at(
        &mut self,
        at: TextPosition,
        options: &TocOptions,
        leader: &str,
    ) -> Result<(usize, SelectionRange), String> {
        Self::validate_toc_input(options, leader)?;
        let slot = self.toc_slot_at(at)?;
        let before = self.body_element_count();
        let entries = self.recording_new_blocks(slot.body_index, |document| {
            document.insert_toc_in(slot, options, leader, None)
        })?;
        let after = slot.body_index + self.body_element_count() - before;
        Ok((entries, self.caret_at_body_element(after)))
    }

    /// Puts a table of the 目次 gallery at the caret (see
    /// [`Self::insert_table_of_contents_at`]), or in the place of the one
    /// the document has. Returns where the caret goes, after the table.
    pub fn insert_built_in_table_of_contents(
        &mut self,
        at: TextPosition,
        kind: BuiltInToc,
    ) -> Result<SelectionRange, String> {
        let existing = self.built_in_toc_ranges().into_iter().next();
        if existing.is_some() && self.recording_revision_session().is_some() {
            // What goes and what comes are recorded together.
            let mut selection = Some(SelectionRange::collapsed(at));
            let inserted =
                self.recording_by_comparison(&mut selection, |document, selection| {
                    let inserted = document.insert_built_in_table_of_contents(at, kind)?;
                    *selection = Some(inserted);
                    Ok::<_, String>(inserted)
                })?;
            return Ok(selection.unwrap_or(inserted));
        }
        let slot = match existing {
            Some(range) => {
                let caret = self.remove_built_in_toc(range)?;
                self.toc_slot_at(caret)?
            }
            None => self.toc_slot_at(at)?,
        };
        let heading_style = self.reference_style_or_western(ReferenceStyle::TocHeading);
        let language = "<w:lang w:val=\"ja-JP\"/>";
        let heading = format!(
            "<w:p><w:pPr><w:pStyle w:val=\"{}\"/></w:pPr><w:r><w:rPr>{language}</w:rPr><w:t>{}</w:t></w:r></w:p>",
            xml_escape_attr(&heading_style),
            kind.heading(),
        );
        let next_id = self.raw_document.as_ref().map_or(1, next_sdt_id);
        let paragraphs = if kind == BuiltInToc::Manual {
            let mut lines = String::new();
            for number in 1..=6u8 {
                let level = (number - 1) % 3 + 1;
                let style = self.reference_style_or_western(ReferenceStyle::Toc(level));
                lines.push_str(&format!(
                    "<w:p><w:pPr><w:pStyle w:val=\"{style}\"/></w:pPr>\
                     <w:sdt><w:sdtPr><w:id w:val=\"{id}\"/><w:temporary/><w:showingPlcHdr/></w:sdtPr>\
                     <w:sdtContent><w:r><w:t>章のタイトル (レベル {level}) を入力してください</w:t></w:r></w:sdtContent></w:sdt>\
                     <w:r><w:ptab w:relativeTo=\"margin\" w:alignment=\"right\" w:leader=\"dot\"/></w:r>\
                     <w:r><w:rPr>{language}</w:rPr><w:t>{number}</w:t></w:r></w:p>",
                    style = xml_escape_attr(&style),
                    id = next_id + i64::from(number),
                ));
            }
            format!("{heading}{lines}")
        } else {
            // The control's last paragraph closes the field, as Word's does.
            let entries = self.toc_paragraphs(
                &TocOptions::headings(1, 3),
                "dot",
                None,
                slot.tab_twips,
                true,
            )?;
            format!(
                "{heading}{}<w:p><w:r><w:rPr><w:b/><w:bCs/>{language}</w:rPr><w:fldChar w:fldCharType=\"end\"/></w:r></w:p>",
                entries.xml
            )
        };
        let control = format!(
            "<w:sdt><w:sdtPr><w:rPr>{language}</w:rPr><w:id w:val=\"{next_id}\"/>\
             <w:docPartObj><w:docPartGallery w:val=\"{GALLERY}\"/><w:docPartUnique/></w:docPartObj></w:sdtPr>\
             <w:sdtEndPr><w:rPr><w:b/><w:bCs/></w:rPr></w:sdtEndPr><w:sdtContent>"
        );
        let inserted = self.insert_generated_paragraphs(
            slot.body_index,
            slot.location,
            &paragraphs,
            Some((&control, "</w:sdtContent></w:sdt>")),
        )?;
        self.record_inserted_blocks(slot.body_index, inserted)?;
        Ok(self.caret_at_body_element(slot.body_index + inserted))
    }

    /// Updates the first table of contents in the document (Word's References ▸
    /// Update Table). See [`Self::update_table_of_contents_at`].
    pub fn update_table_of_contents(&mut self) -> Result<usize, String> {
        self.update_table_of_contents_at(0)
    }

    /// Updates the `index`-th table of contents (tables of figures among
    /// them) from its own field instruction, keeping its tab leader, its
    /// content control and heading. Returns the number of entries. Errors
    /// (leaving the document unchanged) when there is no such field or it
    /// is locked.
    pub fn update_table_of_contents_at(&mut self, index: usize) -> Result<usize, String> {
        let block = self
            .tables_of_contents()
            .into_iter()
            .nth(index)
            .ok_or_else(|| "no table of contents found to update".to_string())?;
        self.update_table_of_contents_block(&block, false)
    }

    fn update_table_of_contents_block(
        &mut self,
        block: &FieldBlock,
        on_open: bool,
    ) -> Result<usize, String> {
        if self.validate_field_block(block)? {
            return Err("the table of contents is locked".to_string());
        }
        let options = crate::document::parse_toc_switches(&block.instruction);
        let leader = self.toc_leader(block);
        Self::validate_toc_input(&options, &leader)?;
        self.replace_field_block_content(block, |document, slot| {
            let refresh = TocRefresh {
                instruction: &block.instruction,
                on_open,
            };
            document.insert_toc_in(slot, &options, &leader, Some(refresh))
        })
    }

    /// Windows Word refreshes a dirty TOC on open, even if the saved
    /// result already has text. A dirty nested PAGEREF is independent.
    pub(super) fn refresh_dirty_tables_of_contents(&mut self) {
        let blocks = self.tables_of_contents();
        if blocks.is_empty() || self.document_protection().is_some_and(|p| p.enforced) {
            return;
        }
        // In reverse order an inserted entry cannot move an earlier block.
        for block in blocks.iter().rev() {
            let Some(raw) = self.raw_document.as_ref() else {
                return;
            };
            let Some(first) = self
                .paragraph(block.start)
                .and_then(|p| p.node_id)
                .and_then(|id| raw.element(id))
            else {
                continue;
            };
            let mut begin = None;
            Self::visit_field_markers(first, &mut |marker| {
                if let FieldMarker::Begin(id, locked) = marker {
                    begin.get_or_insert((id, locked));
                }
            });
            let Some((id, false)) = begin else { continue };
            let dirty = raw.element(id).is_some_and(|element| {
                element.attributes.iter().any(|attr| {
                    attr.name == "w:dirty" && matches!(attr.value.as_str(), "1" | "true" | "on")
                })
            });
            if !dirty
                || self
                    .edit_refusal(
                        TextPosition::new(block.start, 0),
                        TextPosition::new(block.end, self.rendered_paragraph_len(block.end)),
                        true,
                    )
                    .is_some()
            {
                continue;
            }
            // A regeneration can fail after removing the saved result.
            // Fall back to it atomically, including bookmarks and node IDs.
            if let Some(snapshot) = self.snapshot() {
                if self.update_table_of_contents_block(block, true).is_err() {
                    self.restore_snapshot(snapshot);
                }
            }
        }
    }

    /// Replaces the `index`-th table of contents with one built from new
    /// options — the 目次 dialog's OK on an existing table.
    pub fn replace_table_of_contents(
        &mut self,
        index: usize,
        options: &TocOptions,
        leader: &str,
    ) -> Result<usize, String> {
        let block = self
            .tables_of_contents()
            .into_iter()
            .nth(index)
            .ok_or_else(|| "no table of contents found to replace".to_string())?;
        Self::validate_toc_input(options, leader)?;
        self.replace_field_block_content(&block, |document, slot| {
            document.insert_toc_in(slot, options, leader, None)
        })
    }

    /// 目次の削除: takes out the `index`-th table of contents — those of
    /// [`Self::tables_of_contents`], then of
    /// [`Self::manual_tables_of_contents`] — or, for `None`, the one around
    /// `at`, else the first one. A
    /// gallery table goes with its content control and heading. Text after
    /// the field in its last paragraph stays. Returns where the caret goes.
    pub fn remove_table_of_contents(
        &mut self,
        index: Option<usize>,
        at: TextPosition,
    ) -> Result<SelectionRange, String> {
        let mut tables = self.tables_of_contents();
        let fields = tables.len();
        let manual = self.manual_tables_of_contents();
        tables.extend(manual.iter().cloned());
        let index = index
            .or_else(|| self.table_of_contents_at(at.paragraph))
            .or_else(|| {
                let manual = self.manual_table_of_contents_at(at.paragraph)?;
                Some(fields + manual)
            })
            .unwrap_or(0);
        let block = tables
            .get(index)
            .ok_or_else(|| "no table of contents found to remove".to_string())?;
        let caret = match self.built_in_toc_around(block.start) {
            Some(range) => self.remove_built_in_toc(range)?,
            None => self.remove_toc_field(block)?,
        };
        Ok(SelectionRange::collapsed(caret))
    }

    /// The gallery's 手動作成目次 tables, by their paragraphs. They have no
    /// field, so their instruction is empty and nothing updates them.
    pub fn manual_tables_of_contents(&self) -> Vec<FieldBlock> {
        let fields: Vec<_> = self
            .tables_of_contents()
            .iter()
            .filter_map(|block| self.built_in_toc_around(block.start))
            .collect();
        self.built_in_toc_ranges()
            .into_iter()
            .filter(|range| !fields.contains(range))
            .filter_map(|range| {
                Some(FieldBlock {
                    start: self.bookmark_surface_index(range.start)?,
                    end: self.bookmark_last_surface_index(range.end)?,
                    instruction: String::new(),
                })
            })
            .collect()
    }

    /// The 手動作成目次 a paragraph is in, by its order among them.
    pub fn manual_table_of_contents_at(&self, paragraph: usize) -> Option<usize> {
        self.manual_tables_of_contents()
            .iter()
            .position(|table| (table.start..=table.end).contains(&paragraph))
    }

    /// Whether there is a table [`Self::remove_table_of_contents`] can take
    /// out: a table of contents' field, or a table of the gallery (a
    /// 手動作成目次 has no field).
    pub fn has_table_of_contents(&self) -> bool {
        !self.tables_of_contents().is_empty() || !self.manual_tables_of_contents().is_empty()
    }

    /// The document's tables of contents and of figures, in order.
    pub fn tables_of_contents(&self) -> Vec<FieldBlock> {
        self.field_blocks()
            .into_iter()
            .filter(|block| field_instruction_is_toc(&block.instruction))
            .collect()
    }

    /// The table of contents (or figures) a paragraph is in, by its order:
    /// one of its lines, or any paragraph of its content control. The
    /// paragraph after the lines that only holds the field's end is not in
    /// a table without a control.
    pub fn table_of_contents_at(&self, paragraph: usize) -> Option<usize> {
        let control = self.built_in_toc_around(paragraph);
        self.tables_of_contents().iter().position(|block| {
            let end = block.end - usize::from(self.field_block_closes_in_next_paragraph(block));
            (block.start..=end).contains(&paragraph)
                || control.is_some() && control == self.built_in_toc_around(block.start)
        })
    }

    /// Whether a table of contents is one of the gallery's, in its content
    /// control.
    pub fn is_built_in_table_of_contents(&self, block: &FieldBlock) -> bool {
        self.built_in_toc_around(block.start).is_some()
    }

    /// The tab leader a table of contents' entries have: the first right
    /// tab's of an entry or of its style (`none` when that names no
    /// leader), `dot` when there is no right tab.
    pub fn toc_leader(&self, block: &FieldBlock) -> String {
        let leader = |tab: &TabStop| tab.leader.clone().unwrap_or_else(|| "none".to_string());
        (block.start..=block.end)
            .filter_map(|index| self.paragraph(index))
            .filter_map(|paragraph| paragraph.properties.as_ref())
            .find_map(|properties| {
                properties
                    .tabs
                    .iter()
                    .find(|tab| tab.kind.as_deref() == Some("right"))
                    .map(leader)
                    .or_else(|| {
                        self.style_right_tab(properties.style.as_deref()?)
                            .as_ref()
                            .map(leader)
                    })
            })
            .unwrap_or_else(|| "dot".to_string())
    }

    /// Whether a paragraph is set as an entry of a table of contents or of
    /// figures.
    pub(super) fn is_table_of_contents_entry(&self, paragraph: usize) -> bool {
        let Some(properties) = self
            .paragraph(paragraph)
            .and_then(|paragraph| paragraph.properties.as_ref())
        else {
            return false;
        };
        properties
            .tabs
            .iter()
            .any(|tab| tab.kind.as_deref() == Some("right"))
            || properties.style.as_deref().is_some_and(|style| {
                (1..=9)
                    .map(ReferenceStyle::Toc)
                    .chain([ReferenceStyle::TableOfFigures])
                    .any(|entry| {
                        self.reference_style_id(entry).as_deref() == Some(style)
                            || entry.western_id() == style
                    })
            })
    }

    fn style_right_tab(&self, style: &str) -> Option<TabStop> {
        self.styles_part
            .as_ref()?
            .resolve_paragraph_properties(style)?
            .tabs
            .into_iter()
            .find(|tab| tab.kind.as_deref() == Some("right"))
    }

    fn reference_style_or_western(&mut self, style: ReferenceStyle) -> String {
        self.ensure_reference_style(style)
            .unwrap_or_else(|| style.western_id())
    }

    fn toc_body_index(&self, paragraph: usize) -> Result<usize, String> {
        self.top_level_body_index(paragraph)
            .ok_or_else(|| "tables of contents go beside top-level body paragraphs".to_string())
    }

    /// The start of the first paragraph of a body element, or the end of
    /// the document when there is none after the table.
    fn caret_at_body_element(&self, element: usize) -> SelectionRange {
        let position = self
            .bookmark_surface_index(element)
            .map(|surface| TextPosition::new(surface, 0))
            .or_else(|| {
                let last = self.bookmark_last_surface_index(element.checked_sub(1)?)?;
                let length = self.paragraph(last).map_or(0, paragraph_text_len);
                Some(self.model_to_rendered_text_position(TextPosition::new(last, length)))
            })
            .unwrap_or(TextPosition::new(0, 0));
        SelectionRange::collapsed(position)
    }

    fn toc_slot(&self, body_index: usize, location: Option<(XmlNodeId, usize)>) -> FieldBlockSlot {
        FieldBlockSlot {
            body_index,
            location,
            tab_twips: self.field_tab_position_twips_at(body_index),
            closed: false,
        }
    }

    /// The slot beside a body element in the XML it is in, before it or
    /// after it.
    fn toc_slot_beside(&self, body_index: usize, after: bool) -> FieldBlockSlot {
        let (body_index, location) = self.block_place(body_index, after);
        self.toc_slot(body_index, location)
    }

    fn xml_location(&self, id: XmlNodeId, after: bool) -> Option<(XmlNodeId, usize)> {
        let raw = self.raw_document.as_ref()?;
        let index = *raw.path(id)?.as_slice().last()?;
        Some((raw.parent_id(id)?, index + usize::from(after)))
    }

    /// Where a table inserted at the caret goes, the paragraph split there
    /// when the caret is inside its text.
    fn toc_slot_at(&mut self, at: TextPosition) -> Result<FieldBlockSlot, String> {
        if self.paragraph_count() == 0 {
            return Ok(self.toc_slot(0, None));
        }
        let paragraph = at.paragraph.min(self.paragraph_count() - 1);
        let body_index = self.toc_body_index(paragraph)?;
        if self.control_refusing_blocks(body_index).is_some() {
            return Ok(self.toc_slot_beside(body_index, true));
        }
        let control = (self.toc_control_ranges().into_iter())
            .find(|range| (range.start..=range.end).contains(&body_index));
        if let Some(range) = control {
            let location = self.xml_location(range.control, true);
            return Ok(self.toc_slot(range.end + 1, location));
        }
        let blocks = self.field_blocks();
        if let Some(block) = blocks
            .into_iter()
            .find(|block| (block.start..=block.end).contains(&paragraph))
        {
            let closed = self.field_block_closes_in_next_paragraph(&block);
            if closed {
                // The new table is no part of this one: close it first.
                self.close_field_block_in_last_line(&block)?;
            }
            let beside =
                closed && paragraph == block.end || paragraph == block.start && at.offset == 0;
            if !beside {
                let last = self.toc_body_index(block.end - usize::from(closed))?;
                return Ok(self.toc_slot_beside(last, true));
            }
        }
        let length = self.paragraph(paragraph).map_or(0, paragraph_text_len);
        let offset = self
            .rendered_to_model_text_position(TextPosition::new(paragraph, at.offset))
            .offset;
        if offset == 0 {
            return Ok(self.toc_slot_beside(body_index, false));
        }
        if offset < length {
            let mut selection = Some(SelectionRange::collapsed(at));
            InsertParagraphBreakCommand::new(SelectionRange::collapsed(at))
                .apply(&mut CommandContext::new(self, &mut selection))
                .map_err(|error| error.to_string())?;
        }
        Ok(self.toc_slot_beside(body_index, true))
    }

    /// Moves the end of a field that closes at the start of the paragraph
    /// after its last line to the end of that line: the same field, and the
    /// place between the two is outside it.
    fn close_field_block_in_last_line(&mut self, block: &FieldBlock) -> Result<(), String> {
        let marker = self
            .field_block_end_marker(block)
            .ok_or("the field's end is unavailable")?;
        let line = self
            .paragraph(block.end - 1)
            .and_then(|paragraph| paragraph.node_id)
            .ok_or("the field's last line is unavailable")?;
        let mut rewrite: XmlRewrite = Box::new(move |raw, _| {
            remove_element(raw, marker)?;
            let end = raw
                .element(line)
                .ok_or("the field's last line is unavailable")?;
            let at = end.children.len();
            let run =
                super::rewrite::xml_fragment(raw, "<w:r><w:fldChar w:fldCharType=\"end\"/></w:r>")
                    .pop()
                    .ok_or("the field's end is unavailable")?;
            raw.insert_node(line, at, run)
                .map_err(|error| error.to_string())?;
            Ok(CaretAfter::Keep)
        });
        self.rewrite_document_xml(&mut rewrite).map(|_| ())
    }

    /// The gallery tables there are: not one that is recorded as deleted,
    /// which only stays until the changes are decided.
    fn built_in_toc_ranges(&self) -> Vec<BuiltInTocRange> {
        /// Whether the code of its field, the lines of a manual table, or
        /// all of it when it has neither, is recorded as deleted.
        fn is_struck(control: &XmlElement) -> bool {
            // Whether the codes and lines, and the runs, are deleted.
            type Found = (Vec<bool>, Vec<bool>);
            fn collect(element: &XmlElement, deleted: bool, found: &mut Found) {
                for node in &element.children {
                    let XmlNode::Element(child) = node else {
                        continue;
                    };
                    let is_table = || {
                        child.children.iter().any(|node| {
                            matches!(node, XmlNode::Text(code) if field_instruction_is_toc(code))
                        })
                    };
                    match child.name.as_str() {
                        "w:instrText" | "w:delInstrText" if is_table() => found.0.push(deleted),
                        "w:ptab" => found.0.push(deleted),
                        "w:r" => {
                            found.1.push(deleted);
                            collect(child, deleted, found);
                        }
                        "w:del" | "w:moveFrom" => collect(child, true, found),
                        _ => collect(child, deleted, found),
                    }
                }
            }
            let mut found = Found::default();
            collect(control, false, &mut found);
            let (codes, runs) = found;
            let parts = if codes.is_empty() { runs } else { codes };
            !parts.is_empty() && parts.into_iter().all(|deleted| deleted)
        }
        let mut ranges = self.toc_control_ranges();
        ranges.retain(|range| {
            let raw = self.raw_document.as_ref();
            !raw.and_then(|raw| raw.element(range.control))
                .is_some_and(is_struck)
        });
        ranges
    }

    /// The gallery tables of the body, in order.
    fn toc_control_ranges(&self) -> Vec<BuiltInTocRange> {
        fn controls(element: &XmlElement, found: &mut Vec<XmlNodeId>) {
            for node in &element.children {
                let XmlNode::Element(child) = node else {
                    continue;
                };
                match child.name.as_str() {
                    "w:sdt" if is_gallery_table(child) => found.push(child.id),
                    "w:sdt" | "w:sdtContent" | "w:body" => controls(child, found),
                    _ => {}
                }
            }
        }
        fn is_gallery_table(control: &XmlElement) -> bool {
            child_element(control, "w:sdtPr")
                .and_then(|properties| {
                    child_element(properties, "w:docPartObj")
                        .or_else(|| child_element(properties, "w:docPartList"))
                })
                .and_then(|part| child_element(part, "w:docPartGallery"))
                .is_some_and(|gallery| {
                    gallery
                        .attributes
                        .iter()
                        .any(|attribute| attribute.name == "w:val" && attribute.value == GALLERY)
                })
        }
        let (Some(raw), Some(body)) = (
            self.raw_document.as_ref(),
            self.document
                .as_ref()
                .and_then(|document| document.body.as_ref()),
        ) else {
            return Vec::new();
        };
        let mut found = Vec::new();
        controls(raw.root(), &mut found);
        if found.is_empty() {
            return Vec::new();
        }
        let paths: Vec<_> = body
            .elements
            .iter()
            .map(|element| {
                let id = match element {
                    BodyElement::Paragraph(paragraph) => paragraph.node_id,
                    BodyElement::Table(table) => table.node_id,
                    BodyElement::Math(_) => None,
                };
                id.and_then(|id| raw.path(id))
            })
            .collect();
        found
            .into_iter()
            .filter_map(|control| {
                let prefix = raw.path(control)?;
                let inside = |path: &Option<jade_docx_reader::docx_xml::XmlNodePath>| {
                    path.as_ref()
                        .is_some_and(|path| path.as_slice().starts_with(prefix.as_slice()))
                };
                Some(BuiltInTocRange {
                    control,
                    start: paths.iter().position(inside)?,
                    end: paths.iter().rposition(inside)?,
                })
            })
            .collect()
    }

    fn built_in_toc_around(&self, paragraph: usize) -> Option<BuiltInTocRange> {
        let ParagraphSurface::Body { path } = self.paragraph_surfaces.get(paragraph)? else {
            return None;
        };
        let Some(PathEntry::Element(element)) = path.first() else {
            return None;
        };
        self.built_in_toc_ranges()
            .into_iter()
            .find(|range| (range.start..=range.end).contains(element))
    }

    /// Takes out a gallery table with its content control. Its last
    /// paragraph stays when it has text after the field, or ends a section.
    /// Returns the start of what follows.
    fn remove_built_in_toc(&mut self, range: BuiltInTocRange) -> Result<TextPosition, String> {
        let raw = self
            .raw_document
            .as_ref()
            .ok_or("document XML is unavailable")?;
        let locked = raw
            .element(range.control)
            .and_then(|control| child_element(control, "w:sdtPr"))
            .and_then(|properties| child_element(properties, "w:lock"))
            .is_some_and(|lock| {
                lock.attributes.iter().any(|attribute| {
                    attribute.name == "w:val"
                        && matches!(attribute.value.as_str(), "sdtLocked" | "sdtContentLocked")
                })
            });
        if locked {
            return Err("the table of contents is locked".to_string());
        }
        let block = self.tables_of_contents().into_iter().find(|block| {
            self.built_in_toc_around(block.start) == Some(range)
                && self
                    .toc_body_index(block.end)
                    .is_ok_and(|end| end == range.end)
        });
        let kept = match &block {
            Some(block) => {
                self.validate_toc_removal(block)?;
                let marker = self
                    .field_block_end_marker(block)
                    .ok_or("the field's end is unavailable")?;
                self.paragraph_after_field(block, marker)?
            }
            None => self
                .document
                .as_ref()
                .and_then(|document| document.body.as_ref())
                .and_then(|body| body.elements.get(range.end))
                .and_then(BodyElement::as_paragraph)
                .and_then(|paragraph| raw.element(paragraph.node_id?))
                .map(properties_alone)
                .filter(ends_section),
        };
        self.replace_xml_children(vec![range.control], kept, range.start)
    }

    fn validate_toc_removal(&self, block: &FieldBlock) -> Result<(), String> {
        self.validate_field_block(block)?;
        if self.field_block_containers(block).is_empty() {
            Ok(())
        } else {
            Err("the table of contents is inside an inline content control".into())
        }
    }

    /// Takes out a table's field: its lines, and its end from the paragraph
    /// after them.
    fn remove_toc_field(&mut self, block: &FieldBlock) -> Result<TextPosition, String> {
        self.validate_toc_removal(block)?;
        let marker = self
            .field_block_end_marker(block)
            .ok_or("the field's end is unavailable")?;
        let start = self.toc_body_index(block.start)?;
        let kept = if self.field_block_closes_in_next_paragraph(block) {
            let raw = self
                .raw_document
                .as_ref()
                .ok_or("document XML is unavailable")?;
            let mut last = self
                .paragraph(block.end)
                .and_then(|paragraph| paragraph.node_id)
                .and_then(|id| raw.element(id))
                .cloned()
                .ok_or("the field's last paragraph is unavailable")?;
            drop_marker(&mut last, marker);
            Some(last)
        } else {
            self.paragraph_after_field(block, marker)?
        };
        let lines = (block.start..=block.end)
            .map(|index| {
                self.paragraph(index)
                    .and_then(|paragraph| paragraph.node_id)
            })
            .collect::<Option<Vec<_>>>()
            .ok_or("the field's paragraphs are unavailable")?;
        self.replace_xml_children(lines, kept, start)
    }

    /// The paragraph that is left of a table's lines: the text before the
    /// field in its first and after it in its last, and the section break
    /// that one has. `None` when they are the table's alone.
    fn paragraph_after_field(
        &self,
        block: &FieldBlock,
        end: XmlNodeId,
    ) -> Result<Option<XmlElement>, String> {
        let raw = self
            .raw_document
            .as_ref()
            .ok_or("document XML is unavailable")?;
        let paragraph = |index| {
            self.paragraph(index)
                .and_then(|paragraph| paragraph.node_id)
                .and_then(|id| raw.element(id))
                .ok_or("the field's paragraphs are unavailable")
        };
        let mut begin = None;
        Self::visit_field_markers(paragraph(block.start)?, &mut |marker| {
            if let FieldMarker::Begin(id, _) = marker {
                begin.get_or_insert(id);
            }
        });
        let begin = begin.ok_or("the field's start is unavailable")?;
        let mut content = Self::field_boundary_slice(raw, paragraph(block.start)?, begin, true)?;
        content.extend(Self::field_boundary_slice(
            raw,
            paragraph(block.end)?,
            end,
            false,
        )?);
        let mut last = properties_alone(paragraph(block.end)?);
        if content.is_empty() && !ends_section(&last) {
            return Ok(None);
        }
        last.children.extend(content);
        Ok(Some(last))
    }

    /// Replaces sibling XML nodes, which hold body elements from `start`, by
    /// one paragraph or nothing, and reads the document back. The body
    /// keeps a paragraph.
    fn replace_xml_children(
        &mut self,
        nodes: Vec<XmlNodeId>,
        kept: Option<XmlElement>,
        start: usize,
    ) -> Result<TextPosition, String> {
        let mut rewrite: XmlRewrite = Box::new(move |raw, _| {
            let first = *nodes.first().ok_or("the table is unavailable")?;
            let parent = raw.parent_id(first).ok_or("the table is unavailable")?;
            let at = *raw
                .path(first)
                .and_then(|path| path.as_slice().last().copied())
                .as_ref()
                .ok_or("the table is unavailable")?;
            for node in &nodes {
                let path = raw.path(*node).ok_or("the table is unavailable")?;
                raw.remove_node(&path).map_err(|error| error.to_string())?;
            }
            let bare = raw.element(parent).is_some_and(|parent| {
                !parent.children.iter().any(|node| {
                    matches!(node, XmlNode::Element(element)
                        if matches!(element.name.as_str(), "w:p" | "w:tbl" | "w:sdt"))
                })
            });
            let kept = match &kept {
                Some(kept) => Some(XmlNode::Element(kept.clone())),
                None if bare => super::rewrite::xml_fragment(raw, "<w:p/>").pop(),
                None => None,
            };
            if let Some(kept) = kept {
                raw.insert_node(parent, at, kept)
                    .map_err(|error| error.to_string())?;
            }
            Ok(CaretAfter::Keep)
        });
        self.rewrite_document_xml(&mut rewrite)?;
        Ok(self.caret_at_body_element(start).focus)
    }

    /// Builds a table's paragraphs from the headings as they are and puts
    /// them in a slot. Returns the number of entries.
    fn insert_toc_in(
        &mut self,
        slot: FieldBlockSlot,
        options: &TocOptions,
        leader: &str,
        refresh: Option<TocRefresh<'_>>,
    ) -> Result<usize, String> {
        Self::validate_toc_input(options, leader)?;
        let paragraphs =
            self.toc_paragraphs(options, leader, refresh, slot.tab_twips, slot.closed)?;
        self.insert_generated_paragraphs(slot.body_index, slot.location, &paragraphs.xml, None)?;
        Ok(paragraphs.entries)
    }

    /// The entry paragraphs of a table of contents over the headings as
    /// they are, each given a `_Toc…` bookmark when it has none. The last
    /// closes the field, unless the paragraph after them does (`closed`).
    fn toc_paragraphs(
        &mut self,
        options: &TocOptions,
        leader: &str,
        refresh: Option<TocRefresh<'_>>,
        text_width_twips: i64,
        closed: bool,
    ) -> Result<TocParagraphs, String> {
        // Updating the result does not edit the field's code. Keep switches
        // that TocOptions does not model, including general format switches.
        let instruction =
            refresh.map_or_else(|| self.toc_code(options), |r| r.instruction.to_string());
        let on_open = refresh.is_some_and(|refresh| refresh.on_open);
        let options = &self.with_style_ids(options);
        let mut entries = self
            .document
            .as_ref()
            .map(|document| document.generate_outline(options))
            .unwrap_or_default();
        // Word does not fail when a table collects no headings: it inserts
        // the field with a placeholder result, which an update replaces.
        if entries.is_empty() {
            let end = if closed {
                ""
            } else {
                "<w:r><w:fldChar w:fldCharType=\"end\"/></w:r>"
            };
            return Ok(TocParagraphs {
                xml: format!(
                    "<w:p><w:r><w:fldChar w:fldCharType=\"begin\"/></w:r>\
                     <w:r><w:instrText xml:space=\"preserve\"> {} </w:instrText></w:r>\
                     <w:r><w:fldChar w:fldCharType=\"separate\"/></w:r>\
                     <w:r><w:t xml:space=\"preserve\">目次項目が見つかりません。</w:t></w:r>{end}</w:p>",
                    xml_escape_text(&instruction)
                ),
                entries: 0,
            });
        }
        self.anchor_toc_entries(&mut entries)?;
        let numbers = if options.caption_label.is_none() && !options.use_toc_entry_fields {
            self.heading_numbers(&entries)
        } else {
            HashMap::new()
        };
        let link = options
            .hyperlinks
            .then(|| self.toc_style(ReferenceStyle::Hyperlink, on_open));
        let web_hidden = has_switch(&instruction, "\\z");
        let separator = page_number_separator(options);
        // Word leaves half a point between its tab and the right margin
        // (9350 of 9360 in public/fixtures/toc.docx).
        let right_tab = (text_width_twips - 10).max(1);
        let count = entries.len();
        let mut xml = String::new();
        for (index, entry) in entries.iter().enumerate() {
            let style = if options.caption_label.is_some() {
                ReferenceStyle::TableOfFigures
            } else {
                ReferenceStyle::Toc(entry.level)
            };
            let style = self.toc_style(style, on_open);
            let hide_page_number =
                entry.hide_page_number || options.hides_page_number_at_level(entry.level);
            let number = numbers.get(&index);
            let mut tabs = String::new();
            let mut indent = None;
            if let Some(number) = number {
                let position = if prints_as_windows() {
                    let (left, position) = self.windows_number_place(entry.level, number);
                    indent = left;
                    position
                } else {
                    self.number_tab_twips(&style, &number.label)
                };
                if number.suffix == NumberSuffix::Tab {
                    tabs.push_str(&format!("<w:tab w:val=\"left\" w:pos=\"{position}\"/>"));
                }
            }
            // A custom `\p` separator replaces the complete default tab
            // presentation, including its right alignment and dot leader. A
            // style with the tab needs none on the paragraph.
            if !hide_page_number && separator.is_none() {
                let own = self.style_right_tab(&style);
                let same = own
                    .as_ref()
                    .is_some_and(|tab| tab.leader.as_deref().unwrap_or("none") == leader);
                if !same {
                    let position = own
                        .and_then(|tab| tab.position)
                        .map_or(right_tab, |points| (points * 20.0).round() as i64);
                    tabs.push_str(&format!(
                        "<w:tab w:val=\"right\" w:leader=\"{leader}\" w:pos=\"{position}\"/>"
                    ));
                }
            }
            // `TOC \s IDENTIFIER` prefixes the page number with the latest
            // matching SEQ result at the source paragraph. Keep that prefix
            // in a plain run: PAGEREF remains an independent field so
            // pagination can refresh its page number without discarding the
            // chapter part.
            let sequence_page_prefix = options.sequence_page_number.as_ref().and_then(|sequence| {
                let value = self
                    .document
                    .as_ref()?
                    .sequence_value_at_or_before(&sequence.identifier, entry.paragraph)?;
                Some(format!(
                    "{value}{}",
                    sequence.separator.as_deref().unwrap_or("-")
                ))
            });
            let parts = TocEntryXml {
                number,
                style: &style,
                indent,
                tabs: &tabs,
                instruction: (index == 0).then_some(instruction.as_str()),
                closes_field: index + 1 == count && !closed && !on_open,
                hide_page_number,
                link: link.as_deref(),
                web_hidden,
                page_number_separator: separator.as_deref(),
                sequence_page_prefix: sequence_page_prefix.as_deref(),
                symbols: (self.document.as_ref())
                    .and_then(|document| document.toc_entry_paragraph(entry))
                    .map(symbol_elements)
                    .unwrap_or_default(),
            };
            xml.push_str(&parts.build(entry, entry.bookmark.as_deref().unwrap_or("_Toc0")));
        }
        if on_open && !closed {
            xml.push_str("<w:p><w:r><w:fldChar w:fldCharType=\"end\"/></w:r></w:p>");
        }
        Ok(TocParagraphs {
            xml,
            entries: count,
        })
    }

    /// The id of an entry's style, which is added when the document has none,
    /// unless the table is only refreshed for the first view.
    fn toc_style(&mut self, style: ReferenceStyle, on_open: bool) -> String {
        if on_open {
            self.reference_style_id(style)
                .unwrap_or_else(|| style.western_id())
        } else {
            self.reference_style_or_western(style)
        }
    }

    /// The field code of `options`, which names styles as Word does: by
    /// their names, not their ids.
    fn toc_code(&self, options: &TocOptions) -> String {
        let mut named = options.clone();
        if let Some(styles) = self.styles_part.as_ref() {
            for (style, _) in &mut named.custom_style_levels {
                if let Some(name) = styles
                    .get_style(style)
                    .and_then(|definition| definition.name.clone())
                {
                    *style = name;
                }
            }
        }
        toc_instruction(&named)
    }

    /// A table's settings as its field code has them, styles by their ids.
    pub fn toc_options(&self, block: &FieldBlock) -> TocOptions {
        self.with_style_ids(&crate::document::parse_toc_switches(&block.instruction))
    }

    /// `options` with the styles `\t` names as the document's ids, which
    /// its paragraphs carry. Japanese Word names the headings 見出し 1 on.
    fn with_style_ids(&self, options: &TocOptions) -> TocOptions {
        let mut options = options.clone();
        if let Some(styles) = self.styles_part.as_ref() {
            for (style, _) in &mut options.custom_style_levels {
                let name = style.strip_prefix("見出し").map_or_else(
                    || style.clone(),
                    |level| format!("heading {}", level.trim()),
                );
                let own = styles.resolve_paragraph_style_id(style);
                if let Some(id) = own.or_else(|| styles.resolve_paragraph_style_id(&name)) {
                    *style = id.to_string();
                }
            }
        }
        options
    }

    /// Gives every entry a `_Toc…` bookmark to refer to, creating one (model
    /// and raw XML) on headings without.
    fn anchor_toc_entries(&mut self, entries: &mut [TocEntry]) -> Result<(), String> {
        let mut next_suffix = self.next_toc_bookmark_suffix();
        let mut wrapped = next_suffix == 0;
        for entry in entries {
            if !entry.cells.is_empty() {
                entry.bookmark = self.toc_bookmark_in_cell(entry);
            }
            // A bookmark of the author's own can go; Word keeps its own.
            if entry
                .bookmark
                .as_deref()
                .is_some_and(|name| name.starts_with("_Toc"))
            {
                continue;
            }
            let name = loop {
                let name = format!("_Toc{next_suffix}");
                let check_collision = wrapped;
                next_suffix = next_suffix.wrapping_add(1);
                wrapped |= next_suffix == 0;
                // Until wrapping, every suffix exceeds the previous maximum.
                // Only the boundary case needs to search occupied names.
                if !check_collision
                    || !self.document.as_ref().is_some_and(|document| {
                        document
                            .bookmarks
                            .iter()
                            .any(|bookmark| bookmark.name == name)
                    })
                {
                    break name;
                }
            };
            self.create_heading_bookmark(entry, &name)?;
            entry.bookmark = Some(name);
        }
        Ok(())
    }

    /// The `_Toc…` bookmark that starts in the heading of a table cell, which
    /// only the XML places.
    fn toc_bookmark_in_cell(&self, entry: &TocEntry) -> Option<String> {
        let paragraph = self.document.as_ref()?.toc_entry_paragraph(entry)?;
        let element = self.raw_document.as_ref()?.element(paragraph.node_id?)?;
        element.children.iter().find_map(|child| match child {
            XmlNode::Element(child) if child.name == "w:bookmarkStart" => child
                .attributes
                .iter()
                .find(|attribute| attribute.name == "w:name")
                .filter(|attribute| attribute.value.starts_with("_Toc"))
                .map(|attribute| attribute.value.clone()),
            _ => None,
        })
    }

    /// The list numbers Word sets before the entries of numbered headings,
    /// by the entry's position. A bullet is no number, and a `TC` entry has
    /// its own text.
    fn heading_numbers(&self, entries: &[TocEntry]) -> HashMap<usize, HeadingNumber> {
        let mut numbers = HashMap::new();
        let (Some(numbering), Some(document)) =
            (self.numbering_part.as_ref(), self.document.as_ref())
        else {
            return numbers;
        };
        let Some(body) = document.body.as_ref() else {
            return numbers;
        };
        let sources: Vec<Option<&Paragraph>> = entries
            .iter()
            .map(|entry| document.toc_entry_paragraph(entry))
            .collect();
        let mut wanted: HashMap<*const Paragraph, usize> = HashMap::new();
        for (position, source) in sources.iter().enumerate() {
            if let Some(source) = *source {
                wanted.entry(source).or_insert(position);
            }
        }
        fn count(
            elements: &[BodyElement],
            numbering: &NumberingPart,
            wanted: &HashMap<*const Paragraph, usize>,
            counter: &mut NumberingCounter,
            labels: &mut HashMap<usize, (String, Option<String>)>,
        ) {
            for element in elements {
                match element {
                    BodyElement::Table(table) => {
                        for cell in table.rows.iter().flat_map(|row| &row.cells) {
                            count(&cell.blocks, numbering, wanted, counter, labels);
                        }
                    }
                    BodyElement::Paragraph(paragraph) => {
                        let source: *const Paragraph = &**paragraph;
                        WordDocument::count_list_labels(
                            element,
                            numbering,
                            counter,
                            wanted.get(&source).copied(),
                            LabelScope::AnyLevel,
                            labels,
                        );
                    }
                    BodyElement::Math(_) => {}
                }
            }
        }
        let mut labels = HashMap::new();
        let mut counter = NumberingCounter::new();
        count(
            &body.elements,
            numbering,
            &wanted,
            &mut counter,
            &mut labels,
        );
        for (position, entry) in entries.iter().enumerate() {
            let Some(source) = sources[position] else {
                continue;
            };
            let from_field = document
                .toc_entry_fields
                .iter()
                .any(|field| field.paragraph == entry.paragraph && field.text == entry.text);
            let level = source
                .properties
                .as_ref()
                .and_then(|properties| properties.numbering.as_ref())
                .and_then(|item| numbering.get_level_info(item.list_id()?, item.level?));
            let first = wanted[&(source as *const Paragraph)];
            let (Some((label, _)), Some(level), false) = (labels.remove(&first), level, from_field)
            else {
                continue;
            };
            if label.trim().is_empty() || level.num_fmt.as_deref() == Some("bullet") {
                continue;
            }
            let suffix = match level.suffix.as_deref() {
                Some("space") => NumberSuffix::Space,
                Some("nothing") => NumberSuffix::Nothing,
                _ => NumberSuffix::Tab,
            };
            let fonts = (level.run_props.as_ref())
                .and_then(|properties| properties.fonts.clone())
                .filter(|fonts| prints_as_windows() && !fonts.is_empty());
            numbers.insert(
                position,
                HeadingNumber {
                    label,
                    suffix,
                    fonts,
                },
            );
        }
        numbers
    }

    /// The tab stop after a heading's number, in twips: the first multiple
    /// of two characters at least half a character after the number, set
    /// in the entry's style.
    fn number_tab_twips(&self, style: &str, number: &str) -> i64 {
        let styles = self.styles_part.as_ref();
        let points = styles
            .and_then(|styles| {
                styles
                    .resolve_font_size(style)
                    .or_else(|| styles.doc_default_font_size())
            })
            .unwrap_or(10.0);
        let character = (points * 20.0).round().max(1.0) as i64;
        let indent = styles
            .and_then(|styles| styles.resolve_paragraph_properties(style))
            .and_then(|properties| properties.indent)
            .map_or(0, |indent| match indent.left_chars {
                Some(hundredths) if hundredths != 0 => i64::from(hundredths) * character / 100,
                _ => (indent.left.unwrap_or(0.0) * 20.0).round() as i64,
            });
        let width: i64 = number
            .chars()
            .map(|ch| {
                if ch.is_ascii() {
                    character / 2
                } else {
                    character
                }
            })
            .sum();
        let step = character * 2;
        (indent + width + character / 2 + step - 1) / step * step
    }

    /// Where Word for Windows puts a numbered entry of `level`: its own left
    /// indent, for a style that sets one in characters, and the tab stop
    /// after the number, both in twips. The stop is the next indent of a TOC
    /// style that is a character past the number's end.
    fn windows_number_place(&self, level: u8, number: &HeadingNumber) -> (Option<i64>, i64) {
        // The built-in TOC styles progress by one Japanese character.
        // A document can replace the stops, including with zero indents.
        const STEP: i64 = 210;
        let styles = self.styles_part.as_ref();
        let place = |level: u8| {
            let indent = styles.and_then(|styles| styles.toc_level_indent(level));
            let left = indent.as_ref().map_or(i64::from(level - 1) * STEP, |i| {
                (i.physical_left(false).unwrap_or_default() * 20.0).round() as i64
            });
            let characters = indent
                .and_then(|indent| indent.physical_left_chars(false))
                .map(|hundredths| i64::from(hundredths) * STEP / 100);
            (left, characters)
        };
        let (left, characters) = place(level.clamp(1, 9));
        let style = styles.and_then(|styles| styles.toc_paragraph_style_id(level));
        let declared = styles.and_then(|styles| styles.resolve_run_properties(style?));
        let east_asia = (number.fonts.as_ref())
            .and_then(|fonts| fonts.east_asia.as_deref())
            .or_else(|| declared.as_ref()?.fonts.as_ref()?.east_asia.as_deref());
        let effective = styles.and_then(|styles| {
            let own = number.fonts.clone().map(|fonts| RunProperties {
                fonts: Some(fonts),
                ..Default::default()
            });
            styles.resolve_effective_run_properties(style, own.as_ref())
        });
        let width =
            crate::windows_toc_label_width_twips(effective.as_ref(), east_asia, &number.label);
        let edge = characters.unwrap_or(left) + width + STEP;
        let position = (1..=9)
            .map(|level| place(level).0)
            .filter(|&position| position > edge)
            .min()
            .unwrap_or((edge / STEP + 1) * STEP);
        (characters, position)
    }

    /// Puts generated paragraphs — `w:p` elements, in `wrapper` (its start
    /// and end tags) when given — in the body, model and XML. Returns how
    /// many went in.
    pub(super) fn insert_generated_paragraphs(
        &mut self,
        body_index: usize,
        location: Option<(XmlNodeId, usize)>,
        paragraphs: &str,
        wrapper: Option<(&str, &str)>,
    ) -> Result<usize, String> {
        let fragment = |content: &str| {
            format!(
                "<w:document xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\"><w:body>{content}</w:body></w:document>"
            )
        };
        let model = self.read_generated_paragraphs(&fragment(paragraphs))?;
        let nodes = match wrapper {
            None => Self::parse_body_paragraph_nodes(&fragment(paragraphs))?,
            Some((open, close)) => vec![Self::parse_single_element(&format!(
                "{open}{paragraphs}{close}"
            ))?],
        };
        let count = model.len();
        if wrapper.is_none() && nodes.len() != count {
            return Err("failed to build the generated paragraphs".to_string());
        }
        {
            let document = self
                .document_mut()
                .ok_or_else(|| "document is unavailable".to_string())?;
            let body = document
                .body
                .as_mut()
                .ok_or_else(|| "document body is unavailable".to_string())?;
            let insert_at = body_index.min(body.elements.len());
            body.elements.splice(
                insert_at..insert_at,
                model.into_iter().map(BodyElement::from_paragraph),
            );
            // The bookmarks after them — the headings' among them — move
            // down with their paragraphs.
            for bookmark in &mut document.bookmarks {
                if bookmark.start_paragraph >= insert_at {
                    bookmark.start_paragraph += count;
                }
                if bookmark.end_paragraph >= insert_at {
                    bookmark.end_paragraph += count;
                }
            }
        }
        let mut ids = self.insert_toc_xml_at(body_index, nodes, location)?;
        if wrapper.is_some() {
            ids = self
                .raw_document
                .as_ref()
                .zip(ids.first().copied().flatten())
                .and_then(|(raw, id)| raw.element(id))
                .map(|control| {
                    let mut inside = Vec::new();
                    paragraph_ids(control, &mut inside);
                    inside
                })
                .unwrap_or_default();
        }
        self.bind_inserted_toc_paragraphs(body_index, ids);
        if let Some(document) = self.document_mut() {
            Self::rebuild_section_ranges(document);
        }
        self.rebuild_paragraph_surfaces();
        Ok(count)
    }
}

fn prints_as_windows() -> bool {
    jade_docx_reader::word_platform::word_layout_platform()
        == jade_docx_reader::word_platform::WordLayoutPlatform::Windows
}

fn paragraph_ids(element: &XmlElement, ids: &mut Vec<Option<XmlNodeId>>) {
    for node in &element.children {
        match node {
            XmlNode::Element(child) if child.name == "w:p" => ids.push(Some(child.id)),
            XmlNode::Element(child) => paragraph_ids(child, ids),
            _ => {}
        }
    }
}

/// A paragraph without its content.
fn properties_alone(paragraph: &XmlElement) -> XmlElement {
    let mut paragraph = paragraph.clone();
    paragraph
        .children
        .retain(|node| matches!(node, XmlNode::Element(element) if element.name == "w:pPr"));
    paragraph
}

fn ends_section(paragraph: &XmlElement) -> bool {
    child_element(paragraph, "w:pPr")
        .and_then(|properties| child_element(properties, "w:sectPr"))
        .is_some()
}

/// Removes a field character, and its run when that held nothing else.
fn drop_marker(element: &mut XmlElement, marker: XmlNodeId) -> bool {
    let mut emptied = false;
    let found = element.children.iter().position(|node| match node {
        XmlNode::Element(child) => child.id == marker,
        _ => false,
    });
    if let Some(at) = found {
        element.children.remove(at);
        return !element
            .children
            .iter()
            .any(|node| matches!(node, XmlNode::Element(child) if child.name != "w:rPr"));
    }
    element.children.retain_mut(|node| match node {
        XmlNode::Element(child) if !emptied => {
            emptied = drop_marker(child, marker);
            !(emptied && child.name == "w:r")
        }
        _ => true,
    });
    false
}

fn remove_element(raw: &mut DocxXmlDocument, marker: XmlNodeId) -> Result<(), String> {
    let unavailable = "the field's end is unavailable";
    let run = raw.parent_id(marker).ok_or(unavailable)?;
    let alone = raw.element(run).is_some_and(|run| {
        run.children
            .iter()
            .filter(|node| matches!(node, XmlNode::Element(child) if child.name != "w:rPr"))
            .count()
            == 1
    });
    let path = raw
        .path(if alone { run } else { marker })
        .ok_or(unavailable)?;
    raw.remove_node(&path).map_err(|error| error.to_string())?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(text: &str) -> TocEntry {
        TocEntry {
            text: text.to_string(),
            level: 1,
            paragraph: 0,
            cells: Vec::new(),
            bookmark: Some("_Toc1".to_string()),
            hide_page_number: false,
        }
    }

    fn parts(instruction: &str) -> TocEntryXml<'_> {
        TocEntryXml {
            number: None,
            style: "TOC1",
            indent: None,
            tabs: "",
            instruction: Some(instruction),
            closes_field: true,
            hide_page_number: false,
            link: Some("Hyperlink"),
            web_hidden: true,
            page_number_separator: None,
            sequence_page_prefix: None,
            symbols: HashMap::new(),
        }
    }

    #[test]
    fn a_custom_separator_replaces_the_tab() {
        let xml = TocEntryXml {
            page_number_separator: Some("&"),
            ..parts(r#"TOC \o "1-3" \p "&""#)
        }
        .build(&entry("Chapter & One"), "_Toc1");
        assert!(!xml.contains("<w:tabs>"));
        assert!(!xml.contains("<w:tab/>"));
        assert!(xml.contains(r#"TOC \o "1-3" \p "&amp;""#));
        assert!(xml.contains(r#"<w:t xml:space="preserve">&amp;</w:t>"#));
        assert!(xml.contains("PAGEREF _Toc1 \\h"));
    }

    #[test]
    fn a_kept_tab_or_break_of_a_heading_is_a_run_element() {
        let xml = parts(r#"TOC \o "1-3" \w \x"#).build(&entry("Part\tOne\nOverview"), "_Toc1");
        for text in ["Part", "One", "Overview"] {
            assert!(xml.contains(&format!("<w:t xml:space=\"preserve\">{text}</w:t>")));
        }
        assert!(xml.contains("<w:noProof/></w:rPr><w:br/></w:r>"));
        assert!(!xml.contains(['\t', '\n']));
    }
}
