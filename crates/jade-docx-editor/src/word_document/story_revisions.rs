//! Tracked changes in a header or footer.
//!
//! A story is a part of its own, and the header/footer editor writes its text
//! into the part's XML. With 変更履歴の記録 on, or beside a change already
//! recorded, the same edit is a matter of insertions, deletions and marks,
//! which the body's commands know. So the edit opens the story as a document
//! of its own, runs the body's command there and writes the part back.

use super::*;
use crate::commands::delete_text::{DeleteDirection, DeleteTextCommand};
use crate::commands::insert_paragraph_break::InsertParagraphBreaksCommand;
use crate::commands::insert_text::InsertTextCommand;
use crate::commands::{Command, CommandContext, CommandExecutor};

/// What a field's run says of its result: its own text, and the text the field
/// keeps beside it.
type SavedResult = (String, Option<String>);

/// A text edit of a header or footer.
#[derive(Clone, Copy)]
pub(crate) enum StoryTextEdit<'a> {
    /// Puts text in the place of the selection.
    Replace(&'a str),
    /// Backspace or Delete at the caret.
    Delete(DeleteDirection),
    /// Enter, that many times.
    Break(usize),
}

impl WordDocument {
    /// Whether text edits of `paragraphs` of a story are the body commands'
    /// to make: changes are recorded, or some are there already, or there is
    /// something a line written anew from its text would lose: an object, or
    /// text the view leaves out.
    pub(crate) fn hf_edit_needs_body_commands(
        &self,
        role: HeaderFooterRole,
        variant: HeaderFooterVariant,
        mut paragraphs: std::ops::RangeInclusive<usize>,
    ) -> bool {
        // A line does not say whether it is in a table whose style hides text.
        let styles_hide_text = (self.styles_part.as_ref()).is_some_and(|it| it.hides_text());
        self.revision_session.is_some()
            || (styles_hide_text && self.left_out.hidden_text())
            || paragraphs.any(|index| {
                self.hf_ruler_paragraph(role, variant, index)
                    .is_some_and(|paragraph| {
                        let left_out = self.hidden_text_in(&paragraph, false);
                        let is_the_bodys = |run: &Run| {
                            run.revision.is_some()
                                || run.image.is_some()
                                || run.text_box.is_some()
                                || run.math.is_some()
                                || left_out.hides(run)
                        };
                        paragraph.runs.iter().any(is_the_bodys)
                            || paragraph
                                .properties
                                .as_ref()
                                .is_some_and(|properties| properties.mark_revision.is_some())
                    })
            })
    }

    /// Whether the line `index` of a story is all of its paragraph `index`.
    /// The lines count a row of a table once, the paragraphs its cells.
    pub(crate) fn hf_line_is_a_paragraph(
        &self,
        role: HeaderFooterRole,
        variant: HeaderFooterVariant,
        index: usize,
    ) -> bool {
        let Some(reference) = self.active_hf_reference(role, variant) else {
            return true;
        };
        let has_table = self
            .header_footer_body_for_reference(&reference)
            .is_some_and(|body| {
                body.elements
                    .iter()
                    .take(index + 1)
                    .any(|element| element.as_paragraph().is_none())
            });
        if !has_table {
            return true;
        }
        let paragraph = self
            .hf_part_path_for_reference(&reference)
            .and_then(|path| self.read_xml_part_content(&path))
            .and_then(|xml| DocxXmlDocument::parse(&xml).ok())
            .and_then(|xml| {
                let (id, _) = Self::hf_paragraph_run_ids(&xml, index).ok()?;
                let runs = Self::hf_text_runs(&xml, id)?;
                Some(runs.into_iter().map(|run| run.text).collect::<String>())
            });
        let line = self
            .hf_lines_for_edit(role, variant)
            .and_then(|lines| lines.into_iter().nth(index))
            .map(|line| {
                let text = [line.left, line.center, line.right].map(Option::unwrap_or_default);
                text.join("\t").trim_end_matches('\t').to_owned()
            });
        paragraph == line
    }

