use super::paragraph_property_sync::{
    snapshot_paragraph_properties_xml, sync_paragraph_numbering_xml, sync_paragraph_style_xml,
};
use super::raw_xml_undo::RawXmlUndo;
use super::set_numbering::{
    numbering_under_style, tracked_change_supplies_numbering, NUMBERING_OFF,
};
use super::text_edit::append_runs;
use super::{Command, CommandContext, CommandError, CommandResult, HistoryRenderFootprint};
use crate::document::{Numbering, Paragraph};
use crate::word_document::{keep_declared_paragraph_properties, WordDocument};
use jade_docx_layout::selection::{SelectionRange, TextPosition};

/// The paragraph after `paragraph_index` in its story. A body paragraph's
/// next one is the next body paragraph in the paragraph order: the text
/// boxes the paragraph hosts and the footnotes it references are listed
/// between them. A text box paragraph's is the next in its box.
fn next_story_paragraph(ctx: &CommandContext<'_>, paragraph_index: usize) -> Option<usize> {
    let count = ctx.document.paragraph_count();
    if !ctx.document.is_body_paragraph_surface(paragraph_index) {
        return (paragraph_index + 1 < count).then_some(paragraph_index + 1);
    }
    (paragraph_index + 1..count).find(|&index| ctx.document.is_body_paragraph_surface(index))
}

/// Whether `paragraph` carries text boxes or note references, whose own
/// paragraphs are listed by where it stands and which of its runs holds them.
fn places_other_stories(paragraph: &Paragraph) -> bool {
    paragraph.runs.iter().any(|run| {
        run.text_box.is_some()
            || !run.footnote_reference_ids.is_empty()
            || !run.endnote_reference_ids.is_empty()
    })
}

fn merge_paragraph_with_next(
    ctx: &mut CommandContext<'_>,
    paragraph_index: usize,
    restore_body_xml: bool,
) -> CommandResult<()> {
    let before_count = ctx.document.paragraph_count();
    let next_index =
        next_story_paragraph(ctx, paragraph_index).ok_or(CommandError::ParagraphUnavailable)?;
    // The next paragraph's text boxes go out of the order with it, and come
    // back with its runs.
    let hosted = ctx.document.hosted_text_box_surface_count(next_index);

    let moved_runs = {
        let paragraph = ctx
            .document
            .paragraph_mut(next_index)
            .ok_or(CommandError::ParagraphUnavailable)?;
        std::mem::take(&mut paragraph.runs)
    };

    // A removal keeps the surfaces current, but it can report false for
    // paragraphs without node_id, and then leaves them alone. Rebuild them
    // there, and validate by paragraph-count delta instead.
    let removed = if restore_body_xml {
        ctx.document
            .remove_body_paragraph_before_xml_rollback(next_index)
    } else {
        ctx.document.remove_paragraph_at(next_index)
    };
    if !removed {
        ctx.document.rebuild_paragraph_surfaces();
    }
    let after_count = ctx.document.paragraph_count();
    if before_count != after_count + 1 + hosted {
        return Err(CommandError::ParagraphUnavailable);
    }

    let paragraph = ctx
        .document
        .paragraph_mut(paragraph_index)
        .ok_or(CommandError::ParagraphUnavailable)?;
    append_runs(&mut paragraph.runs, moved_runs);
    // Joining runs moves no body paragraph. Only the stories they carry, or
    // ones the join skipped over, are listed anew.
    if next_index != paragraph_index + 1 || places_other_stories(paragraph) {
        ctx.document.rebuild_paragraph_surfaces();
    }
    if !restore_body_xml {
        ctx.document.sync_paragraph_text(paragraph_index);
    }

    Ok(())
}

/// Undo state for paragraph breaks outside notes.
///
/// Undo merges the split back, restores the paragraph as it was and rolls
/// the round-trip XML back to exactly its state before the break. A tracked
/// break also marks the new paragraph mark inserted, taking a revision id,
/// so the revision id counter goes back too and a redo reuses the same ids.
/// Snapshotting the whole document for this cost ~130 ms per tracked Enter
/// on yokohama.
///
/// Merging alone is not an undo: the merged paragraph's XML is rebuilt from
/// its runs, which loses whatever else the split moved into the new
/// paragraph. A break at the start of a commented paragraph moves the
/// comment's range markers there, and the merge dropped them.
struct SplitUndo {
    paragraph: Paragraph,
    revision_id: u32,
    raw_xml_undo: RawXmlUndo,
}

impl SplitUndo {
    fn begin(ctx: &mut CommandContext<'_>, paragraph_index: usize) -> CommandResult<Self> {
        let paragraph = ctx
            .document
            .paragraph(paragraph_index)
            .cloned()
            .ok_or(CommandError::ParagraphUnavailable)?;
        let revision_id = ctx.document.revision_id_counter();
        let mut raw_xml_undo = RawXmlUndo::default();
        raw_xml_undo.begin(ctx);
        Ok(Self {
            paragraph,
            revision_id,
            raw_xml_undo,
        })
    }

    /// Stops recording once the breaks are in.
    fn finish(&mut self, ctx: &mut CommandContext<'_>) {
        self.raw_xml_undo.finish(ctx, true);
    }

    /// Merges the `count` paragraphs split off after `start` back into it.
    fn undo(
        mut self,
        ctx: &mut CommandContext<'_>,
        start: usize,
        count: usize,
    ) -> CommandResult<()> {
        self.raw_xml_undo.finish(ctx, true);
        let paragraph = self.paragraph;
        // Without a merge this puts back a split that failed part-way, whose
        // surfaces are not known to match the body.
        let relist = count == 0 || places_other_stories(&paragraph);
        // A plain body split already has the original model and XML.
        // Rewriting either XML element during the merge would shift all
        // following siblings, only to undo that shift before rollback.
        let restore_body_xml = !relist
            && self.raw_xml_undo.restores_xml()
            && ctx.document.is_body_paragraph_surface(start);
        let restore_section = count == 0
            || paragraph
                .properties
                .as_ref()
                .is_some_and(|p| p.section.is_some())
            || !ctx.document.is_top_level_body_paragraph_surface(start)
            || ctx
                .document
                .paragraph(start)
                .and_then(|p| p.properties.as_ref())
                .is_some_and(|p| p.section.is_some());
        self.raw_xml_undo.undo(ctx, |ctx| {
            // Each split-off paragraph is the body paragraph after the one
            // before it; merging the last first leaves the earlier indices.
            let mut halves = vec![start];
            for _ in 0..count {
                let previous = *halves.last().expect("start");
                halves.push(
                    next_story_paragraph(ctx, previous)
                        .ok_or(CommandError::ParagraphUnavailable)?,
                );
            }
            for &index in halves[..count].iter().rev() {
                merge_paragraph_with_next(ctx, index, restore_body_xml)?;
            }
            // The merge rebuilds the paragraph from its halves, bound to XML
            // the roll-back replaces with the original element; restore the
            // original paragraph with it.
            *ctx.document
                .paragraph_mut(start)
                .ok_or(CommandError::ParagraphUnavailable)? = paragraph;
            Ok(())
        })?;
        ctx.document.restore_revision_id_counter(self.revision_id);
        if relist {
            ctx.document.rebuild_paragraph_surfaces();
        } else {
            ctx.document.mark_paragraph_text_metrics_dirty(start);
        }
        // Removing each tail has already updated the section ranges.
        // Rebuild when restoring the original mark changes a section break.
        if restore_section {
            if let Some(document) = ctx.document.document_mut() {
                WordDocument::rebuild_section_ranges(document);
            }
        }
        Ok(())
    }
}

/// Splits the active paragraph at the caret position, creating a new paragraph
/// that inherits the original paragraph properties.
pub struct InsertParagraphBreakCommand {
    range: SelectionRange,
    previous_selection: Option<SelectionRange>,
    applied_start_paragraph: Option<usize>,
    /// Only note stories require a full package snapshot on Enter.
    previous_snapshot: Option<Box<crate::word_document::WordDocumentSnapshot>>,
    split_undo: Option<SplitUndo>,
}

impl InsertParagraphBreakCommand {
    /// Creates a new paragraph break command for the provided caret range.
    pub fn new(range: SelectionRange) -> Self {
        Self {
            range,
            previous_selection: None,
            applied_start_paragraph: None,
            previous_snapshot: None,
            split_undo: None,
        }
    }
}

/// Splits the active paragraph multiple times, inserting `count` paragraph breaks.
pub struct InsertParagraphBreaksCommand {
    range: SelectionRange,
    count: usize,
    previous_selection: Option<SelectionRange>,
    applied_start_paragraph: Option<usize>,
    applied_count: usize,
    /// Only note stories require a full package snapshot on Enter.
    previous_snapshot: Option<Box<crate::word_document::WordDocumentSnapshot>>,
    split_undo: Option<SplitUndo>,
}

impl InsertParagraphBreaksCommand {
    /// Creates a new multi-break command for the provided caret range.
    pub fn new(range: SelectionRange, count: usize) -> Self {
        Self {
            range,
            count: count.max(1),
            previous_selection: None,
            applied_start_paragraph: None,
            applied_count: 0,
            previous_snapshot: None,
            split_undo: None,
        }
    }
}

impl Command for InsertParagraphBreakCommand {
    fn history_render_footprint(&self) -> HistoryRenderFootprint {
        HistoryRenderFootprint::FromParagraph {
            index: self.range.focus.paragraph,
        }
    }

    fn name(&self) -> &'static str {
        "insert_paragraph_break"
    }

    /// Executes the paragraph split, cloning paragraph properties and inserting
    /// the trailing content into a new paragraph.
    fn apply(&mut self, ctx: &mut CommandContext<'_>) -> CommandResult<()> {
        self.applied_start_paragraph = None;
        self.previous_snapshot = None;
        self.split_undo = None;
        if !self.range.is_collapsed() {
            return Err(CommandError::UnsupportedSelection);
        }
        let recording = ctx.document.revision_session().is_some();

        let position = self.range.focus;
        let paragraph_count = ctx.document.paragraph_count();
        if position.paragraph >= paragraph_count {
            return Err(CommandError::ParagraphUnavailable);
        }

        self.previous_selection = *ctx.selection;

        let paragraph = ctx
            .document
            .paragraph(position.paragraph)
            .ok_or(CommandError::ParagraphUnavailable)?;
        let paragraph_len: usize = paragraph.runs.iter().map(|run| run.text.len()).sum();
        let caret_offset = ctx
            .document
            .rendered_to_model_text_position(position)
            .offset
            .min(paragraph_len);
        // After a reference mark ("Hello¹|") the mark stays in this paragraph,
        // and so does an inline object right before the caret ("AB🖼|C").
        let behind_mark = behind_reference_mark(ctx.document, position);
        let after_objects = ctx.document.rendered_objects_before_caret(position);

        let split_at_end = at_rendered_end(ctx.document, position);

        if ctx.document.is_note_paragraph_surface(position.paragraph) {
            self.previous_snapshot = Some(Box::new(
                ctx.document
                    .snapshot_including_package()
                    .ok_or(CommandError::DocumentUnavailable)?,
            ));
        } else {
            self.split_undo = Some(SplitUndo::begin(ctx, position.paragraph)?);
        }

        if !ctx.document.split_paragraph_at_keeping(
            position.paragraph,
            caret_offset,
            behind_mark,
            after_objects,
        ) {
            if let Some(snapshot) = self.previous_snapshot.take() {
                ctx.document.restore_snapshot(*snapshot);
            }
            if let Some(split) = self.split_undo.take() {
                split.undo(ctx, position.paragraph, 0)?;
            }
            return Err(CommandError::ParagraphUnavailable);
        }

        if recording {
            if let Err(error) = ctx
                .document
                .mark_inserted_paragraph_break(position.paragraph)
            {
                if let Some(snapshot) = self.previous_snapshot.take() {
                    ctx.document.restore_snapshot(*snapshot);
                }
                if let Some(split) = self.split_undo.take() {
                    split.undo(ctx, position.paragraph, 1)?;
                }
                return Err(CommandError::Custom(error));
            }
        }

        self.applied_start_paragraph = Some(position.paragraph);

        // Word: Enter at the end of a paragraph starts the style's `w:next`
        // paragraph (a heading is followed by Normal). A split inside the
        // text keeps the style on both halves.
        // The new paragraph is the next one of the story: the notes a
        // reference left before the split put their paragraphs between.
        let new_paragraph =
            next_story_paragraph(ctx, position.paragraph).unwrap_or(position.paragraph + 1);
        if split_at_end {
            apply_next_style(ctx.document, new_paragraph);
        }
        if let Some(split) = self.split_undo.as_mut() {
            split.finish(ctx);
        }

        let new_focus = TextPosition::new(new_paragraph, 0);
        *ctx.selection = Some(SelectionRange::collapsed(new_focus));

        Ok(())
    }

    /// Restores the document by merging the inserted paragraph back and
    /// rolling its XML back.
    fn undo(&mut self, ctx: &mut CommandContext<'_>) -> CommandResult<()> {
        if let Some(snapshot) = self.previous_snapshot.take() {
            self.applied_start_paragraph = None;
            ctx.document.restore_snapshot(*snapshot);
            *ctx.selection = self.previous_selection;
            return Ok(());
        }
        let (Some(split), Some(start)) =
            (self.split_undo.take(), self.applied_start_paragraph.take())
        else {
            return Err(CommandError::Custom("missing state for undo".into()));
        };
        split.undo(ctx, start, 1)?;
        *ctx.selection = self.previous_selection;
        Ok(())
    }
}

/// Whether the caret is right behind a note reference mark, which Enter
/// then leaves in this paragraph. A mark and a picture at the same model
/// offset are told apart by which one the caret is right after: between a
/// picture and the mark after it ("AB🖼|¹CD") the mark goes down, behind
/// both ("AB🖼¹|CD") it stays.
fn behind_reference_mark(document: &WordDocument, position: TextPosition) -> bool {
    document.rendered_position_follows_reference_mark(position)
        && !document.rendered_position_follows_object(position)
}

/// Whether rendered `position` is at the very end of its paragraph, where
/// Enter starts the style's `w:next` paragraph. The model offset alone put
/// the caret before a picture that ends a heading ("Heading|🖼") there too,
/// and the new paragraph that gets the picture took `w:next` (#1153).
fn at_rendered_end(document: &WordDocument, position: TextPosition) -> bool {
    position.offset >= document.rendered_paragraph_len(position.paragraph)
}

/// Gives the freshly split paragraph its style's `w:next` style: the style
/// id, the next style's paragraph and run properties in place of the ones
/// cloned from the source, and the `w:pStyle` in the package. Undo merges
/// the paragraph back, which drops these with it.
fn apply_next_style(document: &mut WordDocument, paragraph_index: usize) {
    apply_next_style_from(document, paragraph_index, None);
}

