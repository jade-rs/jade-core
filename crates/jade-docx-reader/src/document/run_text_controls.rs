use super::{Paragraph, PositionalTab, Run};
use crate::docx_xml::XmlNodeId;
use serde::{Deserialize, Serialize};
use std::ops::Range;

/// Distinguish literal U+00AD in `w:t` from `w:softHyphen` without replacing
/// user text. Windows Word preserves both forms but paints them differently.
/// Text-wrapping breaks (`\n`) that clear floating objects keep their side
/// here too, so editing the run text cannot detach a break from its `w:clear`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunTextControls {
    /// Byte offsets of the hyphens Word for Windows draws with the run font's
    /// own hyphen: U+00AD typed as text, and each `w:noBreakHyphen`, which
    /// the text holds as U+2011. A typed U+2011 is not among them: Word takes
    /// that character from a fallback font when the run's font has none.
    pub literal_soft_hyphens: Vec<usize>,
    /// Byte offsets of each U+2011 the source holds as text. Saving keeps them
    /// as text; any other U+2011 is written as a `w:noBreakHyphen`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub typed_no_break_hyphens: Vec<usize>,
    /// Byte offsets of `\n` breaks with a `w:clear` other than `none`, in order.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub break_clears: Vec<(usize, BreakClear)>,
    /// Byte offsets among the run's text of its drawings (pictures, shapes,
    /// text boxes, objects), one per drawing in the run's order, when one of
    /// them floats and they share the run with text: `AB<w:drawing/>CD
    /// <w:drawing/>` is `[2, 4]`. Edits keep each in place, and a split gives
    /// them to one piece (`Run::split_off_text`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub object_offsets: Vec<usize>,
    /// A run created for a drawing that originally ended the preceding text
    /// run. A paragraph break at this offset keeps that drawing with the text.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub trailing_floating_drawing: bool,
    /// Characters whose element says more than the character, ordered by their
    /// byte offsets.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub symbols: Vec<RunSymbol>,
    /// Source branch for a fragment that no longer owns the original run ID.
    #[serde(skip)]
    pub source_alternate: Option<XmlNodeId>,
    /// The run lies in a field's result. Recorded only on request
    /// ([`crate::parser::DocumentParser::marking_field_results`]), for layout.
    #[serde(skip)]
    pub in_field_result: bool,
    /// Source UTF-16 positions occupied by a Windows header/footer
    /// page field, including its delimiters and stored result. This is
    /// only used while computing initial print boundaries.
    #[serde(skip)]
    pub print_counter_units: u32,
    /// Simple and complex fields occupy the same text positions, but
    /// the simple wrapper has separate character formatting records.
    #[serde(skip)]
    pub print_counter_simple: bool,
    /// The source runs surrounding a Windows header/footer counter are
    /// retained in the paragraph even when its visible result is refreshed.
    /// A zero distance denotes an instruction without a separate run.
    #[serde(skip)]
    pub print_counter_instruction_back: u16,
    #[serde(skip)]
    pub print_counter_plain_result: bool,
    #[serde(skip)]
    pub print_counter_has_end: bool,
    /// The insertion or formatting session changed since the preceding
    /// text run. Word restarts its PDF text positioning at this boundary.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub starts_print_record: bool,
}

/// A character whose element says more than the character: a glyph's font and
/// code (`w:sym`), what a position tab aligns to (`w:ptab`), the side a break
/// clears (`w:br` with `w:clear`). It is written back with its attributes
/// wherever an edit puts the character.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunSymbol {
    pub offset: usize,
    pub character: char,
    pub attributes: Vec<(String, String)>,
}

impl RunSymbol {
    pub fn element_name(&self) -> &'static str {
        match self.character {
            '\t' => "w:ptab",
            '\n' => "w:br",
            _ => "w:sym",
        }
    }
}

/// Which piece of a split run takes a drawing sitting right at the split.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DrawingAtSplit {
    /// The piece before the split, at its end.
    Before,
    /// The piece after the split, at its start.
    After,
}