    /// Edits the text at `range`, in the display coordinates of the story's
    /// lines, as the body is edited, and returns where the caret goes. `None`
    /// when the range is no ordinary story text.
    pub(crate) fn edit_hf_story_as_body(
        &mut self,
        role: HeaderFooterRole,
        variant: HeaderFooterVariant,
        range: SelectionRange,
        edit: StoryTextEdit<'_>,
    ) -> Result<Option<TextPosition>, String> {
        let (start, _) = range.normalized();
        let has_caret_format = match self.hf_caret_format.clone() {
            Some((path, caret)) if range.is_collapsed() && caret == start => {
                path == self.resolve_header_footer_part_path_for(role, variant)?
            }
            _ => false,
        };
        self.edit_hf_story(role, variant, range, |story, selection| {
            let range = selection.ok_or("the story caret is unavailable")?;
            let command: Box<dyn Command> = match edit {
                StoryTextEdit::Replace(text) => {
                    let waiting = story.take_caret_format_run(range.anchor, has_caret_format);
                    Box::new(match waiting {
                        Some(format) if has_caret_format => {
                            InsertTextCommand::new(range, text.into(), None).formatted_as(format)
                        }
                        waiting => InsertTextCommand::new(range, text.into(), waiting.flatten()),
                    })
                }
                StoryTextEdit::Delete(direction) => {
                    Box::new(DeleteTextCommand::new(range, direction))
                }
                StoryTextEdit::Break(count) => {
                    Box::new(InsertParagraphBreaksCommand::new(range, count))
                }
            };
            story.run_story_command(selection, command)
        })
        .and_then(|position| {
            if matches!(edit, StoryTextEdit::Replace(text) if text.contains('\t')) {
                self.give_story_tab_stops(role, variant, start.paragraph)?;
            }
            Ok(position)
        })
    }

    /// Runs a command of the body on a story; see [`Self::edit_hf_story`].
    pub(crate) fn run_story_command(
        &mut self,
        selection: &mut Option<SelectionRange>,
        command: Box<dyn Command>,
    ) -> Result<(), String> {
        CommandExecutor::new()
            .execute(command, &mut CommandContext::new(self, selection))
            .map_err(|error| error.to_string())
    }

    /// Runs `edit` on the story as a document of its own, with the range as
    /// that document's selection, and writes the story back. Returns where the
    /// caret goes, or `None` when the range is no ordinary story text.
    pub(crate) fn edit_hf_story(
        &mut self,
        role: HeaderFooterRole,
        variant: HeaderFooterVariant,
        range: SelectionRange,
        edit: impl FnOnce(&mut Self, &mut Option<SelectionRange>) -> Result<(), String>,
    ) -> Result<Option<TextPosition>, String> {
        let path = self.resolve_header_footer_part_path_for(role, variant)?;
        let mut story = self.open_hf_story(&path)?;
        let Some(surfaces) = story.story_paragraph_surfaces() else {
            return Ok(None);
        };
        let (start, end) = range.normalized();
        let Some(field_text) = story.show_fields_in(&surfaces, start, end) else {
            return Ok(None);
        };
        let surface = |position: TextPosition| {
            surfaces
                .get(position.paragraph)
                .map(|&index| TextPosition::new(index, position.offset))
        };
        let (Some(anchor), Some(focus)) = (surface(start), surface(end)) else {
            return Ok(None);
        };
        let mut selection = Some(SelectionRange::new(
            story.model_to_rendered_text_position(anchor),
            story.model_to_rendered_text_position(focus),
        ));
        // What the edit adds to the file goes with the story's own part.
        story.document_part = self.parts.get(&path).cloned();
        self.exchange_package_with(&mut story);
        let edited = edit(&mut story, &mut selection);
        self.exchange_package_with(&mut story);
        edited?;
        if let (Some(part), Some(edited)) = (self.parts.get_mut(&path), &story.document_part) {
            part.relationships.clone_from(&edited.relationships);
        }
        let caret = selection.ok_or("the story caret is unavailable")?.focus;
        let caret = story.rendered_to_model_text_position(caret);
        let position = story.story_paragraph_surfaces().and_then(|surfaces| {
            let paragraph = surfaces
                .iter()
                .position(|&index| index == caret.paragraph)?;
            Some(TextPosition::new(paragraph, caret.offset))
        });
        story.put_field_text_back(&field_text);
        self.save_hf_story(role, variant, &path, story)?;
        position
            .map(Some)
            .ok_or_else(|| "the story caret is unavailable".into())
    }

    /// Trades the parts of the file with `story`'s.
    fn exchange_package_with(&mut self, story: &mut Self) {
        std::mem::swap(&mut self.package, &mut story.package);
        std::mem::swap(&mut self.parts, &mut story.parts);
        std::mem::swap(&mut self.binary_parts, &mut story.binary_parts);
        std::mem::swap(&mut self.removed_parts, &mut story.removed_parts);
    }

    /// Marks what changed in the headers and footers since `before` where the
    /// edit has left no mark itself. The edit has already been made.
    pub(crate) fn record_hf_changes(&mut self, before: &Self) -> Result<(), String> {
        if self.recording_revision_session().is_none() {
            return Ok(());
        }
        for path in self.compared_part_paths() {
            let Some(new) = self.read_xml_part_content(&path) else {
                continue;
            };
            let old = before.read_xml_part_content(&path);
            if old.as_ref() == Some(&new) {
                continue;
            }
            if let Some(marked) = self.marked_story(old.as_deref(), &new)? {
                self.upsert_xml_part_content(&path, marked);
                self.refresh_header_footer_lines_for(
                    HeaderFooterRole::Header,
                    HeaderFooterVariant::Default,
                    &path,
                )?;
            }
        }
        Ok(())
    }