pub(crate) fn apply_next_style_from(
    document: &mut WordDocument,
    paragraph_index: usize,
    source_style: Option<&str>,
) {
    let Some(styles) = document.styles_part.as_ref() else {
        return;
    };
    let current_style = source_style
        .or_else(|| {
            document
                .paragraph(paragraph_index)
                .and_then(|paragraph| paragraph.properties.as_ref())
                .and_then(|props| props.style.as_deref())
        })
        // Loading resolves absent/undefined paragraph styles through the
        // document's default. Enter must use that same effective style's next.
        .filter(|id| styles.get_style(id).is_some())
        .or_else(|| styles.default_paragraph_style_id())
        .map(str::to_string);
    let Some(current_style) = current_style else {
        return;
    };
    let target_style = document
        .paragraph(paragraph_index)
        .and_then(|paragraph| paragraph.properties.as_ref())
        .and_then(|props| props.style.as_deref());
    let next_style = styles
        .get_style(&current_style)
        .and_then(|style| style.next_style.clone())
        .filter(|next| styles.get_style(next).is_some())
        .unwrap_or_else(|| current_style.clone());
    // A batch split initially clones the original style into every paragraph.
    // Once a chain ends, subsequent paragraphs still inherit its terminal style.
    if next_style == current_style
        && (source_style.is_none() || target_style == Some(current_style.as_str()))
    {
        return;
    }
    // What the paragraph inherits, docDefaults and table style included, as
    // a reload resolves it: the style's own properties alone left a style
    // without spacing of its own with none, where the reload has the
    // document's default space after.
    let style_paragraph_props =
        document.inherited_paragraph_properties(paragraph_index, Some(&next_style));
    // The numbering a style's w:numPr gives is resolved into its paragraphs
    // at load, apart from its other properties.
    let style_numbering = styles
        .resolve_numbering(&next_style)
        .filter(|numbering| numbering.id.is_some());
    // The split copied the source's w:pPr, and only w:pStyle changes in it:
    // what it declares stays the paragraph's own, as a reload reads it.
    let declared: Vec<String> = document.paragraph_declared_property_tags(paragraph_index);
    let is_declared = |tag: &str| declared.iter().any(|declared| declared == tag);
    let declared_attributes = document.paragraph_declared_property_attributes(paragraph_index);
    let is_declared_attribute = |tag: &str, attribute: &str| {
        declared_attributes
            .iter()
            .any(|(declared, name)| declared == tag && name == attribute)
    };
    // The new paragraph has the source's mark, with any pending property
    // change on it. The reader numbers a paragraph by the list such a change
    // records, so a next style without numbering has to turn it off.
    let properties_xml = snapshot_paragraph_properties_xml(document, paragraph_index);
    let tracked_numbering = !is_declared("w:numPr")
        && style_numbering.is_none()
        && tracked_change_supplies_numbering(properties_xml.as_ref());
    if let Some(paragraph) = document.paragraph_mut(paragraph_index) {
        let before = paragraph.properties.clone().unwrap_or_default();
        let mut props = style_paragraph_props.unwrap_or_default();
        props.style = Some(next_style.as_str().into());
        keep_declared_paragraph_properties(&mut props, &before, is_declared, is_declared_attribute);
        props.numbering = if is_declared("w:numPr") {
            numbering_under_style(
                properties_xml.as_ref(),
                before.numbering,
                style_numbering.as_ref(),
            )
        } else if tracked_numbering {
            Some(Numbering {
                id: Some(NUMBERING_OFF.to_string()),
                level: None,
            })
        } else {
            style_numbering
        };
        paragraph.properties = Some(props);
        // The split is at the end, so these runs are empty: the place the
        // next character goes. It takes the next style's formatting and none
        // of the source run's, in the package as in the model. The copied
        // `w:rPr` stayed, so typed text was saved in the source's formatting
        // (a heading's colour) while it showed in the next style's.
        for run in &mut paragraph.runs {
            run.properties = None;
        }
    }
    document.remove_paragraph_run_properties(paragraph_index, CHARACTER_FORMATTING_TAGS);
    document.apply_run_font_defaults_at(paragraph_index);
    sync_paragraph_style_xml(document, paragraph_index, Some(next_style.as_str()));
    // The mark is copied with the source's `w:pPr`. Its font sets the height
    // of the new, empty line, so it has to go like the runs' formatting.
    super::paragraph_property_sync::sync_paragraph_mark_run_properties_xml(
        document,
        paragraph_index,
    );
    if tracked_numbering {
        sync_paragraph_numbering_xml(document, paragraph_index, Some(NUMBERING_OFF), None);
    }
}

/// The `w:rPr` children of character formatting, which an Enter at the end of
/// a paragraph does not carry into the next style's paragraph.
const CHARACTER_FORMATTING_TAGS: &[&str] = &[
    "w:rStyle",
    "w:b",
    "w:bCs",
    "w:i",
    "w:iCs",
    "w:u",
    "w:strike",
    "w:dstrike",
    "w:caps",
    "w:smallCaps",
    "w:vanish",
    "w:specVanish",
    "w:shadow",
    "w:outline",
    "w:emboss",
    "w:imprint",
    "w:em",
    "w:effect",
    "w:vertAlign",
    "w:position",
    "w:spacing",
    "w:snapToGrid",
    "w:kern",
    "w:w",
    "w:fitText",
    "w:sz",
    "w:szCs",
    "w:rFonts",
    "w:lang",
    "w:color",
    "w:highlight",
    "w:shd",
    "w:bdr",
];

impl Command for InsertParagraphBreaksCommand {
    fn history_render_footprint(&self) -> HistoryRenderFootprint {
        HistoryRenderFootprint::FromParagraph {
            index: self.range.focus.paragraph,
        }
    }