/// Where the line after a text-wrapping break resumes around floating
/// objects (`w:br/@w:clear`, ECMA-376 Part 1 §17.3.3.1, §17.18.3).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum BreakClear {
    /// An ordinary line break: the next line may sit beside any object.
    #[default]
    None,
    /// The next line starts below the objects on the left.
    Left,
    /// The next line starts below the objects on the right.
    Right,
    /// The next line starts on the next line that spans the full width.
    All,
}

impl BreakClear {
    /// `ST_BrClear`; unknown values are an ordinary break.
    pub fn from_xml(value: &[u8]) -> Self {
        match value {
            b"left" => Self::Left,
            b"right" => Self::Right,
            b"all" => Self::All,
            _ => Self::None,
        }
    }
}

impl RunTextControls {
    fn is_empty(&self) -> bool {
        self.literal_soft_hyphens.is_empty()
            && self.typed_no_break_hyphens.is_empty()
            && self.break_clears.is_empty()
            && self.object_offsets.is_empty()
            && !self.trailing_floating_drawing
            && self.symbols.is_empty()
            && self.source_alternate.is_none()
            && !self.in_field_result
            && self.print_counter_units == 0
            && !self.starts_print_record
    }

    /// Whether the controls hold only [`Self::in_field_result`], which says
    /// nothing about the run's own markup.
    pub fn only_mark_field_result(&self) -> bool {
        self.in_field_result
            && Self {
                in_field_result: false,
                ..self.clone()
            }
            .is_empty()
    }
}

impl Paragraph {
    /// Numbers the position tabs for the layout again: an edit that puts a tab
    /// before them, or splits the paragraph, moves them.
    pub fn renumber_positional_tabs(&mut self) {
        let has_tabs = (self.properties.as_ref())
            .is_some_and(|properties| properties.positional_tabs.is_some());
        if !has_tabs && self.runs.iter().all(|run| run.symbols().is_empty()) {
            return;
        }
        let mut before = 0;
        let mut tabs = Vec::new();
        for run in &self.runs {
            for (offset, _) in run.text.match_indices('\t') {
                let symbol = run.symbols().iter().find(|symbol| symbol.offset == offset);
                if let Some(symbol) = symbol.filter(|symbol| symbol.character == '\t') {
                    let attributes = symbol.attributes.iter();
                    tabs.push(PositionalTab::from_attributes(
                        before,
                        attributes.map(|(name, value)| (name.as_str(), value.as_str())),
                    ));
                }
                before += 1;
            }
        }
        if has_tabs || !tabs.is_empty() {
            self.properties
                .get_or_insert_with(Default::default)
                .positional_tabs = (!tabs.is_empty()).then_some(tabs);
        }
    }
}

impl Run {
    pub fn starts_print_record(&self) -> bool {
        self.text_controls
            .as_ref()
            .is_some_and(|c| c.starts_print_record)
    }

    /// See [`RunTextControls::in_field_result`].
    pub fn is_in_field_result(&self) -> bool {
        self.text_controls
            .as_ref()
            .is_some_and(|controls| controls.in_field_result)
    }

    pub(crate) fn mark_in_field_result(&mut self) {
        self.text_controls
            .get_or_insert_with(Default::default)
            .in_field_result = true;
    }

    pub fn source_alternate(&self) -> Option<XmlNodeId> {
        self.text_controls.as_ref()?.source_alternate
    }

    pub fn set_source_alternate(&mut self, branch: Option<XmlNodeId>) {
        if let Some(branch) = branch {
            self.text_controls
                .get_or_insert_with(Default::default)
                .source_alternate = Some(branch);
        } else if let Some(controls) = self.text_controls.as_mut() {
            controls.source_alternate = None;
            if controls.is_empty() {
                self.text_controls = None;
            }
        }
    }

    pub fn keeps_trailing_floating_drawing(&self) -> bool {
        self.text.is_empty()
            && self
                .text_controls
                .as_ref()
                .is_some_and(|controls| controls.trailing_floating_drawing)
            // A legacy shape can exist only in the source XML.
            && self
                .image
                .as_ref()
                .is_none_or(|image| image.layout.kind == super::RunImageKind::Floating)
            && self
                .text_box
                .as_ref()
                .is_none_or(|text_box| text_box.layout.kind == super::RunImageKind::Floating)
    }