    /// Records what an edit changed in the formatting of a story, given the
    /// document `before` it. The edit has already been made without a record.
    pub(crate) fn track_hf_formatting(
        &mut self,
        before: &Self,
        role: HeaderFooterRole,
        variant: HeaderFooterVariant,
    ) -> Result<(), String> {
        let Some(session) = self.recording_revision_session() else {
            return Ok(());
        };
        let path = self.resolve_header_footer_part_path_for(role, variant)?;
        let (Some(old), Some(new)) = (
            before.read_xml_part_content(&path),
            self.read_xml_part_content(&path),
        ) else {
            // The edit made the story.
            return Ok(());
        };
        if old == new {
            return Ok(());
        }
        let old = before.open_hf_story(&path)?;
        let mut story = self.open_hf_story(&path)?;
        let texts = |story: &Self| -> Vec<String> {
            (0..story.paragraph_count())
                .filter_map(|index| story.paragraph(index))
                .map(|paragraph| paragraph.runs.iter().map(|run| run.text.as_str()).collect())
                .collect()
        };
        if texts(&old) != texts(&story) {
            return Ok(());
        }
        // The two trees were parsed apart: the paragraphs pair up by order.
        let formats = old
            .paragraph_formats()
            .into_iter()
            .zip(story.paragraph_formats())
            .map(|((_, format), (id, _))| (id, format))
            .collect();
        story.track_paragraph_format_changes(
            formats,
            session.author.as_deref(),
            session.date.as_deref(),
        );
        if let (Some(document), Some(raw)) = (&old.document, &old.raw_document) {
            story.record_formatting_changes(&old.formatting_before(), document, raw)?;
        }
        self.save_hf_story(role, variant, &path, story)
    }

    /// The story part at `path` as a document of its own, with the styles,
    /// lists, recording switch and revision ids of this one, and what the view
    /// leaves out.
    pub(super) fn open_hf_story(&self, path: &str) -> Result<Self, String> {
        let existing = self
            .read_xml_part_content(path)
            .ok_or("missing story part")?;
        let (mut parsed, raw) = DocumentParser::new()
            .parse_document_xml_with_raw_tree(&existing)
            .map_err(|error| error.to_string())?;
        let raw = raw.map_err(|error| error.to_string())?;
        if let Some(body) = parsed.body.as_mut() {
            attach_block_xml_ids(&mut body.elements, raw.root(), &raw);
        }
        parsed.default_tab_stop = self
            .document
            .as_deref()
            .and_then(|document| document.default_tab_stop);
        let mut story = Self::from_document(parsed);
        story.raw_document = Some(raw);
        story.is_story_part = true;
        story.styles_part = self.styles_part.clone();
        story.numbering_part = self.numbering_part.clone();
        story.revision_session = self.revision_session.clone();
        story.next_revision_id = story.next_revision_id.max(self.next_revision_id);
        story.left_out = self.left_out.clone();
        Ok(story)
    }

    fn save_hf_story(
        &mut self,
        role: HeaderFooterRole,
        variant: HeaderFooterVariant,
        path: &str,
        story: Self,
    ) -> Result<(), String> {
        let xml = story
            .raw_document
            .as_ref()
            .ok_or("story XML is unavailable")?
            .to_string()
            .map_err(|error| error.to_string())?;
        self.upsert_xml_part_content(path, xml);
        self.next_revision_id = story.next_revision_id;
        self.refresh_header_footer_lines_for(role, variant, path)
    }

    /// The paragraph surface of each block of a story, as far as the blocks
    /// are paragraphs: the lines after a table are not addressed by theirs.
    pub(super) fn story_paragraph_surfaces(&self) -> Option<Vec<usize>> {
        let elements = &self.document.as_deref()?.body.as_ref()?.elements;
        let surfaces: HashMap<XmlNodeId, usize> = (0..self.paragraph_count())
            .filter_map(|index| Some((self.paragraph(index)?.node_id?, index)))
            .collect();
        elements
            .iter()
            .map_while(BodyElement::as_paragraph)
            .map(|paragraph| surfaces.get(&paragraph.node_id?).copied())
            .collect()
    }