    fn name(&self) -> &'static str {
        "insert_paragraph_breaks"
    }

    fn apply(&mut self, ctx: &mut CommandContext<'_>) -> CommandResult<()> {
        self.applied_start_paragraph = None;
        self.applied_count = 0;
        self.previous_snapshot = None;
        self.split_undo = None;
        if !self.range.is_collapsed() {
            return Err(CommandError::UnsupportedSelection);
        }
        let recording = ctx.document.revision_session().is_some();

        if ctx
            .document
            .is_note_paragraph_surface(self.range.focus.paragraph)
        {
            self.previous_snapshot = Some(Box::new(
                ctx.document
                    .snapshot_including_package()
                    .ok_or(CommandError::DocumentUnavailable)?,
            ));
        } else {
            self.split_undo = Some(SplitUndo::begin(ctx, self.range.focus.paragraph)?);
        }

        self.previous_selection = *ctx.selection;
        self.applied_start_paragraph = Some(self.range.focus.paragraph);

        let mut collapsed = self.range;
        for _ in 0..self.count {
            let position = collapsed.focus;
            let Some(paragraph) = ctx.document.paragraph(position.paragraph) else {
                if let Some(split) = self.split_undo.take() {
                    split.undo(ctx, self.range.focus.paragraph, self.applied_count)?;
                    self.applied_start_paragraph = None;
                    self.applied_count = 0;
                }
                return Err(CommandError::ParagraphUnavailable);
            };
            let paragraph_len: usize = paragraph.runs.iter().map(|run| run.text.len()).sum();
            let caret_offset = ctx
                .document
                .rendered_to_model_text_position(position)
                .offset
                .min(paragraph_len);
            let behind_mark = behind_reference_mark(ctx.document, position);
            let after_objects = ctx.document.rendered_objects_before_caret(position);
            let split_at_end = at_rendered_end(ctx.document, position);

            if !ctx.document.split_paragraph_at_keeping(
                position.paragraph,
                caret_offset,
                behind_mark,
                after_objects,
            ) {
                if let Some(snapshot) = self.previous_snapshot.take() {
                    ctx.document.restore_snapshot(*snapshot);
                }
                if let Some(split) = self.split_undo.take() {
                    split.undo(ctx, self.range.focus.paragraph, self.applied_count)?;
                }
                self.applied_start_paragraph = None;
                self.applied_count = 0;
                return Err(CommandError::ParagraphUnavailable);
            }
            if recording {
                if let Err(error) = ctx
                    .document
                    .mark_inserted_paragraph_break(position.paragraph)
                {
                    if let Some(snapshot) = self.previous_snapshot.take() {
                        ctx.document.restore_snapshot(*snapshot);
                    }
                    if let Some(split) = self.split_undo.take() {
                        split.undo(ctx, self.range.focus.paragraph, self.applied_count + 1)?;
                    }
                    self.applied_start_paragraph = None;
                    self.applied_count = 0;
                    return Err(CommandError::Custom(error));
                }
            }
            // Same rule as the single break: Enter at the end of the text
            // starts the style's `w:next` paragraph.
            let new_paragraph =
                next_story_paragraph(ctx, position.paragraph).unwrap_or(position.paragraph + 1);
            if split_at_end {
                apply_next_style(ctx.document, new_paragraph);
            }

            let new_focus = TextPosition::new(new_paragraph, 0);
            collapsed = SelectionRange::collapsed(new_focus);
            self.applied_count = self.applied_count.saturating_add(1);
        }

        if let Some(split) = self.split_undo.as_mut() {
            split.finish(ctx);
        }
        *ctx.selection = Some(collapsed);
        Ok(())
    }

    fn undo(&mut self, ctx: &mut CommandContext<'_>) -> CommandResult<()> {
        if let Some(snapshot) = self.previous_snapshot.take() {
            self.applied_start_paragraph = None;
            self.applied_count = 0;
            ctx.document.restore_snapshot(*snapshot);
            *ctx.selection = self.previous_selection;
            return Ok(());
        }
        let (Some(split), Some(start)) =
            (self.split_undo.take(), self.applied_start_paragraph.take())
        else {
            return Err(CommandError::Custom("missing state for undo".into()));
        };
        split.undo(ctx, start, std::mem::take(&mut self.applied_count))?;
        *ctx.selection = self.previous_selection;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::{CommandContext, CommandExecutor};
    use crate::document::{
        Body, BodyElement, Document, MathRun, Paragraph, Run, RunField, RunFieldKind,
    };
    use crate::word_document::WordDocument;
    use crate::Options;
    use futures::executor;
    use jade_docx_layout::selection::{SelectionRange, TextPosition};
    use std::path::PathBuf;

    /// Resolves a fixture file relative to the crate.
    fn fixture_path(name: &str) -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join("public")
            .join("fixtures")
            .join(name)
    }

    /// Returns a single-paragraph document containing `text`.
    fn sample_document(text: &str) -> WordDocument {
        let paragraph = Paragraph {
            runs: vec![Run {
                text: text.to_string(),
                properties: None,
                image: None,
                text_box: None,
                math: None,
                field: None,
                hyperlink: None,
                node_id: None,
                text_node_id: None,
                text_controls: None,
                revision_node_id: None,
                comment_reference_ids: Vec::new(),
                footnote_reference_ids: Vec::new(),
                endnote_reference_ids: Vec::new(),
                note_separator: None,
                has_footnote_ref: false,
                has_endnote_ref: false,
                revision: None,
            }],
            properties: None,
            node_id: None,
            comment_ranges: Vec::new(),
            comment_markers: Vec::new(),
        };

        WordDocument::from_document(Document {
            body: Some(Body {
                elements: vec![BodyElement::from_paragraph(paragraph)],
            }),
            ..Document::default()
        })
    }

    /// Collects the plain text contents of a paragraph for assertions.
    fn paragraph_text(paragraph: &Paragraph) -> String {
        paragraph.runs.iter().map(|run| run.text.as_str()).collect()
    }

    /// A tracked Enter undoes through an XML journal and a paragraph backup,
    /// not a snapshot of the whole document: undo restores the saved bytes and
    /// the revision id counter, a redo reproduces the same ids, and the
    /// paragraph stays bound to its XML afterwards.
    #[test]
    fn tracked_paragraph_breaks_undo_without_a_document_snapshot() {
        let data = std::fs::read(fixture_path("contract.docx")).expect("read fixture");
        for count in [1, 2] {
            let mut doc =
                executor::block_on(WordDocument::load(&data, &Options::default())).expect("load");
            doc.set_revision_session(Some(crate::word_document::RevisionSession {
                author: Some("reviewer".into()),
                date: Some("2026-10-05T00:00:00Z".into()),
                date_utc: None,
            }));
            let k = (0..doc.paragraph_count())
                .find(|&k| {
                    !doc.is_note_paragraph_surface(k)
                        && doc
                            .paragraph(k)
                            .is_some_and(|p| paragraph_text(p).len() >= 6)
                })
                .expect("a body paragraph with text");
            let original = doc.export_docx().expect("export");
            // Undo must give back the paragraph model as well as the XML; a
            // model rebuilt from the split halves would rewrite that XML on
            // the next edit.
            let original_paragraph = format!("{:?}", doc.paragraph(k));
            let paragraphs = doc.paragraph_count();
            let revision_id = doc.revision_id_counter();
            let range = SelectionRange::collapsed(
                doc.model_to_rendered_text_position(TextPosition::new(k, 3)),
            );
            let mut command: Box<dyn Command> = if count == 1 {
                Box::new(InsertParagraphBreakCommand::new(range))
            } else {
                Box::new(InsertParagraphBreaksCommand::new(range, count))
            };
            let mut selection = Some(range);

            // A redo takes the same revision ids. New paragraphs get fresh
            // `w14:paraId`s: node ids keep counting up rather than being reused.
            let without_para_ids = |doc: &WordDocument| {
                let xml = document_xml(doc);
                let mut out = String::with_capacity(xml.len());
                let mut rest = xml.as_str();
                while let Some(at) = rest.find(" w14:paraId=\"") {
                    out.push_str(&rest[..at]);
                    let after = &rest[at + " w14:paraId=\"".len()..];
                    rest = &after[after.find('"').map_or(after.len(), |end| end + 1)..];
                }
                out.push_str(rest);
                out
            };
            let mut applied = None;
            for round in ["apply", "redo"] {
                {
                    let mut ctx = CommandContext::new(&mut doc, &mut selection);
                    command.apply(&mut ctx).expect(round);
                }
                assert_eq!(
                    doc.paragraph_count(),
                    paragraphs + count,
                    "{count}: {round}"
                );
                let xml = without_para_ids(&doc);
                assert!(
                    xml.contains("<w:ins w:id="),
                    "{count}: the break is tracked"
                );
                match &applied {
                    None => applied = Some(xml),
                    Some(first) => assert!(xml == *first, "{count}: a redo matches the apply"),
                }
                {
                    let mut ctx = CommandContext::new(&mut doc, &mut selection);
                    command.undo(&mut ctx).expect("undo");
                }
                assert_eq!(doc.paragraph_count(), paragraphs, "{count}: {round} undone");
                assert_eq!(
                    format!("{:?}", doc.paragraph(k)),
                    original_paragraph,
                    "{count}"
                );
                assert_eq!(doc.revision_id_counter(), revision_id, "{count}");
                assert!(
                    doc.export_docx().expect("export") == original,
                    "{count}: {round} undone exports the original bytes"
                );
            }

            doc.set_revision_session(None);
            let marker = format!("改行を戻した後{count}");
            let mut insert = crate::commands::insert_text::InsertTextCommand::new(
                SelectionRange::collapsed(
                    doc.model_to_rendered_text_position(TextPosition::new(k, 0)),
                ),
                marker.clone(),
                None,
            );
            let mut ctx = CommandContext::new(&mut doc, &mut selection);
            insert.apply(&mut ctx).expect("type");
            assert!(
                document_xml(&doc).contains(&marker),
                "{count}: typed text is saved"
            );
        }
    }

    /// A tracked break that cannot be marked (here: no round-trip XML) fails
    /// without leaving its split behind, and without a document snapshot.
    #[test]
    fn failed_tracked_paragraph_break_leaves_the_document_unchanged() {
        for count in [1, 2] {
            let mut doc = sample_document("abcdef");
            doc.set_revision_session(Some(crate::word_document::RevisionSession {
                author: Some("reviewer".into()),
                date: None,
                date_utc: None,
            }));
            let range = SelectionRange::collapsed(TextPosition::new(0, 3));
            let mut selection = Some(range);
            let mut ctx = CommandContext::new(&mut doc, &mut selection);
            let (result, snapshot) = if count == 1 {
                let mut command = InsertParagraphBreakCommand::new(range);
                (command.apply(&mut ctx), command.previous_snapshot.is_some())
            } else {
                let mut command = InsertParagraphBreaksCommand::new(range, count);
                (command.apply(&mut ctx), command.previous_snapshot.is_some())
            };
            assert!(result.is_err(), "{count}: no raw XML to mark");
            assert!(!snapshot, "{count}");
            assert_eq!(doc.paragraph_count(), 1, "{count}");
            assert_eq!(
                paragraph_text(doc.paragraph(0).expect("paragraph")),
                "abcdef"
            );
        }
    }

    #[test]
    fn undo_join_then_undo_split_preserves_exported_table_paragraphs() {
        use crate::commands::delete_text::{DeleteDirection, DeleteTextCommand};
        use crate::commands::insert_text::InsertTextCommand;

        for (fixture, label) in [
            ("table-complex-nested-merges.docx", "DEEP_2_1"),
            ("table-complex-pagination.docx", "TALL_0_30"),
        ] {
            for replace in [false, true] {
                let data = std::fs::read(fixture_path(fixture)).expect("read fixture");
                let mut doc = executor::block_on(WordDocument::load(&data, &Options::default()))
                    .expect("load fixture");
                let texts = |doc: &WordDocument| {
                    (0..doc.paragraph_count())
                        .map(|p| paragraph_text(doc.paragraph(p).unwrap()))
                        .collect::<Vec<_>>()
                };
                let original = texts(&doc);
                let p = original
                    .iter()
                    .position(|text| text.starts_with(label))
                    .unwrap();
                let range = SelectionRange::collapsed(TextPosition::new(p, 5));
                let mut selection = Some(range);
                let mut history = CommandExecutor::new();
                history
                    .execute(
                        Box::new(InsertParagraphBreakCommand::new(range)),
                        &mut CommandContext::new(&mut doc, &mut selection),
                    )
                    .expect("split");
                let tail_id = doc.paragraph(p + 1).unwrap().node_id;
                let join: Box<dyn Command> = if replace {
                    Box::new(InsertTextCommand::new(
                        SelectionRange::new(TextPosition::new(p, 5), TextPosition::new(p + 1, 0)),
                        "replacement".into(),
                        None,
                    ))
                } else {
                    Box::new(DeleteTextCommand::new(
                        SelectionRange::collapsed(TextPosition::new(p + 1, 0)),
                        DeleteDirection::Backward,
                    ))
                };
                history
                    .execute(join, &mut CommandContext::new(&mut doc, &mut selection))
                    .expect("join");
                history
                    .undo(&mut CommandContext::new(&mut doc, &mut selection))
                    .expect("undo join");
                assert_eq!(
                    doc.paragraph(p + 1).unwrap().node_id,
                    tail_id,
                    "undo must bind the restored model paragraph to its restored XML node"
                );
                history
                    .undo(&mut CommandContext::new(&mut doc, &mut selection))
                    .expect("undo split");
                assert_eq!(texts(&doc), original);
                let exported = doc.export_docx().expect("export");
                let reloaded =
                    executor::block_on(WordDocument::load(&exported, &Options::default()))
                        .expect("reload");
                assert_eq!(
                    texts(&reloaded),
                    original,
                    "{fixture}, replacement={replace}"
                );
            }
        }
    }

    #[test]
    fn tracked_paragraph_splits_create_rejectable_marks_and_preserve_old_mark() {
        for multiple in [false, true] {
            let data = std::fs::read(fixture_path("numbering-with-review.docx"))
                .expect("read review fixture");
            let mut word_doc = executor::block_on(WordDocument::load(&data, &Options::default()))
                .expect("load review fixture");
            word_doc.set_revision_session(Some(crate::word_document::RevisionSession {
                author: Some("reviewer".into()),
                date: Some("2026-09-25T00:00:00Z".into()),
                date_utc: None,
            }));
            let original_count = word_doc.paragraph_count();
            let original_xml = document_xml(&word_doc);
            let range = SelectionRange::collapsed(TextPosition::new(1, 2));
            let mut selection = Some(range);
            let mut executor = CommandExecutor::new();
            let command: Box<dyn Command> = if multiple {
                Box::new(InsertParagraphBreaksCommand::new(range, 2))
            } else {
                Box::new(InsertParagraphBreakCommand::new(range))
            };
            executor
                .execute(
                    command,
                    &mut CommandContext::new(&mut word_doc, &mut selection),
                )
                .expect("tracked paragraph split");
            let inserted = if multiple { 2 } else { 1 };
            assert_eq!(word_doc.paragraph_count(), original_count + inserted);
            let exported = word_doc.export_docx().expect("export");
            let reloaded = executor::block_on(WordDocument::load(&exported, &Options::default()))
                .expect("reload");
            let mark_ids = |index| {
                let raw = reloaded.raw_document.as_ref().expect("raw XML");
                let paragraph_id = reloaded
                    .paragraph(index)
                    .expect("paragraph")
                    .node_id
                    .expect("id");
                let paragraph = raw.element(paragraph_id).expect("XML paragraph");
                paragraph
                    .children
                    .iter()
                    .filter_map(|child| match child {
                        crate::docx_xml::XmlNode::Element(element) if element.name == "w:pPr" => {
                            Some(element)
                        }
                        _ => None,
                    })
                    .flat_map(|p_pr| p_pr.children.iter())
                    .filter_map(|child| match child {
                        crate::docx_xml::XmlNode::Element(element) if element.name == "w:rPr" => {
                            Some(element)
                        }
                        _ => None,
                    })
                    .flat_map(|r_pr| r_pr.children.iter())
                    .filter_map(|child| match child {
                        crate::docx_xml::XmlNode::Element(element) if element.name == "w:ins" => {
                            element
                                .attributes
                                .iter()
                                .find(|attr| attr.name == "w:id")
                                .map(|attr| attr.value.clone())
                        }
                        _ => None,
                    })
                    .collect::<Vec<_>>()
            };
            let new_marks = (1..1 + inserted).flat_map(mark_ids).collect::<Vec<_>>();
            assert_eq!(new_marks.len(), inserted);
            assert!(new_marks.iter().all(|id| id != "2"));
            assert_eq!(mark_ids(1 + inserted), vec!["2"]);
            let xml = document_xml(&reloaded);
            assert!(xml.contains("w:author=\"reviewer\""));
            assert!(xml.contains("w:date=\"2026-09-25T00:00:00Z\""));
            let mut decision_doc =
                executor::block_on(WordDocument::load(&exported, &Options::default()))
                    .expect("load decision copy");
            assert_eq!(
                decision_doc.reject_revisions(None, None, None, Some(&new_marks[0])),
                Ok(1)
            );
            assert_eq!(
                decision_doc.paragraph_count(),
                original_count + inserted - 1
            );
            assert!(document_xml(&decision_doc).contains("w:id=\"2\""));

            let mut accepted_doc =
                executor::block_on(WordDocument::load(&exported, &Options::default()))
                    .expect("load acceptance copy");
            assert_eq!(
                accepted_doc.accept_revisions(None, None, None, Some(&new_marks[0])),
                Ok(1)
            );
            assert_eq!(accepted_doc.paragraph_count(), original_count + inserted);
            assert!(document_xml(&accepted_doc).contains("w:id=\"2\""));

            executor
                .undo(&mut CommandContext::new(&mut word_doc, &mut selection))
                .expect("undo");
            assert_eq!(word_doc.paragraph_count(), original_count);
            assert_eq!(document_xml(&word_doc), original_xml);
            assert_eq!(selection, Some(range));
        }
    }

    #[test]
    fn tracked_split_without_raw_xml_rolls_back_before_entering_history() {
        let mut word_doc = sample_document("HelloWorld");
        word_doc.set_revision_session(Some(crate::word_document::RevisionSession {
            author: Some("reviewer".into()),
            date: None,
            date_utc: None,
        }));
        let range = SelectionRange::collapsed(TextPosition::new(0, 5));
        let mut selection = Some(range);
        let mut executor = CommandExecutor::new();
        let error = executor
            .execute(
                Box::new(InsertParagraphBreakCommand::new(range)),
                &mut CommandContext::new(&mut word_doc, &mut selection),
            )
            .expect_err("tracked split needs a raw XML surface");
        assert!(error.to_string().contains("raw XML"));
        assert_eq!(word_doc.paragraph_count(), 1);
        assert_eq!(
            paragraph_text(word_doc.paragraph(0).expect("paragraph")),
            "HelloWorld"
        );
        assert_eq!(selection, Some(range));
        assert!(!executor.can_undo());
    }

    fn document_xml(doc: &WordDocument) -> String {
        use std::io::Read;
        let exported = doc.export_docx().expect("export");
        let mut archive = zip::ZipArchive::new(std::io::Cursor::new(exported)).expect("zip");
        let mut xml = String::new();
        archive
            .by_name("word/document.xml")
            .expect("document XML")
            .read_to_string(&mut xml)
            .expect("read XML");
        xml
    }

    fn build_docx_with_body(body_xml: &str) -> Vec<u8> {
        use std::io::Write;
        use zip::write::SimpleFileOptions;

        let document_xml = format!(
            r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>{body_xml}</w:body></w:document>"#
        );
        let mut cursor = std::io::Cursor::new(Vec::new());
        {
            let mut zip = zip::ZipWriter::new(&mut cursor);
            let options = SimpleFileOptions::default();
            for (path, content) in [
                (
                    "[Content_Types].xml",
                    r#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="xml" ContentType="application/xml"/><Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/></Types>"#,
                ),
                (
                    "_rels/.rels",
                    r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/></Relationships>"#,
                ),
                ("word/document.xml", document_xml.as_str()),
            ] {
                zip.start_file(path, options).expect("start entry");
                zip.write_all(content.as_bytes()).expect("write entry");
            }
            zip.finish().expect("finish package");
        }
        cursor.into_inner()
    }

    #[test]
    fn canonical_terminal_text_split_preserves_xml_bindings_and_formatting() {
        let head = concat!(
            r#"<w:p w:rsidR="00000011"><w:pPr><w:spacing w:after="120"/></w:pPr>"#,
            r#"<w:r><w:rPr><w:b/><w:sz w:val="30"/></w:rPr><w:t>末尾 End</w:t></w:r></w:p>"#,
        );
        let tail = concat!(
            r#"<w:p w:rsidR="00000011"><w:pPr><w:spacing w:after="120"/></w:pPr>"#,
            r#"<w:r><w:rPr><w:b/><w:sz w:val="30"/></w:rPr></w:r></w:p>"#,
        );
        let data = build_docx_with_body(&format!(
            r#"<w:p><w:r><w:t>Prefix</w:t></w:r></w:p>{head}<w:sectPr/>"#
        ));
        let bindings = |doc: &WordDocument| {
            let paragraph = doc.paragraph(1).unwrap();
            let run = &paragraph.runs[0];
            let raw = doc.raw_document.as_ref().unwrap();
            let paragraph = paragraph.node_id.unwrap();
            let run_id = run.node_id.unwrap();
            let text = run.text_node_id.unwrap();
            assert_eq!(raw.parent_id(text), Some(run_id));
            assert_eq!(raw.parent_id(run_id), Some(paragraph));
            (paragraph, run_id, text)
        };
        for batch in [false, true] {
            let mut doc =
                executor::block_on(WordDocument::load(&data, &Options::default())).unwrap();
            let original_xml = document_xml(&doc);
            assert!(original_xml.contains(head));
            let original_bindings = bindings(&doc);
            doc.raw_document.as_mut().unwrap().track_changes();
            let start = SelectionRange::collapsed(TextPosition::new(1, "末尾 End".len()));
            let end = SelectionRange::collapsed(TextPosition::new(2, 0));
            let mut selection = Some(start);
            let command: Box<dyn Command> = if batch {
                Box::new(InsertParagraphBreaksCommand::new(start, 1))
            } else {
                Box::new(InsertParagraphBreakCommand::new(start))
            };
            let mut history = CommandExecutor::new();
            history
                .execute(command, &mut CommandContext::new(&mut doc, &mut selection))
                .unwrap();
            assert!(!doc
                .raw_document
                .as_ref()
                .unwrap()
                .changed_elements()
                .unwrap()
                .contains(&original_bindings.0));
            let split_xml = original_xml.replacen(head, &format!("{head}{tail}"), 1);
            assert_eq!(document_xml(&doc), split_xml);
            assert_eq!(bindings(&doc), original_bindings);
            assert_eq!(selection, Some(end));

            let reopened = executor::block_on(WordDocument::load(
                &doc.export_docx().unwrap(),
                &Options::default(),
            ))
            .unwrap();
            let carrier = &reopened.paragraph(2).unwrap().runs[0];
            assert!(carrier.text.is_empty());
            let properties = carrier.properties.as_ref().unwrap();
            assert_eq!(properties.bold, Some(true));
            assert_eq!(properties.font_size, Some(15.0));

            assert!(history
                .undo(&mut CommandContext::new(&mut doc, &mut selection))
                .unwrap());
            assert_eq!(document_xml(&doc), original_xml);
            assert_eq!(bindings(&doc), original_bindings);
            assert_eq!(selection, Some(start));
            assert!(history
                .redo(&mut CommandContext::new(&mut doc, &mut selection))
                .unwrap());
            assert_eq!(document_xml(&doc), split_xml);
            assert_eq!(bindings(&doc), original_bindings);
            assert_eq!(selection, Some(end));
        }
    }

    #[test]
    fn consecutive_breaks_preserve_the_terminal_empty_paragraph_xml() {
        let text = "末尾";
        let head =
            r#"<w:p><w:pPr><w:spacing w:after="120"/></w:pPr><w:r><w:t>末尾</w:t></w:r></w:p>"#;
        let blank = r#"<w:p><w:pPr><w:spacing w:after="120"/></w:pPr></w:p>"#;
        let data = build_docx_with_body(&format!("{head}<w:sectPr/>"));
        let mut doc = executor::block_on(WordDocument::load(&data, &Options::default())).unwrap();
        let original_xml = document_xml(&doc);
        assert!(original_xml.contains(head));
        let start = SelectionRange::collapsed(TextPosition::new(0, text.len()));
        let first = SelectionRange::collapsed(TextPosition::new(1, 0));
        let second = SelectionRange::collapsed(TextPosition::new(2, 0));
        let mut selection = Some(start);
        let mut history = CommandExecutor::new();

        for (before, after, blank_count) in [(start, first, 1), (first, second, 2)] {
            let old_head = doc
                .paragraph(before.focus.paragraph)
                .unwrap()
                .node_id
                .unwrap();
            doc.raw_document.as_mut().unwrap().track_changes();
            history
                .execute(
                    Box::new(InsertParagraphBreaksCommand::new(before, 1)),
                    &mut CommandContext::new(&mut doc, &mut selection),
                )
                .unwrap();
            assert!(!doc
                .raw_document
                .as_ref()
                .unwrap()
                .changed_elements()
                .unwrap()
                .contains(&old_head));
            assert_eq!(selection, Some(after));
            assert!(doc.paragraph(blank_count).unwrap().runs.is_empty());
            assert_eq!(
                document_xml(&doc),
                original_xml.replacen(head, &format!("{head}{}", blank.repeat(blank_count)), 1),
            );
        }

        assert!(history
            .undo(&mut CommandContext::new(&mut doc, &mut selection))
            .unwrap());
        assert_eq!(selection, Some(first));
        assert_eq!(
            document_xml(&doc),
            original_xml.replacen(head, &format!("{head}{blank}"), 1),
        );
        assert!(history
            .redo(&mut CommandContext::new(&mut doc, &mut selection))
            .unwrap());
        assert_eq!(selection, Some(second));
        assert_eq!(
            document_xml(&doc),
            original_xml.replacen(head, &format!("{head}{blank}{blank}"), 1),
        );
    }

    /// Enter before a complex field moves the whole field into the new
    /// paragraph with its `fldChar` runs. Its result run used to be rebuilt
    /// from the model instead, which dropped the `end`: the field stayed open
    /// on reload and swallowed the text of the paragraphs after it.
    #[test]
    fn a_break_before_a_complex_field_keeps_the_field_closed() {
        for (code, result) in [
            ("AUTONUMOUT", ""),
            ("AUTONUMOUT", "<w:r><w:t>78</w:t></w:r>"),
            ("MERGEFIELD name", "<w:r><w:t>78</w:t></w:r>"),
        ] {
            let data = build_docx_with_body(&format!(
                r#"<w:p><w:r><w:t>mmmm</w:t></w:r><w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText xml:space="preserve"> {code} </w:instrText></w:r><w:r><w:fldChar w:fldCharType="separate"/></w:r>{result}<w:r><w:fldChar w:fldCharType="end"/></w:r></w:p><w:p><w:r><w:t>次</w:t></w:r></w:p>"#
            ));
            // Before the paragraph's text, inside it, at the field, inside
            // an editable result (the field then spans both paragraphs, as
            // Word writes it) and after the field.
            for offset in [0, "mm".len(), "mmmm".len(), "mmmm7".len(), "mmmm78".len()] {
                let mut doc = executor::block_on(WordDocument::load(&data, &Options::default()))
                    .expect("load");
                eprintln!(
                    "DBG {result:?} {offset} {:?}",
                    doc.paragraph(0)
                        .unwrap()
                        .runs
                        .iter()
                        .map(|r| (r.text.clone(), r.node_id, r.field.is_some()))
                        .collect::<Vec<_>>()
                );
                let range = SelectionRange::collapsed(
                    doc.model_to_rendered_text_position(TextPosition::new(0, offset)),
                );
                let mut selection = Some(range);
                let mut executor = CommandExecutor::new();
                let mut ctx = CommandContext::new(&mut doc, &mut selection);
                executor
                    .execute(Box::new(InsertParagraphBreakCommand::new(range)), &mut ctx)
                    .expect("break");

                let xml = document_xml(&doc);
                let kinds: Vec<&str> = xml
                    .match_indices("w:fldCharType=\"")
                    .map(|(at, found)| {
                        let rest = &xml[at + found.len()..];
                        &rest[..rest.find('"').expect("closing quote")]
                    })
                    .collect();
                assert_eq!(
                    kinds,
                    ["begin", "separate", "end"],
                    "{code} {result:?} at {offset}: {xml}"
                );
                let reloaded = executor::block_on(WordDocument::load(
                    &doc.export_docx().expect("export"),
                    &Options::default(),
                ))
                .expect("reload");
                assert_eq!(
                    reloaded.paragraph_count(),
                    3,
                    "{code} {result:?} at {offset}"
                );
                assert_eq!(
                    paragraph_text(reloaded.paragraph(2).expect("last paragraph")),
                    "次",
                    "{code} {result:?} at {offset}: the paragraph after the field keeps its text"
                );
            }
        }
    }

    /// Undo merges each split-off paragraph back into the one before it,
    /// which is the next body paragraph: a text box the first half hosts, or
    /// a footnote it references, is listed in between. Undo merged with that
    /// paragraph instead, failed, and left the model split while the file
    /// went back to one paragraph.
    #[test]
    fn undoing_a_break_after_a_text_box_or_footnote_rejoins_the_paragraph() {
        for (fixture, offset) in [
            ("textbox.docx", "Hello".len()),
            ("footnote.docx", "Hello".len()),
        ] {
            for count in [1, 3] {
                let data = std::fs::read(fixture_path(fixture)).expect("read fixture");
                let mut doc = executor::block_on(WordDocument::load(&data, &Options::default()))
                    .expect("load");
                let paragraphs = |doc: &WordDocument| {
                    (0..doc.paragraph_count())
                        .map(|index| format!("{:?}", doc.paragraph(index).map(|p| &p.runs)))
                        .collect::<Vec<_>>()
                };
                let original = paragraphs(&doc);
                let original_xml = document_xml(&doc);
                let range = SelectionRange::collapsed(
                    doc.model_to_rendered_text_position(TextPosition::new(0, offset)),
                );
                let command: Box<dyn Command> = if count == 1 {
                    Box::new(InsertParagraphBreakCommand::new(range))
                } else {
                    Box::new(InsertParagraphBreaksCommand::new(range, count))
                };
                let mut selection = Some(range);
                let mut executor = CommandExecutor::new();
                let mut ctx = CommandContext::new(&mut doc, &mut selection);
                executor.execute(command, &mut ctx).expect("break");
                assert!(executor.undo(&mut ctx).expect("undo"), "{fixture}/{count}");
                assert_eq!(paragraphs(&doc).len(), original.len(), "{fixture}/{count}");
                assert_eq!(document_xml(&doc), original_xml, "{fixture}/{count}");
                let reloaded = executor::block_on(WordDocument::load(
                    &doc.export_docx().expect("export"),
                    &Options::default(),
                ))
                .expect("reload");
                assert_eq!(
                    reloaded.paragraph_count(),
                    doc.paragraph_count(),
                    "{fixture}/{count}"
                );
            }
        }
    }

    /// Undoing Enter in an ordinary paragraph lists no paragraph of the
    /// document again, and the list it keeps is the one a rebuild makes. A
    /// paragraph with a text box or a footnote is listed anew.
    #[test]
    fn undoing_a_break_keeps_the_paragraph_list_a_rebuild_makes() {
        let listed = |doc: &WordDocument| {
            (0..doc.paragraph_count())
                .map(|index| {
                    format!(
                        "{:?} {:?}",
                        doc.story_position_for_surface(index),
                        doc.paragraph(index)
                    )
                })
                .collect::<Vec<_>>()
        };
        let plain = build_docx_with_body(
            r#"<w:p><w:r><w:t>前</w:t></w:r></w:p><w:p><w:r><w:t>秘密保持</w:t></w:r></w:p><w:tbl><w:tblPr/><w:tblGrid><w:gridCol w:w="2000"/></w:tblGrid><w:tr><w:tc><w:p><w:r><w:t>表</w:t></w:r></w:p></w:tc></w:tr></w:tbl><w:p><w:r><w:t>後</w:t></w:r></w:p>"#,
        );
        let fixture = |name| std::fs::read(fixture_path(name)).expect("read fixture");
        for (name, data, paragraph, rebuilds_nothing) in [
            ("plain", plain, 1, true),
            ("text box", fixture("textbox.docx"), 0, false),
            ("footnote", fixture("footnote.docx"), 0, false),
        ] {
            for (count, offset) in [(1, 0), (1, 3), (3, 3)] {
                let mut doc = executor::block_on(WordDocument::load(&data, &Options::default()))
                    .expect("load");
                let original = listed(&doc);
                let metrics = doc.document_text_metrics();
                let range = SelectionRange::collapsed(
                    doc.model_to_rendered_text_position(TextPosition::new(paragraph, offset)),
                );
                let command: Box<dyn Command> = if count == 1 {
                    Box::new(InsertParagraphBreakCommand::new(range))
                } else {
                    Box::new(InsertParagraphBreaksCommand::new(range, count))
                };
                let mut selection = Some(range);
                let mut executor = CommandExecutor::new();
                executor
                    .execute(command, &mut CommandContext::new(&mut doc, &mut selection))
                    .expect("break");
                doc.document_text_metrics();

                let rebuilds = || crate::word_document::SURFACE_REBUILDS.with(|count| count.get());
                let before = rebuilds();
                assert!(executor
                    .undo(&mut CommandContext::new(&mut doc, &mut selection))
                    .expect("undo"));
                if rebuilds_nothing {
                    assert_eq!(rebuilds(), before, "{name}/{count}/{offset}");
                }
                assert_eq!(
                    doc.document_text_metrics(),
                    metrics,
                    "{name}/{count}/{offset}"
                );
                let kept = listed(&doc);
                assert_eq!(kept, original, "{name}/{count}/{offset}");
                doc.rebuild_paragraph_surfaces();
                assert_eq!(kept, listed(&doc), "{name}/{count}/{offset}");
            }
        }
    }

    /// Undoing Enter gives the paragraph back exactly: its markup, with the
    /// comment and bookmark markers in their places and no formatting run
    /// left in an emptied first half, and its model.
    ///
    /// Undo used to merge the halves and rebuild the paragraph from its runs.
    /// Enter at the start of a commented paragraph moves the comment's range
    /// markers into the new paragraph, and the merge dropped them: the
    /// comment lost its anchor, and undoing the comment itself then failed on
    /// markup it no longer matched.
    #[test]
    fn undoing_paragraph_breaks_restores_the_paragraph_exactly() {
        let data = build_docx_with_body(
            r#"<w:p><w:pPr/><w:commentRangeStart w:id="1"/><w:bookmarkStart w:id="0" w:name="_GoBack"/><w:bookmarkEnd w:id="0"/><w:r><w:rPr><w:b/></w:rPr><w:t>秘密保持</w:t></w:r><w:bookmarkStart w:id="2" w:name="term"/><w:r><w:t>契約書</w:t></w:r><w:bookmarkEnd w:id="2"/><w:r><w:t>は営業上</w:t></w:r><w:commentRangeEnd w:id="1"/><w:r><w:commentReference w:id="1"/></w:r></w:p><w:p><w:r><w:t>次</w:t></w:r></w:p>"#,
        );
        for offset in [
            0,
            "秘密".len(),
            "秘密保持".len(),
            "秘密保持契約書は営業上".len(),
        ] {
            for count in [1, 3] {
                let mut doc = executor::block_on(WordDocument::load(&data, &Options::default()))
                    .expect("load");
                let original = document_xml(&doc);
                let original_paragraph = format!("{:?}", doc.paragraph(0));
                let paragraphs = doc.paragraph_count();
                let range = SelectionRange::collapsed(
                    doc.model_to_rendered_text_position(TextPosition::new(0, offset)),
                );
                let command: Box<dyn Command> = if count == 1 {
                    Box::new(InsertParagraphBreakCommand::new(range))
                } else {
                    Box::new(InsertParagraphBreaksCommand::new(range, count))
                };
                let mut selection = Some(range);
                let mut executor = CommandExecutor::new();
                let mut ctx = CommandContext::new(&mut doc, &mut selection);
                executor.execute(command, &mut ctx).expect("break");
                assert!(executor.undo(&mut ctx).expect("undo"), "{offset}/{count}");

                assert_eq!(doc.paragraph_count(), paragraphs, "{offset}/{count}");
                assert_eq!(
                    format!("{:?}", doc.paragraph(0)),
                    original_paragraph,
                    "{offset}/{count}: the paragraph model comes back"
                );
                assert_eq!(
                    document_xml(&doc),
                    original,
                    "{offset}/{count}: the markup comes back"
                );
            }
        }
    }

    /// Every range marker of `xml`, by element name and `w:id`.
    fn range_markers(xml: &str) -> Vec<(String, String)> {
        let mut markers = range_markers_in_order(xml);
        markers.sort();
        markers
    }

    /// The range markers of `xml` in document order, after checking that no
    /// range's end comes before its start.
    fn range_markers_in_order(xml: &str) -> Vec<(String, String)> {
        let markers: Vec<(String, String)> = xml
            .split("<w:")
            .skip(1)
            .filter_map(|tag| {
                let tag = &tag[..tag.find('>')?];
                let name = &tag[..tag.find([' ', '/']).unwrap_or(tag.len())];
                let kind = name.strip_suffix("Start").or(name.strip_suffix("End"))?;
                if !["bookmark", "commentRange", "perm"].contains(&kind) {
                    return None;
                }
                let id = tag.split("w:id=\"").nth(1)?.split('"').next()?;
                Some((name.to_string(), id.to_string()))
            })
            .collect();
        for (index, (name, id)) in markers.iter().enumerate() {
            if let Some(kind) = name.strip_suffix("End") {
                let start = format!("{kind}Start");
                assert!(
                    !markers[index..]
                        .iter()
                        .any(|(name, start_id)| *name == start && start_id == id),
                    "{name} {id} comes before its start in {xml}"
                );
            }
        }
        markers
    }

    /// A footnote paragraph splits through the same marker rules as a body
    /// paragraph: no range marker is written on both sides of the break, and
    /// the ones outside a hyperlink all survive. (A note paragraph is
    /// rebuilt from the model, which drops markers inside a hyperlink: a
    /// known gap, not checked here.)
    #[test]
    fn a_break_in_a_footnote_keeps_every_range_marker_exactly_once() {
        use std::io::{Read, Write};
        let footnotes = r#"<w:footnotes xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:footnote w:id="1"><w:p><w:r><w:footnoteRef/></w:r><w:r><w:t>ab</w:t></w:r><w:bookmarkStart w:id="6" w:name="outer"/><w:hyperlink w:anchor="top"><w:bookmarkStart w:id="4" w:name="inner"/><w:r><w:t>one</w:t></w:r><w:bookmarkStart w:id="5" w:name="two"/><w:r><w:t>two</w:t></w:r><w:bookmarkEnd w:id="4"/><w:bookmarkEnd w:id="5"/></w:hyperlink><w:bookmarkEnd w:id="6"/><w:r><w:t>yz</w:t></w:r></w:p></w:footnote></w:footnotes>"#;
        let mut cursor = std::io::Cursor::new(Vec::new());
        {
            let mut zip = zip::ZipWriter::new(&mut cursor);
            let options = zip::write::SimpleFileOptions::default();
            for (path, content) in [
                (
                    "[Content_Types].xml",
                    r#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/><Override PartName="/word/footnotes.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.footnotes+xml"/></Types>"#,
                ),
                (
                    "_rels/.rels",
                    r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/></Relationships>"#,
                ),
                (
                    "word/_rels/document.xml.rels",
                    r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/footnotes" Target="footnotes.xml"/></Relationships>"#,
                ),
                (
                    "word/document.xml",
                    r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body><w:p><w:r><w:t>Body</w:t></w:r><w:r><w:footnoteReference w:id="1"/></w:r></w:p></w:body></w:document>"#,
                ),
                ("word/footnotes.xml", footnotes),
            ] {
                zip.start_file(path, options).expect("start entry");
                zip.write_all(content.as_bytes()).expect("write entry");
            }
            zip.finish().expect("finish package");
        }
        let data = cursor.into_inner();
        let footnotes_xml = |doc: &WordDocument| {
            let exported = doc.export_docx().expect("export");
            let mut archive = zip::ZipArchive::new(std::io::Cursor::new(exported)).expect("zip");
            let mut xml = String::new();
            archive
                .by_name("word/footnotes.xml")
                .expect("footnotes XML")
                .read_to_string(&mut xml)
                .expect("read XML");
            xml
        };
        let original =
            executor::block_on(WordDocument::load(&data, &Options::default())).expect("load");
        let outer = [
            ("bookmarkEnd".to_string(), "6".to_string()),
            ("bookmarkStart".to_string(), "6".to_string()),
        ];
        assert_eq!(range_markers(&footnotes_xml(&original)).len(), 6);
        let surface = original
            .surface_index_for_story("footnote", 0, None, Some("1"))
            .expect("footnote paragraph");
        let text = paragraph_text(original.paragraph(surface).expect("paragraph"));
        let start = text.find("ab").expect("footnote text");
        for offset in (start..=text.len()).filter(|&offset| text.is_char_boundary(offset)) {
            let mut doc =
                executor::block_on(WordDocument::load(&data, &Options::default())).expect("load");
            let range = SelectionRange::collapsed(
                doc.model_to_rendered_text_position(TextPosition::new(surface, offset)),
            );
            let mut selection = Some(range);
            let mut executor = CommandExecutor::new();
            let mut ctx = CommandContext::new(&mut doc, &mut selection);
            executor
                .execute(Box::new(InsertParagraphBreakCommand::new(range)), &mut ctx)
                .expect("break");
            let xml = footnotes_xml(&doc);
            let mut markers = range_markers(&xml);
            let count = markers.len();
            markers.dedup();
            assert_eq!(markers.len(), count, "{offset}: a marker twice in {xml}");
            for marker in &outer {
                assert!(
                    markers.contains(marker),
                    "{offset}: {marker:?} lost in {xml}"
                );
            }
        }
    }

    /// Enter anywhere in a paragraph leaves each range marker on exactly one
    /// side of the break, including markers nested in a run container. The
    /// split used to copy a hyperlink whole into both halves, so a comment
    /// range inside it was written twice with the same `w:id`, which Word
    /// rejects (found by the `edit_docx` fuzz target). Splitting the
    /// container instead must not lose the markers that trail its text: the
    /// tail's sync drops a container whose runs moved out of it.
    #[test]
    fn a_break_keeps_every_range_marker_exactly_once() {
        // Markers trailing the container's text, and markers between its
        // runs, as Word writes a comment: range end, then reference.
        let inners = [
            r#"<w:bookmarkStart w:id="4" w:name="inner"/><w:r><w:t>one</w:t></w:r><w:commentRangeStart w:id="2"/><w:r><w:t>two</w:t></w:r><w:bookmarkEnd w:id="4"/><w:commentRangeEnd w:id="2"/>"#,
            r#"<w:r><w:t>one</w:t></w:r><w:commentRangeStart w:id="2"/><w:r><w:t>two</w:t></w:r><w:commentRangeEnd w:id="2"/><w:r><w:commentReference w:id="2"/></w:r><w:bookmarkStart w:id="4" w:name="inner"/><w:r><w:t>six</w:t></w:r><w:bookmarkEnd w:id="4"/><w:r><w:t>ten</w:t></w:r>"#,
        ];
        let mut containers: Vec<String> = inners
            .iter()
            .flat_map(|inner| {
                [
                    format!(r#"<w:hyperlink w:anchor="top">{inner}</w:hyperlink>"#),
                    format!(r#"<w:sdt><w:sdtPr><w:id w:val="9"/></w:sdtPr><w:sdtContent>{inner}</w:sdtContent></w:sdt>"#),
                    format!(r#"<w:smartTag w:uri="urn:x" w:element="place">{inner}</w:smartTag>"#),
                    format!(r#"<w:customXml w:element="place">{inner}</w:customXml>"#),
                    format!(r#"<w:fldSimple w:instr=" HYPERLINK \l &quot;top&quot; ">{inner}</w:fldSimple>"#),
                ]
            })
            .collect();
        // A field whose markers sit in a hyperlink inside it, and a comment
        // in a field's result with text after its reference.
        containers.push(r#"<w:fldSimple w:instr=" REF x \h "><w:hyperlink w:anchor="t"><w:bookmarkStart w:id="3" w:name="x"/><w:r><w:t>result</w:t></w:r><w:bookmarkEnd w:id="3"/></w:hyperlink></w:fldSimple>"#.to_string());
        for instr in [
            r#" HYPERLINK \l &quot;top&quot; "#,
            " QUOTE x ",
            " REF x \\h ",
            " PAGE ",
            " MERGEFIELD name ",
        ] {
            containers.push(format!(r#"<w:fldSimple w:instr="{instr}"><w:r><w:t>res</w:t></w:r><w:commentRangeStart w:id="1"/><w:r><w:t>ult</w:t></w:r><w:commentRangeEnd w:id="1"/><w:r><w:commentReference w:id="1"/></w:r><w:r><w:t>more</w:t></w:r></w:fldSimple>"#));
        }
        // A start that ends its container, at the split after "one".
        containers.push(r#"<w:hyperlink w:anchor="top"><w:r><w:t>one</w:t></w:r><w:bookmarkStart w:id="4" w:name="inner"/></w:hyperlink><w:r><w:t>two</w:t></w:r><w:bookmarkEnd w:id="4"/>"#.to_string());
        let paragraphs = containers.iter().flat_map(|container| {
            [
                format!(
                    r#"<w:p><w:r><w:t>ab</w:t></w:r><w:permStart w:id="7" w:edGrp="everyone"/>{container}<w:permEnd w:id="7"/><w:r><w:t>yz</w:t></w:r></w:p>"#
                ),
                format!(
                    r#"<w:p><w:r><w:t xml:space="preserve">a </w:t></w:r>{container}<w:r><w:t xml:space="preserve"> z</w:t></w:r></w:p>"#
                ),
            ]
        });
        for paragraph in paragraphs {
            let container = &paragraph;
            let data = build_docx_with_body(&paragraph);
            let original =
                executor::block_on(WordDocument::load(&data, &Options::default())).expect("load");
            let markers = range_markers(&document_xml(&original));
            let text = paragraph_text(original.paragraph(0).expect("paragraph"));
            for offset in (0..=text.len()).filter(|&offset| text.is_char_boundary(offset)) {
                let mut doc = executor::block_on(WordDocument::load(&data, &Options::default()))
                    .expect("load");
                let range = SelectionRange::collapsed(
                    doc.model_to_rendered_text_position(TextPosition::new(0, offset)),
                );
                let mut selection = Some(range);
                let mut executor = CommandExecutor::new();
                let mut ctx = CommandContext::new(&mut doc, &mut selection);
                executor
                    .execute(Box::new(InsertParagraphBreakCommand::new(range)), &mut ctx)
                    .expect("break");
                let xml = document_xml(&doc);
                assert_eq!(
                    range_markers(&xml),
                    markers,
                    "{container} at {offset}: {xml}"
                );
                // A simple field the split reaches is rebuilt from the model
                // with its reference inside; its range now spans the field.
                if let Some(reference) = xml
                    .find("<w:commentReference")
                    .filter(|_| !container.contains("<w:fldSimple"))
                {
                    assert!(
                        xml.find("<w:commentRangeEnd")
                            .is_some_and(|end| end < reference),
                        "{container} at {offset}: the range ends before its reference in {xml}"
                    );
                }
                let reloaded = executor::block_on(WordDocument::load(
                    &doc.export_docx().expect("export"),
                    &Options::default(),
                ))
                .expect("reload");
                let reloaded_text: String = (0..reloaded.paragraph_count())
                    .filter_map(|index| reloaded.paragraph(index))
                    .map(paragraph_text)
                    .collect();
                // Known gap: Enter at or before a QUOTE simple field replaces
                // it with its cached result as plain text.
                if !container.contains("QUOTE") {
                    assert_eq!(reloaded_text, text, "{container} at {offset}");
                }
            }
        }
    }

    #[test]
    /// Splitting inside a simple paragraph should move trailing text into a new block.
    fn splits_paragraph_at_caret() {
        let mut word_doc = sample_document("HelloWorld");
        let mut selection = Some(SelectionRange::collapsed(TextPosition::new(
            0,
            "Hello".len(),
        )));
        let mut executor = CommandExecutor::new();

        {
            let mut ctx = CommandContext::new(&mut word_doc, &mut selection);
            executor
                .execute(
                    Box::new(InsertParagraphBreakCommand::new(SelectionRange::collapsed(
                        TextPosition::new(0, "Hello".len()),
                    ))),
                    &mut ctx,
                )
                .unwrap();
        }

        let body = word_doc.document.as_ref().unwrap().body.as_ref().unwrap();
        assert_eq!(body.elements.len(), 2);

        let first = match &body.elements[0] {
            BodyElement::Paragraph(paragraph) => paragraph.as_ref(),
            _ => panic!("expected paragraph"),
        };
        let second = match &body.elements[1] {
            BodyElement::Paragraph(paragraph) => paragraph.as_ref(),
            _ => panic!("expected paragraph"),
        };

        assert_eq!(paragraph_text(first), "Hello");
        assert_eq!(paragraph_text(second), "World");

        let new_selection = selection.unwrap();
        assert_eq!(new_selection.focus.paragraph, 1);
        assert_eq!(new_selection.focus.offset, 0);
    }

    #[test]
    /// Undo must restore the original paragraph and caret position.
    fn undo_restores_original_paragraph() {
        let mut word_doc = sample_document("HelloWorld");
        let mut selection = Some(SelectionRange::collapsed(TextPosition::new(
            0,
            "Hello".len(),
        )));
        let mut executor = CommandExecutor::new();

        {
            let mut ctx = CommandContext::new(&mut word_doc, &mut selection);
            executor
                .execute(
                    Box::new(InsertParagraphBreakCommand::new(SelectionRange::collapsed(
                        TextPosition::new(0, "Hello".len()),
                    ))),
                    &mut ctx,
                )
                .unwrap();
        }

        {
            let mut ctx = CommandContext::new(&mut word_doc, &mut selection);
            assert!(executor.undo(&mut ctx).unwrap());
        }

        let body = word_doc.document.as_ref().unwrap().body.as_ref().unwrap();
        assert_eq!(body.elements.len(), 1);
        let only = match &body.elements[0] {
            BodyElement::Paragraph(paragraph) => paragraph.as_ref(),
            _ => panic!("expected paragraph"),
        };
        assert_eq!(paragraph_text(only), "HelloWorld");
    }

    #[test]
    fn enter_at_the_end_of_a_heading_starts_its_next_style() {
        let data = std::fs::read(fixture_path("toc-direct-outline-levels.docx"))
            .expect("read toc fixture");
        let mut doc =
            executor::block_on(WordDocument::load(&data, &Options::default())).expect("load docx");
        let heading = (0..doc.paragraph_count())
            .find(|index| {
                doc.paragraph(*index)
                    .and_then(|paragraph| paragraph.properties.as_ref())
                    .and_then(|props| props.style.as_deref())
                    == Some("Heading1")
            })
            .expect("a Heading1 paragraph");
        let heading_len: usize = doc
            .paragraph(heading)
            .expect("heading")
            .runs
            .iter()
            .map(|run| run.text.len())
            .sum();
        let style_of = |doc: &WordDocument, index: usize| {
            doc.paragraph(index)
                .and_then(|paragraph| paragraph.properties.as_ref())
                .and_then(|props| props.style.as_deref().map(str::to_string))
        };

        // Enter at the end: the new paragraph takes `w:next` (Normal).
        let mut selection = None;
        let mut executor = CommandExecutor::new();
        {
            let mut ctx = CommandContext::new(&mut doc, &mut selection);
            executor
                .execute(
                    Box::new(InsertParagraphBreakCommand::new(SelectionRange::collapsed(
                        TextPosition::new(heading, heading_len),
                    ))),
                    &mut ctx,
                )
                .expect("split at end");
        }
        assert_eq!(style_of(&doc, heading).as_deref(), Some("Heading1"));
        assert_eq!(style_of(&doc, heading + 1).as_deref(), Some("Normal"));
        let package = {
            use std::io::Read;
            let exported = doc.export_docx().expect("export");
            let mut archive = zip::ZipArchive::new(std::io::Cursor::new(exported)).expect("zip");
            let mut xml = String::new();
            archive
                .by_name("word/document.xml")
                .expect("document.xml")
                .read_to_string(&mut xml)
                .expect("read");
            xml
        };
        let heading_at = package
            .find("w:val=\"Heading1\"")
            .expect("heading style in package");
        let after = &package[heading_at..];
        assert!(
            after.contains("<w:pStyle w:val=\"Normal\""),
            "the new paragraph carries w:pStyle Normal: {}",
            &after[..after.len().min(600)]
        );

        // Undo merges the paragraph back.
        {
            let mut ctx = CommandContext::new(&mut doc, &mut selection);
            executor.undo(&mut ctx).expect("undo");
        }
        assert_eq!(style_of(&doc, heading).as_deref(), Some("Heading1"));

        // The batched command the editor uses for Enter applies the same rule.
        {
            let mut ctx = CommandContext::new(&mut doc, &mut selection);
            executor
                .execute(
                    Box::new(InsertParagraphBreaksCommand::new(
                        SelectionRange::collapsed(TextPosition::new(heading, heading_len)),
                        1,
                    )),
                    &mut ctx,
                )
                .expect("batched split at end");
        }
        assert_eq!(style_of(&doc, heading + 1).as_deref(), Some("Normal"));
        {
            let mut ctx = CommandContext::new(&mut doc, &mut selection);
            executor.undo(&mut ctx).expect("undo batched");
        }

        // Enter inside the heading keeps Heading1 on both halves.
        {
            let mut ctx = CommandContext::new(&mut doc, &mut selection);
            executor
                .execute(
                    Box::new(InsertParagraphBreakCommand::new(SelectionRange::collapsed(
                        TextPosition::new(heading, 3),
                    ))),
                    &mut ctx,
                )
                .expect("split inside");
        }
        assert_eq!(style_of(&doc, heading).as_deref(), Some("Heading1"));
        assert_eq!(style_of(&doc, heading + 1).as_deref(), Some("Heading1"));
    }

    #[test]
    /// Splitting a real document should copy paragraph properties and produce unique paraIds.
    fn splits_loaded_document_and_clones_properties() {
        let data = std::fs::read(fixture_path("hello.docx")).expect("read hello fixture");
        let mut word_doc =
            executor::block_on(WordDocument::load(&data, &Options::default())).expect("load docx");

        let initial_selection = SelectionRange::collapsed(TextPosition::new(0, "Hel".len()));
        let mut selection = Some(initial_selection);
        let mut executor = CommandExecutor::new();

        {
            let mut ctx = CommandContext::new(&mut word_doc, &mut selection);
            executor
                .execute(
                    Box::new(InsertParagraphBreakCommand::new(initial_selection)),
                    &mut ctx,
                )
                .unwrap();
        }

        let body = word_doc.document.as_ref().unwrap().body.as_ref().unwrap();
        assert!(body.elements.len() >= 2);

        let first = body.elements[0].as_paragraph().unwrap();
        let second = body.elements[1].as_paragraph().unwrap();

        assert_eq!(
            first
                .properties
                .as_ref()
                .and_then(|props| props.alignment.clone()),
            second
                .properties
                .as_ref()
                .and_then(|props| props.alignment.clone()),
            "paragraph properties should be cloned"
        );

        let raw = word_doc.raw_document.as_ref().expect("raw xml");
        let first_id = first.node_id.expect("first paragraph id");
        let second_id = second.node_id.expect("second paragraph id");
        let first_xml = raw.element(first_id).expect("first xml paragraph");
        let second_xml = raw.element(second_id).expect("second xml paragraph");

        let first_para_id = first_xml
            .attributes
            .iter()
            .find(|attr| attr.name == "w14:paraId" || attr.name == "w:paraId")
            .map(|attr| attr.value.clone());
        let second_para_id = second_xml
            .attributes
            .iter()
            .find(|attr| attr.name == "w14:paraId" || attr.name == "w:paraId")
            .map(|attr| attr.value.clone());

        if let (Some(first_id), Some(second_id)) = (first_para_id, second_para_id) {
            assert_ne!(first_id, second_id, "paraId must differ");
        }

        let new_selection = selection.unwrap();
        assert_eq!(new_selection.focus.paragraph, 1);
        assert_eq!(new_selection.focus.offset, 0);
    }

    #[test]
    fn split_preserves_floating_image_runs() {
        let data = std::fs::read(fixture_path("image-floating.docx"))
            .expect("read image-floating fixture");
        let mut word_doc =
            executor::block_on(WordDocument::load(&data, &Options::default())).expect("load docx");

        let selection = SelectionRange::collapsed(TextPosition::new(0, "Hello".len()));
        let mut state_selection = Some(selection);
        let mut executor = CommandExecutor::new();

        {
            let mut ctx = CommandContext::new(&mut word_doc, &mut state_selection);
            executor
                .execute(
                    Box::new(InsertParagraphBreakCommand::new(selection)),
                    &mut ctx,
                )
                .expect("command success");
        }

        let second = word_doc.paragraph(1).expect("second paragraph");
        assert!(
            second.runs.iter().any(|run| run.image.is_some()),
            "expected floating image run to remain after split"
        );
    }

    #[test]
    fn split_preserves_math_runs_in_trailing_content() {
        let paragraph = Paragraph {
            runs: vec![
                Run {
                    text: "Hello".to_string(),
                    properties: None,
                    image: None,
                    text_box: None,
                    math: None,
                    field: None,
                    hyperlink: None,
                    node_id: None,
                    text_node_id: None,
                    text_controls: None,
                    revision_node_id: None,
                    comment_reference_ids: Vec::new(),
                    footnote_reference_ids: Vec::new(),
                    endnote_reference_ids: Vec::new(),
                    note_separator: None,
                    has_footnote_ref: false,
                    has_endnote_ref: false,
                    revision: None,
                },
                Run {
                    text: String::new(),
                    properties: None,
                    image: None,
                    text_box: None,
                    math: Some(MathRun {
                        raw_omml: "<m:oMath/>".to_string(),
                        ..MathRun::default()
                    }),
                    field: None,
                    hyperlink: None,
                    node_id: None,
                    text_node_id: None,
                    text_controls: None,
                    revision_node_id: None,
                    comment_reference_ids: Vec::new(),
                    footnote_reference_ids: Vec::new(),
                    endnote_reference_ids: Vec::new(),
                    note_separator: None,
                    has_footnote_ref: false,
                    has_endnote_ref: false,
                    revision: None,
                },
                Run {
                    text: "World".to_string(),
                    properties: None,
                    image: None,
                    text_box: None,
                    math: None,
                    field: None,
                    hyperlink: None,
                    node_id: None,
                    text_node_id: None,
                    text_controls: None,
                    revision_node_id: None,
                    comment_reference_ids: Vec::new(),
                    footnote_reference_ids: Vec::new(),
                    endnote_reference_ids: Vec::new(),
                    note_separator: None,
                    has_footnote_ref: false,
                    has_endnote_ref: false,
                    revision: None,
                },
            ],
            properties: None,
            node_id: None,
            comment_ranges: Vec::new(),
            comment_markers: Vec::new(),
        };

        let mut word_doc = WordDocument::from_document(Document {
            body: Some(Body {
                elements: vec![BodyElement::from_paragraph(paragraph)],
            }),
            ..Document::default()
        });

        let selection = SelectionRange::collapsed(TextPosition::new(0, "Hello".len()));
        let mut state_selection = Some(selection);
        let mut executor = CommandExecutor::new();

        {
            let mut ctx = CommandContext::new(&mut word_doc, &mut state_selection);
            executor
                .execute(
                    Box::new(InsertParagraphBreakCommand::new(selection)),
                    &mut ctx,
                )
                .expect("command success");
        }

        let second = word_doc.paragraph(1).expect("second paragraph");
        assert!(
            second
                .runs
                .iter()
                .any(|run| run.math.as_ref().is_some_and(|m| !m.is_empty())),
            "expected trailing math run to remain after split"
        );
        assert_eq!(paragraph_text(second), "World");
    }

    #[test]
    fn split_preserves_field_runs_in_trailing_content() {
        let paragraph = Paragraph {
            runs: vec![
                Run {
                    text: "Hello".to_string(),
                    properties: None,
                    image: None,
                    text_box: None,
                    math: None,
                    field: None,
                    hyperlink: None,
                    node_id: None,
                    text_node_id: None,
                    text_controls: None,
                    revision_node_id: None,
                    comment_reference_ids: Vec::new(),
                    footnote_reference_ids: Vec::new(),
                    endnote_reference_ids: Vec::new(),
                    note_separator: None,
                    has_footnote_ref: false,
                    has_endnote_ref: false,
                    revision: None,
                },
                Run {
                    text: String::new(),
                    properties: None,
                    image: None,
                    text_box: None,
                    math: None,
                    field: Some(RunField {
                        word_mac_body_result: None,
                        kind: RunFieldKind::PageNumber,
                        cached_text: None,
                        source_field_id: None,
                        resolved_value: None,
                    }),
                    hyperlink: None,
                    node_id: None,
                    text_node_id: None,
                    text_controls: None,
                    revision_node_id: None,
                    comment_reference_ids: Vec::new(),
                    footnote_reference_ids: Vec::new(),
                    endnote_reference_ids: Vec::new(),
                    note_separator: None,
                    has_footnote_ref: false,
                    has_endnote_ref: false,
                    revision: None,
                },
                Run {
                    text: "World".to_string(),
                    properties: None,
                    image: None,
                    text_box: None,
                    math: None,
                    field: None,
                    hyperlink: None,
                    node_id: None,
                    text_node_id: None,
                    text_controls: None,
                    revision_node_id: None,
                    comment_reference_ids: Vec::new(),
                    footnote_reference_ids: Vec::new(),
                    endnote_reference_ids: Vec::new(),
                    note_separator: None,
                    has_footnote_ref: false,
                    has_endnote_ref: false,
                    revision: None,
                },
            ],
            properties: None,
            node_id: None,
            comment_ranges: Vec::new(),
            comment_markers: Vec::new(),
        };

        let mut word_doc = WordDocument::from_document(Document {
            body: Some(Body {
                elements: vec![BodyElement::from_paragraph(paragraph)],
            }),
            ..Document::default()
        });

        let selection = SelectionRange::collapsed(TextPosition::new(0, "Hello".len()));
        let mut state_selection = Some(selection);
        let mut executor = CommandExecutor::new();

        {
            let mut ctx = CommandContext::new(&mut word_doc, &mut state_selection);
            executor
                .execute(
                    Box::new(InsertParagraphBreakCommand::new(selection)),
                    &mut ctx,
                )
                .expect("command success");
        }

        let second = word_doc.paragraph(1).expect("second paragraph");
        assert!(
            second.runs.iter().any(|run| run.field.is_some()),
            "expected trailing field run to remain after split"
        );
        assert_eq!(paragraph_text(second), "World");
    }

    /// The body paragraphs of an exported `word/document.xml`, as written.
    fn body_paragraphs(xml: &str) -> Vec<&str> {
        let body = &xml[xml.find("<w:body>").expect("body")..];
        let mut paragraphs = Vec::new();
        let mut rest = body;
        while let Some(start) = ["<w:p>", "<w:p ", "<w:p/>"]
            .iter()
            .filter_map(|tag| rest.find(tag))
            .min()
        {
            let from = &rest[start..];
            let end = if from.starts_with("<w:p/>") {
                "<w:p/>".len()
            } else {
                from.find("</w:p>").expect("paragraph end") + "</w:p>".len()
            };
            paragraphs.push(&from[..end]);
            rest = &from[end..];
        }
        paragraphs
    }

    fn field_char_kinds(xml: &str) -> Vec<&str> {
        xml.match_indices("w:fldCharType=\"")
            .map(|(at, found)| {
                let rest = &xml[at + found.len()..];
                &rest[..rest.find('"').expect("closing quote")]
            })
            .collect()
    }

    /// `comment.docx`, saved by Word with comments 0 and 1, with `body` in
    /// place of its paragraph.
    fn commented_docx_with_body(body: &str) -> Vec<u8> {
        use std::io::Read;
        let bytes = std::fs::read(fixture_path("comment.docx")).expect("read fixture");
        let mut archive = zip::ZipArchive::new(std::io::Cursor::new(bytes)).expect("zip");
        let mut files = std::collections::HashMap::new();
        for index in 0..archive.len() {
            let mut entry = archive.by_index(index).expect("entry");
            let mut contents = Vec::new();
            entry.read_to_end(&mut contents).expect("read part");
            files.insert(entry.name().expect("entry name").into_owned(), contents);
        }
        let mut xml =
            String::from_utf8(files["word/document.xml"].clone()).expect("UTF-8 document");
        let start = xml.find("<w:body>").expect("body") + "<w:body>".len();
        let end = xml.find("<w:sectPr").expect("section");
        xml.replace_range(start..end, body);
        jade_docx_writer::write_docx(
            &files,
            &std::collections::HashMap::from([("word/document.xml".to_string(), xml.into_bytes())]),
        )
        .expect("build package")
    }

    fn part_xml(package: &[u8], name: &str) -> String {
        use std::io::Read;
        let mut archive = zip::ZipArchive::new(std::io::Cursor::new(package)).expect("zip");
        let mut xml = String::new();
        archive
            .by_name(name)
            .expect("part")
            .read_to_string(&mut xml)
            .expect("read part");
        xml
    }

    /// Presses Enter at model `offset` of the first paragraph, checks that
    /// undo gives back the document as loaded and redo the split, and returns
    /// the document after the split.
    fn enter_with_undo_redo(data: &[u8], offset: usize) -> WordDocument {
        let mut doc =
            executor::block_on(WordDocument::load(data, &Options::default())).expect("load");
        let original = document_xml(&doc);
        let range = SelectionRange::collapsed(
            doc.model_to_rendered_text_position(TextPosition::new(0, offset)),
        );
        let mut selection = Some(range);
        let mut executor = CommandExecutor::new();
        let mut ctx = CommandContext::new(&mut doc, &mut selection);
        executor
            .execute(Box::new(InsertParagraphBreakCommand::new(range)), &mut ctx)
            .expect("break");
        let split = document_xml(ctx.document);
        assert!(executor.undo(&mut ctx).expect("undo"), "at {offset}");
        assert_eq!(document_xml(ctx.document), original, "undo at {offset}");
        assert!(executor.redo(&mut ctx).expect("redo"), "at {offset}");
        assert_eq!(document_xml(ctx.document), split, "redo at {offset}");
        doc
    }

    fn reload(doc: &WordDocument) -> WordDocument {
        executor::block_on(WordDocument::load(
            &doc.export_docx().expect("export"),
            &Options::default(),
        ))
        .expect("reload")
    }

    /// The `w:r` elements of `xml` that hold a field's code: its `fldChar`s
    /// and instruction.
    fn field_code_runs(xml: &str) -> Vec<&str> {
        let mut runs = Vec::new();
        let mut rest = xml;
        while let Some(start) = ["<w:r>", "<w:r "]
            .iter()
            .filter_map(|tag| rest.find(tag))
            .min()
        {
            let from = &rest[start..];
            let end = from
                .find("</w:r>")
                .map_or(from.len(), |end| end + "</w:r>".len());
            let run = &from[..end];
            if run.contains("<w:fldChar") || run.contains("<w:instrText") {
                runs.push(run);
            }
            rest = &from[end..];
        }
        runs
    }

    /// `xml` without its tracked insertions and deletions, as accepting or
    /// rejecting them all would leave a revision's own content out.
    fn without_revisions(xml: &str) -> String {
        let mut out = xml.to_string();
        for tag in ["w:ins", "w:del"] {
            let open = format!("<{tag} ");
            let close = format!("</{tag}>");
            while let Some(start) = out.find(&open) {
                let end = out[start..].find(&close).expect("revision end") + start + close.len();
                out.replace_range(start..end, "");
            }
        }
        out
    }

    /// Enter in a paragraph with a field. A `w:fldSimple` belongs to one
    /// paragraph, so it is never cut in two (ECMA-376 Part 1 §17.16.19
    /// places it in a paragraph's content). Before or after the field it
    /// moves whole with the text it is in; inside an editable result (a
    /// MERGEFIELD's, HYPERLINK's, REF's or PAGEREF's text, where the caret
    /// can go) the field becomes the complex field it stands for, with
    /// `begin` and `separate` in the first paragraph and `end` in the second,
    /// the way Word writes a field whose result holds a paragraph mark (its
    /// TOC in `toc.docx`). A complex REF or PAGEREF is split the same way.
    ///
    /// The field moved to the new paragraph used to be rebuilt from the
    /// model: a QUOTE or MERGEFIELD lost its `w:fldSimple` and was saved as
    /// plain text, a HYPERLINK became a `w:hyperlink` with no target, and a
    /// PAGE or DATE was rewritten marked dirty. Cut inside its result, the
    /// field kept the first half and the second half was plain text, or, for
    /// a REF or PAGEREF, a second, dirty `w:fldSimple` nested in the open
    /// field.
    #[test]
    fn enter_keeps_a_simple_field_whole_in_one_paragraph() {
        let simple = |instruction: &str, result: &str| {
            format!(
                r#"<w:fldSimple w:instr="{instruction}"><w:r><w:rPr><w:b/></w:rPr><w:t>{result}</w:t></w:r></w:fldSimple>"#
            )
        };
        let complex = |instruction: &str, result: &str| {
            format!(
                r#"<w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText xml:space="preserve">{instruction}</w:instrText></w:r><w:r><w:fldChar w:fldCharType="separate"/></w:r><w:r><w:t>{result}</w:t></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r>"#
            )
        };
        // The field, its saved result, and whether the caret can go in it.
        for (field, result, editable) in [
            (
                simple(r#" QUOTE &quot;xyz uvw&quot; "#, "xyz uvw"),
                "xyz uvw",
                false,
            ),
            (simple(" PAGE ", "12"), "12", false),
            (simple(" DATE ", "2026"), "2026", false),
            (simple(" MERGEFIELD name ", "xyuv"), "xyuv", true),
            (
                simple(r#" HYPERLINK &quot;http://x.test/&quot; "#, "xyuv"),
                "xyuv",
                true,
            ),
            (simple(r" REF bm \h ", "xyuv"), "xyuv", true),
            (simple(r" PAGEREF bm \h ", "12"), "12", true),
            (complex(r" REF bm \h ", "xyuv"), "xyuv", true),
            (complex(r" PAGEREF bm \h ", "12"), "12", true),
        ] {
            let is_simple = field.starts_with("<w:fldSimple");
            let data = build_docx_with_body(&format!(
                r#"<w:p><w:r><w:t>ab</w:t></w:r>{field}<w:r><w:t>cd</w:t></w:r></w:p><w:p><w:bookmarkStart w:id="9" w:name="bm"/><w:r><w:t>next</w:t></w:r><w:bookmarkEnd w:id="9"/></w:p>"#
            ));
            let text = if editable {
                format!("ab{result}cd")
            } else {
                "abcd".to_string()
            };
            for offset in 0..=text.len() {
                let doc = enter_with_undo_redo(&data, offset);
                let xml = document_xml(&doc);
                let at = format!("{field} at {offset}: {xml}");
                let cut = editable && offset > 2 && offset < 2 + result.len();
                assert!(!xml.contains("<w:hyperlink"), "{at}");
                assert!(!xml.contains("w:dirty"), "{at}");
                // One field, with one code.
                assert_eq!(
                    xml.matches("w:instr=\"").count() + xml.matches("<w:instrText").count(),
                    1,
                    "{at}"
                );
                let whole_result = format!(">{result}<");
                assert_eq!(
                    xml.matches(whole_result.as_str()).count(),
                    usize::from(!cut),
                    "{at}"
                );
                let paragraphs = body_paragraphs(&xml);
                assert_eq!(paragraphs.len(), 3, "{at}");
                if cut {
                    assert!(!xml.contains("<w:fldSimple"), "{at}");
                    assert_eq!(field_char_kinds(&xml), ["begin", "separate", "end"], "{at}");
                    assert_eq!(
                        field_char_kinds(paragraphs[0]),
                        ["begin", "separate"],
                        "{at}"
                    );
                    assert_eq!(field_char_kinds(paragraphs[1]), ["end"], "{at}");
                    if is_simple {
                        // The code runs take the result's formatting.
                        assert_eq!(paragraphs[0].matches("<w:b/>").count(), 4, "{at}");
                    }
                } else {
                    let holder = if offset <= 2 { 1 } else { 0 };
                    let marker = if is_simple {
                        "<w:fldSimple"
                    } else {
                        "w:fldCharType=\"begin\""
                    };
                    assert_eq!(xml.matches(marker).count(), 1, "{at}");
                    assert!(paragraphs[holder].contains(marker), "{at}");
                }

                let reloaded = reload(&doc);
                assert_eq!(reloaded.paragraph_count(), 3, "{at}");
                assert_eq!(
                    paragraph_text(reloaded.paragraph(0).expect("first"))
                        + &paragraph_text(reloaded.paragraph(1).expect("second")),
                    text,
                    "{at}"
                );
                assert_eq!(
                    paragraph_text(reloaded.paragraph(2).expect("last")),
                    "next",
                    "{at}"
                );
                for index in 0..2 {
                    for run in &reloaded.paragraph(index).expect("half").runs {
                        if !run.text.is_empty() && result.contains(run.text.as_str()) {
                            assert!(run.field.is_some(), "{at}: {:?} left the field", run.text);
                        }
                    }
                }
            }
        }
    }

    /// A REF or PAGEREF (with `\h`) whose result already spans paragraphs
    /// stays one field when it is edited again: Enter in the part after the
    /// break once the file is saved and opened again, Enter in the part
    /// before it, and bold on part of either, with nothing but the field's
    /// own `end` or `begin` (or neither) in the paragraph edited. Bold on
    /// part of a result in one paragraph too.
    ///
    /// Each cut-off piece of the result was written as a new
    /// `<w:fldSimple w:dirty="true">` nested in the open field (after a
    /// reload, the piece no longer named its field's `begin`, and a middle
    /// paragraph had neither `begin` nor `end` to show it was in one).
    #[test]
    fn a_ref_result_spanning_paragraphs_stays_one_field_when_edited_again() {
        fn check(doc: &WordDocument, at: &str) {
            let xml = document_xml(doc);
            assert!(!xml.contains("<w:fldSimple"), "{at}: {xml}");
            assert!(!xml.contains("w:dirty"), "{at}: {xml}");
            assert!(!xml.contains("<w:hyperlink"), "{at}: {xml}");
            assert_eq!(
                xml.matches("w:instr=\"").count() + xml.matches("<w:instrText").count(),
                1,
                "{at}: {xml}"
            );
            assert_eq!(
                field_char_kinds(&xml),
                ["begin", "separate", "end"],
                "{at}: {xml}"
            );
        }
        fn run(doc: &mut WordDocument, command: Box<dyn crate::commands::Command>, at: &str) {
            let mut selection = None;
            let mut ctx = CommandContext::new(doc, &mut selection);
            CommandExecutor::new()
                .execute(command, &mut ctx)
                .unwrap_or_else(|error| panic!("{at}: {error}"));
        }
        fn enter(doc: &mut WordDocument, paragraph: usize, offset: usize, at: &str) {
            let range = SelectionRange::collapsed(TextPosition::new(paragraph, offset));
            run(doc, Box::new(InsertParagraphBreakCommand::new(range)), at);
        }
        fn bold(doc: &mut WordDocument, paragraph: usize, from: usize, to: usize, at: &str) {
            let range = SelectionRange::new(
                TextPosition::new(paragraph, from),
                TextPosition::new(paragraph, to),
            );
            run(
                doc,
                Box::new(crate::commands::apply_bold::ApplyBoldCommand::new(range)),
                at,
            );
        }
        let bookmark = r#"<w:p><w:bookmarkStart w:id="9" w:name="bm"/><w:r><w:t>next</w:t></w:r><w:bookmarkEnd w:id="9"/></w:p>"#;
        for code in [r" REF bm \h ", r" PAGEREF bm \h "] {
            for field in [
                format!(
                    r#"<w:fldSimple w:instr="{code}"><w:r><w:t>xyuv</w:t></w:r></w:fldSimple>"#
                ),
                format!(
                    r#"<w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText xml:space="preserve">{code}</w:instrText></w:r><w:r><w:fldChar w:fldCharType="separate"/></w:r><w:r><w:t>xyuv</w:t></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r>"#
                ),
            ] {
                let data = build_docx_with_body(&format!(
                    r#"<w:p><w:r><w:t>ab</w:t></w:r>{field}<w:r><w:t>cd</w:t></w:r></w:p>{bookmark}"#
                ));
                let load = |bytes: &[u8]| {
                    executor::block_on(WordDocument::load(bytes, &Options::default()))
                        .expect("load")
                };

                // Enter in the result, save, open, Enter in the part after.
                let at = format!("{field}: Enter, reload, Enter after");
                let mut doc = load(&data);
                enter(&mut doc, 0, 3, &at);
                let mut doc = reload(&doc);
                enter(&mut doc, 1, 1, &at);
                check(&doc, &at);
                check(&reload(&doc), &at);

                // The same, with bold on part of the part after instead.
                let at = format!("{field}: Enter, reload, bold after");
                let mut doc = load(&data);
                enter(&mut doc, 0, 3, &at);
                let mut doc = reload(&doc);
                bold(&mut doc, 1, 0, 1, &at);
                check(&doc, &at);

                // Enter in the result, then Enter in the part before it.
                let at = format!("{field}: Enter, Enter before");
                let mut doc = load(&data);
                enter(&mut doc, 0, 4, &at);
                enter(&mut doc, 0, 3, &at);
                check(&doc, &at);
                check(&reload(&doc), &at);
                let xml = document_xml(&doc);
                let paragraphs = body_paragraphs(&xml)
                    .into_iter()
                    .map(field_char_kinds)
                    .collect::<Vec<_>>();
                assert_eq!(
                    paragraphs[..3],
                    [vec!["begin", "separate"], vec![], vec!["end"]],
                    "{at}"
                );

                // Bold on part of the result in one paragraph.
                let at = format!("{field}: bold");
                let mut doc = load(&data);
                bold(&mut doc, 0, 3, 4, &at);
                let xml = document_xml(&doc);
                assert!(!xml.contains("w:dirty"), "{at}: {xml}");
                assert_eq!(
                    xml.matches("w:instr=\"").count() + xml.matches("<w:instrText").count(),
                    1,
                    "{at}: {xml}"
                );
            }
        }
    }

    /// Typing in a paragraph with a field saved with an empty result keeps
    /// the field as written, and never scans the body before the paragraph
    /// for open fields: the field's run has no `w:r` of its own for good, and
    /// treating it as a cut piece of a result made every keystroke read the
    /// whole document before it.
    #[test]
    fn typing_beside_an_empty_result_simple_field_keeps_it_and_scans_nothing() {
        let mut body = String::new();
        for _ in 0..50 {
            body.push_str(r#"<w:p><w:r><w:t>before</w:t></w:r></w:p>"#);
        }
        body.push_str(
            r#"<w:p><w:r><w:t>ab</w:t></w:r><w:fldSimple w:instr=" MERGEFIELD name "/><w:r><w:t>cd</w:t></w:r></w:p>"#,
        );
        let data = build_docx_with_body(&body);
        let mut doc =
            executor::block_on(WordDocument::load(&data, &Options::default())).expect("load");
        let scans = || crate::word_document::FIELDS_OPEN_SCANS.with(|scans| scans.get());
        let before = scans();
        for (count, character) in "xyz".chars().enumerate() {
            let range = SelectionRange::collapsed(TextPosition::new(50, 1 + count));
            let mut selection = Some(range);
            let mut ctx = CommandContext::new(&mut doc, &mut selection);
            CommandExecutor::new()
                .execute(
                    Box::new(crate::commands::insert_text::InsertTextCommand::new(
                        range,
                        character.to_string(),
                        None,
                    )),
                    &mut ctx,
                )
                .expect("type");
        }
        assert_eq!(scans(), before, "typing scanned for open fields");
        let xml = document_xml(&doc);
        assert_eq!(
            xml.matches(r#"<w:fldSimple w:instr=" MERGEFIELD name "/>"#)
                .count(),
            1,
            "{xml}"
        );
        assert!(!xml.contains("w:dirty"), "{xml}");
        assert_eq!(
            paragraph_text(reload(&doc).paragraph(50).expect("paragraph")),
            "axyzbcd"
        );
    }

    /// A simple field made complex for Enter: its code takes no part in the
    /// result's revisions, and the field's attributes and private data go to
    /// its `begin`.
    ///
    /// The code runs copied the first result run's tracked insertion or
    /// deletion, so rejecting (or accepting) the revisions took the field
    /// characters out with it, and a `w:fldData` became a paragraph child,
    /// copied into both paragraphs.
    #[test]
    fn a_simple_field_made_complex_keeps_revisions_and_data_out_of_its_code() {
        let revision = r#"w:author="a" w:date="2026-01-01T00:00:00Z""#;
        for (inserted_first, offsets) in [(true, 3..5), (false, 4..6)] {
            let deleted = format!(
                r#"<w:del w:id="5" {revision}><w:r><w:rPr><w:i/></w:rPr><w:delText>q</w:delText></w:r></w:del>"#
            );
            let inserted = format!(
                r#"<w:ins w:id="6" {revision}><w:r><w:rPr><w:i/><w:rPrChange w:id="7" {revision}><w:rPr/></w:rPrChange></w:rPr><w:t>xy</w:t></w:r></w:ins>"#
            );
            let result = if inserted_first {
                format!("{inserted}{deleted}")
            } else {
                format!("{deleted}{inserted}")
            };
            let data = build_docx_with_body(&format!(
                r#"<w:p><w:r><w:t>ab</w:t></w:r><w:fldSimple w:instr=" HYPERLINK &quot;http://x.test/&quot; ">{result}<w:r><w:t>uv</w:t></w:r></w:fldSimple><w:r><w:t>cd</w:t></w:r></w:p><w:p><w:r><w:t>next</w:t></w:r></w:p>"#
            ));
            for offset in offsets {
                let doc = enter_with_undo_redo(&data, offset);
                let xml = document_xml(&doc);
                let at = format!("at {offset}: {xml}");
                assert_eq!(field_char_kinds(&xml), ["begin", "separate", "end"], "{at}");
                // Accepting or rejecting every revision keeps the field whole.
                let kept = without_revisions(&xml);
                assert_eq!(
                    field_char_kinds(&kept),
                    ["begin", "separate", "end"],
                    "{at}"
                );
                assert_eq!(kept.matches("<w:instrText").count(), 1, "{at}");
                let code = field_code_runs(&xml);
                assert_eq!(code.len(), 4, "{at}");
                for run in code {
                    assert!(run.contains("<w:i/>"), "{run} {at}");
                    assert!(!run.contains("w:rPrChange"), "{run} {at}");
                }
                assert!(!xml.contains("<w:hyperlink"), "{at}");
            }
        }

        // The field's lock, its dirty flag and its private data, with a
        // result in two differently formatted runs, cut once and again.
        let data = build_docx_with_body(
            r#"<w:p><w:r><w:t>ab</w:t></w:r><w:fldSimple w:instr=" MERGEFIELD name " w:fldLock="1" w:dirty="true"><w:fldData xml:space="preserve">AAAA</w:fldData><w:r><w:t>xy</w:t></w:r><w:r><w:rPr><w:b/></w:rPr><w:t>uv</w:t></w:r></w:fldSimple><w:r><w:t>cd</w:t></w:r></w:p><w:p><w:r><w:t>next</w:t></w:r></w:p>"#,
        );
        for offset in 3..6 {
            let mut doc = enter_with_undo_redo(&data, offset);
            let xml = document_xml(&doc);
            let at = format!("at {offset}: {xml}");
            assert!(!xml.contains("<w:fldSimple"), "{at}");
            assert_eq!(xml.matches("<w:fldData").count(), 1, "{at}");
            assert!(
                xml.contains(r#"<w:fldChar w:fldCharType="begin" w:fldLock="true" w:dirty="true"><w:fldData xml:space="preserve">AAAA</w:fldData></w:fldChar>"#),
                "{at}"
            );
            let paragraphs = body_paragraphs(&xml);
            assert_eq!(field_char_kinds(paragraphs[1]), ["end"], "{at}");
            let reloaded = reload(&doc);
            let joined: String = (0..reloaded.paragraph_count())
                .map(|index| paragraph_text(reloaded.paragraph(index).expect("paragraph")))
                .collect();
            assert_eq!(joined, "abxyuvcdnext", "{at}");

            // Enter again inside what is left of the result in the second
            // paragraph: the field now spans three.
            let second = paragraph_text(doc.paragraph(1).expect("second"));
            let left = "abxyuv".len() - offset;
            if left > 1 {
                let range = SelectionRange::collapsed(TextPosition::new(1, 1));
                let mut selection = Some(range);
                let mut ctx = CommandContext::new(&mut doc, &mut selection);
                CommandExecutor::new()
                    .execute(Box::new(InsertParagraphBreakCommand::new(range)), &mut ctx)
                    .expect("second break");
                let xml = document_xml(&doc);
                let paragraphs = body_paragraphs(&xml);
                let at = format!("again at {offset} in {second:?}: {xml}");
                assert_eq!(paragraphs.len(), 4, "{at}");
                assert_eq!(field_char_kinds(&xml), ["begin", "separate", "end"], "{at}");
                assert!(field_char_kinds(paragraphs[1]).is_empty(), "{at}");
                assert_eq!(field_char_kinds(paragraphs[2]), ["end"], "{at}");
                assert!(!xml.contains("<w:fldSimple"), "{at}");
                assert_eq!(xml.matches("<w:fldData").count(), 1, "{at}");
            }
        }
    }

    /// Enter in a HYPERLINK field's result around a comment on part of the
    /// link text, at each place, before the comment's start among them. The
    /// field spans the two paragraphs as Word writes it, `begin` and
    /// `separate` in the first and `end` in the second, and the comment's
    /// start, end and reference stay paired, in order, each once.
    ///
    /// The part of the result cut off with the `end` used to be wrapped in a
    /// `w:hyperlink` of its own with no target, nested in the open field, and
    /// the comment markers moved around it: the reference before the range,
    /// or the range collapsed after the link.
    #[test]
    fn enter_in_a_hyperlink_field_keeps_a_comment_in_it_paired() {
        let body = r#"<w:p><w:r><w:t>ab</w:t></w:r><w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText xml:space="preserve"> HYPERLINK "http://x.test/" </w:instrText></w:r><w:r><w:fldChar w:fldCharType="separate"/></w:r><w:r><w:rPr><w:rStyle w:val="Hyperlink"/></w:rPr><w:t>link</w:t></w:r><w:commentRangeStart w:id="0"/><w:r><w:rPr><w:rStyle w:val="Hyperlink"/></w:rPr><w:t>text</w:t></w:r><w:commentRangeEnd w:id="0"/><w:r><w:commentReference w:id="0"/></w:r><w:r><w:rPr><w:rStyle w:val="Hyperlink"/></w:rPr><w:t>more</w:t></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r><w:r><w:t>cd</w:t></w:r><w:commentRangeStart w:id="1"/><w:r><w:t>ef</w:t></w:r><w:commentRangeEnd w:id="1"/><w:r><w:commentReference w:id="1"/></w:r></w:p><w:p><w:r><w:t>next</w:t></w:r></w:p>"#;
        let data = commented_docx_with_body(body);
        let text = "ablinktextmorecdef";
        // The link's text, "linktextmore": a break inside cuts the field.
        let link = "ab".len() + 1.."ablinktextmore".len();
        for offset in 0..=text.len() {
            let doc = enter_with_undo_redo(&data, offset);
            let exported = doc.export_docx().expect("export");
            let xml = part_xml(&exported, "word/document.xml");
            let at = format!("at {offset}: {xml}");
            assert!(!xml.contains("<w:hyperlink"), "{at}");
            assert_eq!(field_char_kinds(&xml), ["begin", "separate", "end"], "{at}");
            for id in ["0", "1"] {
                let marker = |name: &str| {
                    let tag = format!("<w:{name} w:id=\"{id}\"/>");
                    assert_eq!(xml.matches(&tag).count(), 1, "{tag} {at}");
                    xml.find(&tag).expect("marker")
                };
                let (start, end, reference) = (
                    marker("commentRangeStart"),
                    marker("commentRangeEnd"),
                    marker("commentReference"),
                );
                assert!(start < end && end < reference, "comment {id} {at}");
            }
            let paragraphs = body_paragraphs(&xml);
            assert_eq!(paragraphs.len(), 3, "{at}");
            if link.contains(&offset) {
                // The field opens in the first paragraph and closes in the
                // second.
                assert_eq!(
                    field_char_kinds(paragraphs[0]),
                    ["begin", "separate"],
                    "{at}"
                );
                assert_eq!(field_char_kinds(paragraphs[1]), ["end"], "{at}");
            }
            if offset == "ablink".len() {
                // Right before the comment: its range starts the new
                // paragraph.
                assert!(!paragraphs[0].contains("w:comment"), "{at}");
                let second = paragraphs[1];
                let first_content = second.find("<w:r>").expect("a run");
                assert!(
                    second
                        .find("<w:commentRangeStart w:id=\"0\"/>")
                        .expect("start")
                        < first_content,
                    "{at}"
                );
            }
            let comments = part_xml(&exported, "word/comments.xml");
            for id in ["0", "1"] {
                assert!(comments.contains(&format!("w:id=\"{id}\"")), "{comments}");
            }

            let reloaded = reload(&doc);
            assert_eq!(reloaded.paragraph_count(), 3, "{at}");
            let first = reloaded.paragraph(0).expect("first");
            let second = reloaded.paragraph(1).expect("second");
            assert_eq!(
                paragraph_text(first) + &paragraph_text(second),
                text,
                "{at}"
            );
            assert_eq!(
                paragraph_text(reloaded.paragraph(2).expect("last")),
                "next",
                "{at}"
            );
        }
    }

    /// A comment whose range and reference sit inside a simple field's
    /// result: Enter at each place before, at and after the field, Delete
    /// next to it, and Enter undone with Backspace keep the field once and
    /// the comment's start, end and reference once each, in order, with the
    /// comment still in `comments.xml`. Moved by Enter, the field used to be
    /// rebuilt from the model: written as plain runs, it lost the comment's
    /// range markers and kept only its reference.
    #[test]
    fn a_comment_inside_a_simple_field_survives_enter_and_delete() {
        let body = r#"<w:p><w:r><w:t>ab</w:t></w:r><w:fldSimple w:instr=" QUOTE &quot;xyzuvw&quot; "><w:commentRangeStart w:id="0"/><w:r><w:t>xyz</w:t></w:r><w:commentRangeEnd w:id="0"/><w:r><w:commentReference w:id="0"/></w:r><w:r><w:t>uvw</w:t></w:r></w:fldSimple><w:r><w:t>cd</w:t></w:r><w:commentRangeStart w:id="1"/><w:r><w:t>ef</w:t></w:r><w:commentRangeEnd w:id="1"/><w:r><w:commentReference w:id="1"/></w:r></w:p><w:p><w:r><w:t>next</w:t></w:r></w:p>"#;
        let data = commented_docx_with_body(body);
        let check = |doc: &WordDocument, at: &str| {
            let exported = doc.export_docx().expect("export");
            let xml = part_xml(&exported, "word/document.xml");
            assert_eq!(xml.matches("<w:fldSimple").count(), 1, "{at}: {xml}");
            let field = &xml[xml.find("<w:fldSimple").expect("field")..];
            let field = &field[..field.find("</w:fldSimple>").expect("field end")];
            for tag in [
                r#"<w:commentRangeStart w:id="0"/>"#,
                r#"<w:commentRangeEnd w:id="0"/>"#,
                r#"<w:commentReference w:id="0"/>"#,
            ] {
                assert_eq!(xml.matches(tag).count(), 1, "{tag} {at}: {xml}");
                assert!(field.contains(tag), "{tag} left the field {at}: {xml}");
            }
            for id in ["0", "1"] {
                let position = |name: &str| {
                    let tag = format!("<w:{name} w:id=\"{id}\"/>");
                    assert_eq!(xml.matches(&tag).count(), 1, "{tag} {at}: {xml}");
                    xml.find(&tag).expect("marker")
                };
                assert!(
                    position("commentRangeStart") < position("commentRangeEnd")
                        && position("commentRangeEnd") < position("commentReference"),
                    "comment {id} {at}: {xml}"
                );
            }
            let comments = part_xml(&exported, "word/comments.xml");
            for id in ["0", "1"] {
                assert!(comments.contains(&format!("w:id=\"{id}\"")), "{comments}");
            }
        };
        // The QUOTE's result is not editable text: "abcdef" in the model.
        for offset in 0.."abcdef".len() {
            let mut doc = enter_with_undo_redo(&data, offset);
            check(&doc, &format!("Enter at {offset}"));
            check(&reload(&doc), &format!("Enter at {offset}, reloaded"));

            // Backspace at the start of the new paragraph joins them again.
            let range = SelectionRange::collapsed(TextPosition::new(1, 0));
            let mut selection = Some(range);
            let mut ctx = CommandContext::new(&mut doc, &mut selection);
            CommandExecutor::new()
                .execute(
                    Box::new(crate::commands::delete_text::DeleteTextCommand::new(
                        range,
                        crate::commands::delete_text::DeleteDirection::Backward,
                    )),
                    &mut ctx,
                )
                .expect("backspace");
            check(&doc, &format!("Enter at {offset} and Backspace"));
            check(
                &reload(&doc),
                &format!("Enter at {offset} and Backspace, reloaded"),
            );
        }
        // Backspace and Delete on each side of the field.
        for (offset, direction) in [
            (2, crate::commands::delete_text::DeleteDirection::Backward),
            (2, crate::commands::delete_text::DeleteDirection::Forward),
        ] {
            let mut doc =
                executor::block_on(WordDocument::load(&data, &Options::default())).expect("load");
            let range = SelectionRange::collapsed(
                doc.model_to_rendered_text_position(TextPosition::new(0, offset)),
            );
            let mut selection = Some(range);
            let mut ctx = CommandContext::new(&mut doc, &mut selection);
            CommandExecutor::new()
                .execute(
                    Box::new(crate::commands::delete_text::DeleteTextCommand::new(
                        range, direction,
                    )),
                    &mut ctx,
                )
                .expect("delete");
            check(&doc, &format!("delete at {offset}"));
            check(&reload(&doc), &format!("delete at {offset}, reloaded"));
        }
    }

    /// `body` in `comment.docx`, with a footnote with id 1 for a reference
    /// mark in it.
    fn commented_docx_with_body_and_footnote(body: &str) -> Vec<u8> {
        use std::io::Read;
        let data = commented_docx_with_body(body);
        let mut archive = zip::ZipArchive::new(std::io::Cursor::new(data)).expect("zip");
        let mut files = std::collections::HashMap::new();
        for index in 0..archive.len() {
            let mut entry = archive.by_index(index).expect("entry");
            let mut contents = Vec::new();
            entry.read_to_end(&mut contents).expect("read part");
            files.insert(entry.name().expect("entry name").into_owned(), contents);
        }
        let edit = |name: &str, before: &str, insert: &str| {
            let mut xml = String::from_utf8(files[name].clone()).expect("UTF-8 part");
            let at = xml.rfind(before).expect("insertion point");
            xml.insert_str(at, insert);
            (name.to_string(), xml.into_bytes())
        };
        let overrides = std::collections::HashMap::from([
            edit(
                "[Content_Types].xml",
                "</Types>",
                r#"<Override PartName="/word/footnotes.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.footnotes+xml"/>"#,
            ),
            edit(
                "word/_rels/document.xml.rels",
                "</Relationships>",
                r#"<Relationship Id="rIdFootnotes" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/footnotes" Target="footnotes.xml"/>"#,
            ),
            (
                "word/footnotes.xml".to_string(),
                r#"<w:footnotes xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:footnote w:id="1"><w:p><w:r><w:footnoteRef/></w:r><w:r><w:t xml:space="preserve"> note</w:t></w:r></w:p></w:footnote></w:footnotes>"#
                    .as_bytes()
                    .to_vec(),
            ),
        ]);
        jade_docx_writer::write_docx(&files, &overrides).expect("build package")
    }

    /// The range markers and comment references in `xml`, each written out
    /// whole, in document order.
    fn marker_tags(xml: &str) -> Vec<&str> {
        let mut tags = Vec::new();
        let mut rest = xml;
        while let Some(start) = rest.find("<w:") {
            let from = &rest[start..];
            let end = from.find('>').expect("tag end") + 1;
            let tag = &from[..end];
            if [
                "<w:bookmarkStart ",
                "<w:bookmarkEnd ",
                "<w:commentRangeStart ",
                "<w:commentRangeEnd ",
                "<w:commentReference ",
            ]
            .iter()
            .any(|name| tag.starts_with(name))
            {
                tags.push(tag);
            }
            rest = &from[end..];
        }
        tags
    }

    /// The markers inside each `w:fldSimple` of `xml`, field by field.
    fn markers_by_field(xml: &str) -> Vec<Vec<&str>> {
        let mut fields = Vec::new();
        let mut rest = xml;
        while let Some(start) = rest.find("<w:fldSimple ") {
            let from = &rest[start..];
            let end = from.find("</w:fldSimple>").expect("field end");
            fields.push(marker_tags(&from[..end]));
            rest = &from[end..];
        }
        fields
    }

    /// Enter at every offset of a paragraph holding two simple fields, one
    /// of them holding range markers, or a commented simple field next to a
    /// note reference mark. The XML split counts a QUOTE or AUTHOR field's
    /// cached result and not the note mark, so its offset is not the model's:
    /// a field placed by it went to one paragraph while its run went to the
    /// other, and the sync rebuilt the field as plain text without its
    /// markers. Each field must stay a field holding its own markers, each
    /// marker written once with a comment's reference after its range end,
    /// tracked or not, after a reload, after Backspace joins the paragraphs
    /// again, and undo and redo must give back the XML byte for byte.
    #[test]
    fn enter_keeps_markers_in_a_simple_field_beside_another_field_or_a_note_mark() {
        let commented = |instr: &str| {
            format!(
                r#"<w:fldSimple w:instr=" {instr} "><w:commentRangeStart w:id="0"/><w:r><w:t>xyz</w:t></w:r><w:commentRangeEnd w:id="0"/><w:r><w:commentReference w:id="0"/></w:r></w:fldSimple>"#
            )
        };
        let bookmarked = |instr: &str| {
            format!(
                r#"<w:fldSimple w:instr=" {instr} "><w:bookmarkStart w:id="7" w:name="mark"/><w:r><w:t>uvw</w:t></w:r><w:bookmarkEnd w:id="7"/></w:fldSimple>"#
            )
        };
        let plain = |instr: &str| {
            format!(r#"<w:fldSimple w:instr=" {instr} "><w:r><w:t>pqr</w:t></w:r></w:fldSimple>"#)
        };
        let text = |text: &str| format!(r#"<w:r><w:t>{text}</w:t></w:r>"#);
        let note = r#"<w:r><w:rPr><w:vertAlign w:val="superscript"/></w:rPr><w:footnoteReference w:id="1"/></w:r>"#;
        let mut paragraphs = Vec::new();
        for instr in ["AUTHOR", r#"QUOTE &quot;q&quot;"#] {
            paragraphs.extend([
                [text("ab"), plain(instr), bookmarked(instr), text("cd")].concat(),
                [
                    text("ab"),
                    commented(instr),
                    text("mn"),
                    plain(instr),
                    text("cd"),
                ]
                .concat(),
                [text("ab"), commented(instr), plain(instr), text("cd")].concat(),
                [text("ab"), commented(instr), note.into(), text("cd")].concat(),
                [text("ab"), note.into(), commented(instr), text("cd")].concat(),
            ]);
        }
        for paragraph in paragraphs {
            let body = format!(r#"<w:p>{paragraph}</w:p><w:p><w:r><w:t>next</w:t></w:r></w:p>"#);
            let data = commented_docx_with_body_and_footnote(&body);
            let loaded =
                executor::block_on(WordDocument::load(&data, &Options::default())).expect("load");
            let original = document_xml(&loaded);
            let original_fields = markers_by_field(&original);
            let original_text = paragraph_text(loaded.paragraph(0).expect("paragraph"));
            let check = |doc: &WordDocument, at: &str| {
                let xml = document_xml(doc);
                assert_eq!(markers_by_field(&xml), original_fields, "{at}: {xml}");
                let tags = marker_tags(&xml);
                for tag in marker_tags(&original) {
                    assert_eq!(
                        tags.iter().filter(|written| **written == tag).count(),
                        1,
                        "{tag} {at}: {xml}"
                    );
                }
                if let Some(start) = xml.find(r#"<w:commentRangeStart w:id="0"/>"#) {
                    let end = xml.find(r#"<w:commentRangeEnd w:id="0"/>"#).expect("end");
                    let reference = xml.find(r#"<w:commentReference w:id="0"/>"#).expect("ref");
                    assert!(start < end && end < reference, "{at}: {xml}");
                }
                let reloaded = reload(doc);
                assert_eq!(document_xml(&reloaded), xml, "{at}: reload");
                let texts = |doc: &WordDocument| {
                    (0..doc.paragraph_count())
                        .map(|index| paragraph_text(doc.paragraph(index).expect("paragraph")))
                        .collect::<Vec<_>>()
                };
                assert_eq!(texts(doc), texts(&reloaded), "{at}: live model and reload");
            };
            for tracked in [false, true] {
                for offset in 0..=original_text.chars().count() {
                    let at = format!("{paragraph} tracked={tracked}, Enter at {offset}");
                    let mut doc =
                        executor::block_on(WordDocument::load(&data, &Options::default()))
                            .expect("load");
                    if tracked {
                        doc.set_revision_session(Some(crate::word_document::RevisionSession {
                            author: Some("reviewer".into()),
                            date: Some("2026-09-25T00:00:00Z".into()),
                            date_utc: None,
                        }));
                    }
                    let range = SelectionRange::collapsed(
                        doc.model_to_rendered_text_position(TextPosition::new(0, offset)),
                    );
                    let mut selection = Some(range);
                    let mut executor = CommandExecutor::new();
                    let mut ctx = CommandContext::new(&mut doc, &mut selection);
                    executor
                        .execute(Box::new(InsertParagraphBreakCommand::new(range)), &mut ctx)
                        .expect("break");
                    let split = document_xml(ctx.document);
                    assert!(executor.undo(&mut ctx).expect("undo"), "{at}");
                    assert_eq!(document_xml(ctx.document), original, "{at}: undo");
                    assert!(executor.redo(&mut ctx).expect("redo"), "{at}");
                    assert_eq!(document_xml(ctx.document), split, "{at}: redo");
                    check(&doc, &at);

                    // Backspace at the start of the new paragraph joins them.
                    // A note's paragraph is listed among the surfaces too.
                    let second = doc.surface_index_for_body(1).expect("new paragraph");
                    let range = SelectionRange::collapsed(
                        doc.model_to_rendered_text_position(TextPosition::new(second, 0)),
                    );
                    let mut selection = Some(range);
                    let mut ctx = CommandContext::new(&mut doc, &mut selection);
                    CommandExecutor::new()
                        .execute(
                            Box::new(crate::commands::delete_text::DeleteTextCommand::new(
                                range,
                                crate::commands::delete_text::DeleteDirection::Backward,
                            )),
                            &mut ctx,
                        )
                        .expect("backspace");
                    check(&doc, &format!("{at} and Backspace"));
                    if !tracked {
                        assert_eq!(
                            paragraph_text(doc.paragraph(0).expect("paragraph")),
                            original_text,
                            "{at} and Backspace"
                        );
                    }
                }
            }
        }
    }
}