    pub(crate) fn append_symbol(&mut self, character: char, attributes: Vec<(String, String)>) {
        self.text_controls
            .get_or_insert_with(Default::default)
            .symbols
            .push(RunSymbol {
                offset: self.text.len(),
                character,
                attributes,
            });
        self.text.push(character);
    }

    /// Gives the plain `character` at `offset` the element with `attributes`.
    pub fn tell_symbol(
        &mut self,
        character: char,
        offset: usize,
        attributes: Vec<(String, String)>,
    ) {
        let controls = self.text_controls.get_or_insert_with(Default::default);
        let at = controls
            .symbols
            .partition_point(|symbol| symbol.offset < offset);
        controls.symbols.insert(
            at,
            RunSymbol {
                offset,
                character,
                attributes,
            },
        );
    }

    pub fn symbols(&self) -> &[RunSymbol] {
        self.text_controls
            .as_ref()
            .map_or(&[], |controls| controls.symbols.as_slice())
    }

    pub fn set_symbols(&mut self, symbols: Vec<RunSymbol>) {
        self.text_controls
            .get_or_insert_with(Default::default)
            .symbols = symbols;
        if self
            .text_controls
            .as_ref()
            .is_some_and(|controls| controls.is_empty())
        {
            self.text_controls = None;
        }
    }

    /// Append authored XML character data. The parser appends explicit
    /// `w:softHyphen` controls separately, so they acquire no literal marker.
    pub(crate) fn append_source_text(&mut self, text: &str) {
        let start = self.text.len();
        for (offset, _) in text.match_indices('\u{ad}') {
            self.text_controls
                .get_or_insert_with(Default::default)
                .literal_soft_hyphens
                .push(start + offset);
        }
        for (offset, _) in text.match_indices('\u{2011}') {
            self.text_controls
                .get_or_insert_with(Default::default)
                .typed_no_break_hyphens
                .push(start + offset);
        }
        self.text.push_str(text);
    }

    /// Append the U+2011 that stands for a `w:noBreakHyphen`.
    pub(crate) fn append_no_break_hyphen(&mut self) {
        let offset = self.text.len();
        self.text_controls
            .get_or_insert_with(Default::default)
            .literal_soft_hyphens
            .push(offset);
        self.text.push('\u{2011}');
    }

    /// Record where the run's drawings sit in its text, in their order.
    pub(crate) fn set_object_offsets(&mut self, offsets: Vec<usize>) {
        self.text_controls
            .get_or_insert_with(Default::default)
            .object_offsets = offsets;
        if self.text_controls.as_ref().is_some_and(|c| c.is_empty()) {
            self.text_controls = None;
        }
    }

    /// Where among the run's text each of its drawings sits (byte offsets,
    /// in the run's order), when they share the run with text.
    pub fn object_offsets(&self) -> &[usize] {
        match &self.text_controls {
            Some(controls) if self.image.is_some() || self.text_box.is_some() => {
                &controls.object_offsets
            }
            _ => &[],
        }
    }

    /// Splits off the text from `at` on as a new run, as an edit splitting
    /// the run does. The drawings sharing the run with text are in its one
    /// XML element, so they go together, with the run's XML identity, to the
    /// piece holding the first of them: each is saved once, with its source
    /// XML. One that was on the other side of the split stays at that
    /// piece's edge. `drawing_at_split` says which piece takes a drawing
    /// right at `at`. The other piece is new; without drawings, the new
    /// piece is the text after `at`.
    pub fn split_off_text(&mut self, at: usize, drawing_at_split: DrawingAtSplit) -> Run {
        let len = self.text.len();
        let offsets = self.object_offsets().to_vec();
        let mut right = self.with_text_range(at..len);
        self.replace_text_range(at..len, "");
        let Some(&first) = offsets.first() else {
            right.node_id = None;
            right.text_node_id = None;
            right.revision_node_id = None;
            return right;
        };
        if first > at || (first == at && drawing_at_split == DrawingAtSplit::After) {
            right.image = self.image.take();
            right.text_box = self.text_box.take();
            right.set_object_offsets(offsets.iter().map(|offset| offset - at).collect());
            self.clear_object_offsets();
            right.node_id = self.node_id.take();
            right.text_node_id = self.text_node_id.take();
            right.revision_node_id = self.revision_node_id.take();
        } else {
            self.set_object_offsets(offsets.iter().map(|&offset| offset.min(at)).collect());
            right.image = None;
            right.text_box = None;
            right.clear_object_offsets();
            right.node_id = None;
            right.text_node_id = None;
            right.revision_node_id = None;
        }
        right
    }