    /// Gives the fields of the paragraphs from `start` to `end` the text the
    /// story's lines show for them, which offsets count, and returns the
    /// results they had. `None` when an endpoint is inside a field.
    fn show_fields_in(
        &mut self,
        surfaces: &[usize],
        start: TextPosition,
        end: TextPosition,
    ) -> Option<HashMap<XmlNodeId, SavedResult>> {
        let mut original = HashMap::new();
        // Backspace and Delete reach into the paragraph next to the caret's.
        let first = start.paragraph.saturating_sub(1);
        let last = (end.paragraph + 1).min(surfaces.len().checked_sub(1)?);
        for (index, &surface) in surfaces.iter().enumerate().take(last + 1).skip(first) {
            let mut shown = self.paragraph(surface)?.runs.clone();
            let mut offset = 0;
            for run in &mut shown {
                let text = Self::hf_field_edit_run_text(run)
                    .or_else(|| run.field.is_none().then(|| run.text.clone()))?;
                let limit = offset + text.len();
                if let Some(field) = run.field.as_mut() {
                    let splits = [start, end].iter().any(|endpoint| {
                        endpoint.paragraph == index
                            && offset < endpoint.offset
                            && endpoint.offset < limit
                    });
                    if splits {
                        return None;
                    }
                    let saved = (
                        std::mem::replace(&mut run.text, text),
                        field.take_saved_aside(),
                    );
                    original.insert(run.node_id?, saved);
                }
                offset = limit;
            }
            if !original.is_empty() {
                self.paragraph_mut(surface)?.runs = shown;
            }
        }
        Some(original)
    }

    fn put_field_text_back(&mut self, original: &HashMap<XmlNodeId, SavedResult>) {
        if original.is_empty() {
            return;
        }
        for index in 0..self.paragraph_count() {
            let mut restored = false;
            for run in self
                .paragraph_mut(index)
                .into_iter()
                .flat_map(|paragraph| &mut paragraph.runs)
            {
                let saved = run.node_id.and_then(|id| original.get(&id));
                if let (Some((text, aside)), Some(field)) = (saved, run.field.as_mut()) {
                    run.text.clone_from(text);
                    *field = field.clone().with_saved_aside(aside.clone());
                    restored = true;
                }
            }
            if restored {
                self.sync_paragraph_text_preserving_drawings(index);
            }
        }
    }

    /// Formatting picked at the caret waits there on an empty run; typing
    /// takes it. `plain`: also when it is no formatting at all.
    fn take_caret_format_run(
        &mut self,
        caret: TextPosition,
        plain: bool,
    ) -> Option<Option<RunProperties>> {
        let mut offset = 0;
        let at = self
            .paragraph(caret.paragraph)?
            .runs
            .iter()
            .position(|run| {
                let here = offset == caret.offset
                    && run.text.is_empty()
                    && (plain || run.properties.is_some())
                    && !Self::run_holds_an_object(run)
                    && !self.run_holds_more_than_text(run);
                offset += run.text.len();
                here
            })?;
        let paragraph = self.paragraph_mut(caret.paragraph)?;
        // The last run of an empty paragraph also keeps its formatting.
        if paragraph.runs.len() > 1 {
            return Some(paragraph.runs.remove(at).properties);
        }
        Some(paragraph.runs[at].properties.clone())
    }

    /// Whether the file has something in the run that the model does not carry
    /// in its text: a piece of a complex field, a tab stop, a note mark.
    fn run_holds_more_than_text(&self, run: &Run) -> bool {
        run.node_id
            .and_then(|id| self.raw_document.as_ref()?.element(id))
            .is_some_and(|element| {
                element.children.iter().any(|child| {
                    matches!(child, XmlNode::Element(child)
                        if !matches!(child.name.as_str(), "w:rPr" | "w:t"))
                })
            })
    }

    fn run_holds_an_object(run: &Run) -> bool {
        run.field.is_some()
            || run.image.is_some()
            || run.text_box.is_some()
            || run.math.is_some()
            || run.note_separator.is_some()
    }

    fn give_story_tab_stops(
        &mut self,
        role: HeaderFooterRole,
        variant: HeaderFooterVariant,
        paragraph: usize,
    ) -> Result<(), String> {
        let path = self.resolve_header_footer_part_path_for(role, variant)?;
        let (center, right) = self.header_footer_tab_stop_positions_twips();
        let mut story = self.open_hf_story(&path)?;
        let raw = story
            .raw_document
            .as_mut()
            .ok_or("story XML is unavailable")?;
        let (id, _) = Self::hf_paragraph_run_ids(raw, paragraph)?;
        let mut children = std::mem::take(
            &mut raw
                .element_mut(id)
                .ok_or("missing story paragraph")?
                .children,
        );
        Self::ensure_header_footer_tab_stops(raw, &mut children, center, right);
        raw.element_mut(id)
            .ok_or("missing story paragraph")?
            .children = children;
        raw.rebuild_index_for_subtree(id);
        self.save_hf_story(role, variant, &path, story)
    }
}

#[cfg(test)]
#[path = "story_revisions_tests.rs"]
mod tests;