    /// Forgets where the run's drawings sat among its text.
    pub fn clear_object_offsets(&mut self) {
        if let Some(controls) = self.text_controls.as_mut() {
            controls.object_offsets.clear();
            if controls.is_empty() {
                self.text_controls = None;
            }
        }
    }

    /// Record that the `\n` at `offset` clears floating objects.
    pub(crate) fn push_break_clear(&mut self, offset: usize, clear: BreakClear) {
        if clear != BreakClear::None {
            self.text_controls
                .get_or_insert_with(Default::default)
                .break_clears
                .push((offset, clear));
        }
    }

    /// The `w:clear` of the text-wrapping break at `offset`.
    pub fn break_clear_at(&self, offset: usize) -> BreakClear {
        self.text_controls
            .as_ref()
            .and_then(|controls| {
                controls
                    .break_clears
                    .iter()
                    .find(|(at, _)| *at == offset)
                    .map(|&(_, clear)| clear)
            })
            .filter(|_| self.text.get(offset..offset.saturating_add(1)) == Some("\n"))
            .unwrap_or_default()
    }

    pub fn is_literal_soft_hyphen(&self, offset: usize) -> bool {
        self.text_controls.as_ref().is_some_and(|controls| {
            controls.literal_soft_hyphens.contains(&offset)
                && self.text.get(offset..offset.saturating_add(2)) == Some("\u{ad}")
        })
    }

    /// Whether the U+2011 at `offset` is text in the source rather than a
    /// `w:noBreakHyphen` ([`RunTextControls::typed_no_break_hyphens`]).
    pub fn is_typed_no_break_hyphen(&self, offset: usize) -> bool {
        self.text_controls.as_ref().is_some_and(|controls| {
            controls.typed_no_break_hyphens.contains(&offset)
                && self
                    .text
                    .get(offset..)
                    .is_some_and(|rest| rest.starts_with('\u{2011}'))
        })
    }

    /// Whether Word for Windows draws the character at `offset` with the run
    /// font's own hyphen ([`RunTextControls::literal_soft_hyphens`]).
    pub fn is_font_hyphen(&self, offset: usize) -> bool {
        self.text_controls.as_ref().is_some_and(|controls| {
            controls.literal_soft_hyphens.contains(&offset)
                && self
                    .text
                    .get(offset..)
                    .is_some_and(|rest| rest.starts_with(['\u{ad}', '\u{2011}']))
        })
    }

    /// Case transforms keep controls in order but can change preceding UTF-8
    /// lengths (for example dotless `ı` becomes `I`). Keep literal identity by
    /// control ordinal, rather than borrowing now-stale source byte offsets.
    pub fn replace_text_preserving_control_order(&mut self, replacement: String) {
        if let Some(controls) = self.text_controls.as_ref() {
            let breaks: Vec<_> = self
                .text
                .match_indices('\n')
                .map(|(offset, _)| self.break_clear_at(offset))
                .collect();
            let break_offsets: Vec<_> = replacement
                .match_indices('\n')
                .map(|(offset, _)| offset)
                .collect();
            let break_clears: Vec<_> = if controls.break_clears.is_empty() {
                Vec::new()
            } else {
                assert_eq!(
                    breaks.len(),
                    break_offsets.len(),
                    "A control-preserving text transform changed its breaks"
                );
                break_offsets
                    .into_iter()
                    .zip(breaks)
                    .filter(|(_, clear)| *clear != BreakClear::None)
                    .collect()
            };
            let kinds: Vec<_> = self
                .text
                .match_indices(['\u{ad}', '\u{2011}'])
                .map(|(offset, _)| self.is_font_hyphen(offset))
                .collect();
            let offsets: Vec<_> = replacement
                .match_indices(['\u{ad}', '\u{2011}'])
                .map(|(offset, _)| offset)
                .collect();
            assert_eq!(
                kinds.len(),
                offsets.len(),
                "A control-preserving text transform changed its controls"
            );
            let typed_no_break_hyphens = self
                .text
                .match_indices(['\u{ad}', '\u{2011}'])
                .zip(&offsets)
                .filter(|((offset, _), _)| self.is_typed_no_break_hyphen(*offset))
                .map(|(_, &offset)| offset)
                .collect();
            let literals: Vec<_> = kinds
                .into_iter()
                .zip(offsets)
                .filter_map(|(literal, offset)| literal.then_some(offset))
                .collect();
            // A case transform keeps the drawings among the same characters,
            // whose UTF-8 lengths may change.
            let object_offsets = controls
                .object_offsets
                .iter()
                .map(|&offset| {
                    let chars = self
                        .text
                        .get(..offset)
                        .map_or(0, |text| text.chars().count());
                    replacement
                        .char_indices()
                        .nth(chars)
                        .map_or(replacement.len(), |(offset, _)| offset)
                })
                .collect();
            let symbols = controls
                .symbols
                .iter()
                .filter_map(|symbol| {
                    let chars = self.text.get(..symbol.offset)?.chars().count();
                    let (offset, character) = replacement.char_indices().nth(chars)?;
                    (character == symbol.character).then(|| RunSymbol {
                        offset,
                        ..symbol.clone()
                    })
                })
                .collect();
            let controls = RunTextControls {
                literal_soft_hyphens: literals,
                typed_no_break_hyphens,
                break_clears,
                object_offsets,
                trailing_floating_drawing: controls.trailing_floating_drawing,
                symbols,
                source_alternate: controls.source_alternate,
                in_field_result: controls.in_field_result,
                print_counter_units: 0,
                print_counter_simple: false,
                print_counter_instruction_back: 0,
                print_counter_plain_result: false,
                print_counter_has_end: false,
                starts_print_record: controls.starts_print_record,
            };
            self.text_controls = (!controls.is_empty()).then(|| Box::new(controls));
        }
        self.text = replacement;
    }

    /// Replace editable text while retaining the identities of untouched
    /// source controls. Newly inserted U+00AD keeps the editor's existing
    /// optional-hyphen semantics; authored literal text is annotated on load.
    pub fn replace_text_range(&mut self, range: Range<usize>, replacement: &str) {
        assert!(range.start <= range.end && range.end <= self.text.len());
        assert!(self.text.is_char_boundary(range.start) && self.text.is_char_boundary(range.end));
        if !range.is_empty() || !replacement.is_empty() {
            self.forget_worked_out_result();
        }
        if let Some(controls) = self.text_controls.as_mut() {
            let rebase = |offset: &mut usize| {
                if *offset < range.start {
                    true
                } else if *offset >= range.end {
                    *offset = range.start + replacement.len() + (*offset - range.end);
                    true
                } else {
                    false
                }
            };
            controls.literal_soft_hyphens.retain_mut(rebase);
            controls.typed_no_break_hyphens.retain_mut(rebase);
            controls
                .symbols
                .retain_mut(|symbol| rebase(&mut symbol.offset));
            controls
                .break_clears
                .retain_mut(|(offset, _)| rebase(offset));
            // A drawing stays where it was among the text: after text put
            // in front of it, and where the text around it was taken out.
            // One at the end of the run stays before text added at the end,
            // so that the run's text, not the new text, keeps it.
            let appends = range.is_empty() && range.start == self.text.len();
            for offset in &mut controls.object_offsets {
                if appends && *offset == range.start {
                    continue;
                }
                if !rebase(offset) {
                    *offset = range.start;
                }
            }
            if controls.is_empty() {
                self.text_controls = None;
            }
        }
        self.text.replace_range(range, replacement);
    }

    /// Copy a text slice, rebasing its source controls. Callers retain or clear
    /// XML node identities according to whether the source node also moves.
    /// The work to copy text stays proportional to the size of the slice.
    pub fn with_text_range(&self, range: Range<usize>) -> Self {
        let text = self.text[range.clone()].to_string();
        let text_controls = self.text_controls.as_ref().and_then(|controls| {
            let controls = RunTextControls {
                literal_soft_hyphens: controls
                    .literal_soft_hyphens
                    .iter()
                    .copied()
                    .filter(|offset| range.contains(offset))
                    .map(|offset| offset - range.start)
                    .collect(),
                typed_no_break_hyphens: controls
                    .typed_no_break_hyphens
                    .iter()
                    .filter(|offset| range.contains(offset))
                    .map(|offset| offset - range.start)
                    .collect(),
                break_clears: controls
                    .break_clears
                    .iter()
                    .copied()
                    .filter(|(offset, _)| range.contains(offset))
                    .map(|(offset, clear)| (offset - range.start, clear))
                    .collect(),
                // A drawing is in the slice that holds its place: the one
                // starting at or before it and ending after it, or the
                // run's last one when it is at the very end. An empty slice
                // holds none.
                object_offsets: controls
                    .object_offsets
                    .iter()
                    .copied()
                    .filter(|&offset| {
                        !range.is_empty()
                            && range.start <= offset
                            && (offset < range.end
                                || (offset == range.end && range.end == self.text.len()))
                    })
                    .map(|offset| offset - range.start)
                    .collect(),
                trailing_floating_drawing: controls.trailing_floating_drawing
                    && self.text.is_empty(),
                symbols: controls
                    .symbols
                    .iter()
                    .filter(|symbol| range.contains(&symbol.offset))
                    .map(|symbol| RunSymbol {
                        offset: symbol.offset - range.start,
                        ..symbol.clone()
                    })
                    .collect(),
                source_alternate: controls.source_alternate,
                in_field_result: controls.in_field_result,
                print_counter_units: if range.start == 0 && range.end == self.text.len() {
                    controls.print_counter_units
                } else {
                    0
                },
                print_counter_simple: controls.print_counter_simple
                    && range.start == 0
                    && range.end == self.text.len(),
                print_counter_instruction_back: if range.start == 0 && range.end == self.text.len()
                {
                    controls.print_counter_instruction_back
                } else {
                    0
                },
                print_counter_plain_result: controls.print_counter_plain_result
                    && range.start == 0
                    && range.end == self.text.len(),
                print_counter_has_end: controls.print_counter_has_end
                    && range.start == 0
                    && range.end == self.text.len(),
                starts_print_record: controls.starts_print_record
                    && range.start == 0
                    && !range.is_empty(),
            };
            (!controls.is_empty()).then(|| Box::new(controls))
        });
        // A slice without a drawing's place does not hold the drawings.
        let keeps_drawings = self.object_offsets().is_empty()
            || text_controls
                .as_ref()
                .is_some_and(|controls| !controls.object_offsets.is_empty());
        let cut = text.len() != self.text.len();
        let mut slice = Self {
            text,
            text_controls,
            properties: self.properties.clone(),
            image: self.image.as_ref().filter(|_| keeps_drawings).cloned(),
            text_box: self.text_box.as_ref().filter(|_| keeps_drawings).cloned(),
            math: self.math.clone(),
            field: self.field.clone(),
            hyperlink: self.hyperlink.clone(),
            node_id: self.node_id,
            text_node_id: self.text_node_id,
            revision_node_id: self.revision_node_id,
            comment_reference_ids: self.comment_reference_ids.clone(),
            footnote_reference_ids: self.footnote_reference_ids.clone(),
            endnote_reference_ids: self.endnote_reference_ids.clone(),
            note_separator: self.note_separator,
            has_footnote_ref: self.has_footnote_ref,
            has_endnote_ref: self.has_endnote_ref,
            revision: self.revision.clone(),
        };
        if cut {
            slice.forget_worked_out_result();
        }
        slice
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{BodyElement, DocumentParser};

    fn run() -> Run {
        let xml = "<w:document xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\"><w:body><w:p><w:r><w:t>日\u{ad}a</w:t><w:softHyphen/><w:t>b\u{ad}c</w:t></w:r></w:p></w:body></w:document>";
        let document = DocumentParser::new().parse_document_xml(xml).unwrap();
        let BodyElement::Paragraph(paragraph) = &document.body.unwrap().elements[0] else {
            panic!("paragraph")
        };
        paragraph.runs[0].clone()
    }

    #[test]
    fn literal_and_xml_optional_controls_keep_identical_user_text_but_distinct_origins() {
        let run = run();
        assert_eq!(run.text, "日\u{ad}a\u{ad}b\u{ad}c");
        assert_eq!(
            run.text_controls.as_ref().unwrap().literal_soft_hyphens,
            [3, 9]
        );
        assert!(run.is_literal_soft_hyphen(3));
        assert!(!run.is_literal_soft_hyphen(6));
        assert!(run.is_literal_soft_hyphen(9));
        let restored: Run = serde_json::from_str(&serde_json::to_string(&run).unwrap()).unwrap();
        assert_eq!(restored.text_controls, run.text_controls);
        assert_eq!(restored.text, run.text);
    }

    #[test]
    fn unicode_insert_delete_and_replace_rebase_only_untouched_literals() {
        let mut run = run();
        run.replace_text_range(0..0, "🦀");
        assert_eq!(
            run.text_controls.as_ref().unwrap().literal_soft_hyphens,
            [7, 13]
        );
        run.replace_text_range(7..9, "");
        assert_eq!(
            run.text_controls.as_ref().unwrap().literal_soft_hyphens,
            [11]
        );
        assert!(run.is_literal_soft_hyphen(11));
        run.replace_text_range(11..13, "\u{ad}");
        assert!(run.text_controls.is_none());
        assert_eq!(run.text, "🦀日a\u{ad}b\u{ad}c");
    }

    #[test]
    fn case_transforms_rebase_literal_identity_after_utf8_length_changes() {
        let mut source = run();
        source.replace_text_range(0..3, "ı");
        let uppercase = source.text.to_uppercase();
        source.replace_text_preserving_control_order(uppercase);
        assert_eq!(source.text, "I\u{ad}A\u{ad}B\u{ad}C");
        assert_eq!(
            source.text_controls.as_ref().unwrap().literal_soft_hyphens,
            [1, 7]
        );
        assert!(!source.is_literal_soft_hyphen(4));
    }

    #[test]
    fn typed_no_break_hyphens_keep_their_identity_through_edits_and_slices() {
        let mut run = run().with_text_range(0..0);
        run.append_source_text("ı\u{2011}a");
        run.append_no_break_hyphen();
        run.append_source_text("b\u{2011}");
        let typed = |run: &Run| -> Vec<bool> {
            run.text
                .match_indices('\u{2011}')
                .map(|(offset, _)| run.is_typed_no_break_hyphen(offset))
                .collect()
        };
        assert_eq!(typed(&run), [true, false, true]);
        let uppercase = run.text.to_uppercase();
        run.replace_text_preserving_control_order(uppercase);
        assert_eq!(run.text, "I\u{2011}A\u{2011}B\u{2011}");
        assert_eq!(typed(&run), [true, false, true]);
        run.replace_text_range(0..0, "\u{2011}日");
        assert_eq!(typed(&run), [false, true, false, true]);
        assert_eq!(
            typed(&run.with_text_range(6..run.text.len())),
            [true, false, true]
        );
    }

    #[test]
    fn run_slices_keep_source_control_identity_at_rebased_utf8_offsets() {
        let source = run();
        let left = source.with_text_range(0..6);
        let right = source.with_text_range(6..source.text.len());
        assert_eq!(left.text, "日\u{ad}a");
        assert_eq!(right.text, "\u{ad}b\u{ad}c");
        assert!(left.is_literal_soft_hyphen(3));
        assert!(!right.is_literal_soft_hyphen(0));
        assert!(right.is_literal_soft_hyphen(3));
        assert_eq!(left.text + &right.text, source.text);
    }
}
