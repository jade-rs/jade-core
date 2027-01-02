//! 位置合わせタブの挿入: an absolute position tab (`w:ptab`, ECMA-376 Part 1
//! §17.3.3.16) at the caret — a tab character of the text that aligns what
//! follows it to the left, the centre or the right of the margins (or of the
//! paragraph's indents), whatever the tab stops say, with its leader.

use super::insert_text::InsertTextCommand;
use super::{Command, CommandContext, CommandError, CommandResult};
use crate::document::{ParagraphProperties, PositionalTab};
use crate::docx_xml::XmlNodeId;
use crate::word_document::position_tabs::write_position_tabs;
use jade_docx_layout::selection::{SelectionRange, TextPosition};

/// Inserts one positional tab.
pub struct InsertPositionalTabCommand {
    position: TextPosition,
    tab: PositionalTab,
    insert: Option<InsertTextCommand>,
    previous_properties: Option<Option<ParagraphProperties>>,
}

impl InsertPositionalTabCommand {
    /// `tab.ordinal` is worked out where it goes.
    pub fn new(paragraph: usize, offset: usize, tab: PositionalTab) -> Self {
        Self {
            position: TextPosition::new(paragraph, offset),
            tab,
            insert: None,
            previous_properties: None,
        }
    }
}

/// Makes `tabs` the position tabs of paragraph `index`, in the model and in
/// its XML.
fn set_position_tabs(
    ctx: &mut CommandContext<'_>,
    index: usize,
    node_id: XmlNodeId,
    tabs: &[PositionalTab],
) -> CommandResult<()> {
    if let Some(raw) = ctx.document.raw_document.as_mut() {
        if !raw
            .element_mut(node_id)
            .is_some_and(|element| write_position_tabs(element, tabs))
        {
            return Err(CommandError::Custom("the new tab was not written".into()));
        }
    }
    ctx.document
        .paragraph_mut(index)
        .ok_or(CommandError::ParagraphUnavailable)?
        .properties
        .get_or_insert_with(Default::default)
        .positional_tabs = Some(tabs.to_vec());
    Ok(())
}

impl Command for InsertPositionalTabCommand {
    fn name(&self) -> &'static str {
        "insert_positional_tab"
    }

    fn apply(&mut self, ctx: &mut CommandContext<'_>) -> CommandResult<()> {
        let index = self.position.paragraph;
        let paragraph = ctx
            .document
            .paragraph(index)
            .ok_or(CommandError::ParagraphUnavailable)?;
        let Some(node_id) = paragraph.node_id else {
            return Err(CommandError::Custom(
                "a positional tab goes in the body, a header or a footer".into(),
            ));
        };
        let text: String = paragraph.runs.iter().map(|run| run.text.as_str()).collect();
        let before = text
            .get(..self.position.offset)
            .ok_or(CommandError::Custom(
                "the offset is not in the paragraph".into(),
            ))?;
        let ordinal = before.matches('\t').count();
        self.previous_properties = Some(paragraph.properties.clone());

        let mut insert = InsertTextCommand::new(
            SelectionRange::collapsed(self.position),
            "\t".to_string(),
            None,
        );
        insert.apply(ctx)?;
        self.insert = Some(insert);

        let mut tabs: Vec<PositionalTab> = self
            .previous_properties
            .as_ref()
            .and_then(|properties| properties.as_ref()?.positional_tabs.clone())
            .unwrap_or_default();
        for existing in &mut tabs {
            if existing.ordinal >= ordinal {
                existing.ordinal += 1;
            }
        }
        let at = tabs.partition_point(|existing| existing.ordinal < ordinal);
        tabs.insert(
            at,
            PositionalTab {
                ordinal,
                ..self.tab.clone()
            },
        );
        if let Err(error) = set_position_tabs(ctx, index, node_id, &tabs) {
            // A paragraph of a note whose XML the body does not hold: the
            // tab typed above must not stay behind.
            if let Some(mut insert) = self.insert.take() {
                insert.undo(ctx)?;
            }
            if let (Some(previous), Some(paragraph)) = (
                self.previous_properties.take(),
                ctx.document.paragraph_mut(index),
            ) {
                paragraph.properties = previous;
            }
            return Err(error);
        }
        *ctx.selection = Some(SelectionRange::collapsed(TextPosition::new(
            index,
            self.position.offset + 1,
        )));
        Ok(())
    }

    fn undo(&mut self, ctx: &mut CommandContext<'_>) -> CommandResult<()> {
        if let Some(mut insert) = self.insert.take() {
            insert.undo(ctx)?;
        }
        let Some(previous) = self.previous_properties.take() else {
            return Ok(());
        };
        let index = self.position.paragraph;
        // Of two tabs side by side, the undo cannot tell which one left.
        let tabs = previous
            .as_ref()
            .and_then(|properties| properties.positional_tabs.clone());
        let node_id = ctx
            .document
            .paragraph(index)
            .and_then(|paragraph| paragraph.node_id);
        if let (Some(tabs), Some(node_id)) = (tabs, node_id) {
            set_position_tabs(ctx, index, node_id, &tabs)?;
        }
        if let Some(paragraph) = ctx.document.paragraph_mut(index) {
            paragraph.properties = previous;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::CommandExecutor;
    use crate::document::PositionalTabAlignment;
    use crate::word_document::WordDocument;
    use crate::Options;
    use futures::executor;

    fn fixture() -> WordDocument {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../contract.docx");
        let data = std::fs::read(path).expect("read fixture");
        executor::block_on(WordDocument::load(&data, &Options::default())).expect("load docx")
    }

    fn xml(document: &WordDocument) -> String {
        document
            .raw_document
            .as_ref()
            .expect("raw xml")
            .to_string()
            .expect("serialize xml")
    }

    #[test]
    fn a_positional_tab_is_written_read_and_undone() {
        let mut document = fixture();
        let paragraph = (0..document.paragraph_count())
            .find(|&index| {
                document.is_body_paragraph_surface(index)
                    && document
                        .paragraph(index)
                        .is_some_and(|p| p.runs.iter().map(|r| r.text.len()).sum::<usize>() > 6)
            })
            .expect("a body paragraph with text");
        let before = xml(&document);
        let mut selection = None;
        let mut executor = CommandExecutor::new();
        {
            let mut ctx = CommandContext::new(&mut document, &mut selection);
            executor
                .execute(
                    Box::new(InsertPositionalTabCommand::new(
                        paragraph,
                        0,
                        PositionalTab {
                            ordinal: 0,
                            alignment: PositionalTabAlignment::Right,
                            relative_to_indent: false,
                            leader: Some("dot".to_string()),
                        },
                    )),
                    &mut ctx,
                )
                .unwrap();
        }
        let after = xml(&document);
        assert!(
            after.contains(r#"<w:ptab w:relativeTo="margin" w:alignment="right" w:leader="dot"/>"#),
            "{after}"
        );
        let props = document
            .paragraph(paragraph)
            .unwrap()
            .properties
            .clone()
            .unwrap();
        let tabs = props.positional_tabs.as_ref().unwrap();
        assert_eq!(tabs.len(), 1);
        assert_eq!(tabs[0].ordinal, 0);
        let text: String = document
            .paragraph(paragraph)
            .unwrap()
            .runs
            .iter()
            .map(|run| run.text.as_str())
            .collect();
        assert!(text.starts_with('\t'));

        // Reloaded, the reader finds the same tab.
        let saved = document.export_docx().expect("export");
        let reloaded =
            executor::block_on(WordDocument::load(&saved, &Options::default())).expect("reload");
        let tabs = &reloaded
            .paragraph(paragraph)
            .unwrap()
            .properties
            .as_ref()
            .unwrap()
            .positional_tabs
            .as_ref()
            .unwrap();
        assert_eq!(tabs.len(), 1);
        assert_eq!(tabs[0].alignment, PositionalTabAlignment::Right);

        let mut ctx = CommandContext::new(&mut document, &mut selection);
        executor.undo(&mut ctx).unwrap();
        // Undo rewrites the paragraph's runs, which may now say
        // xml:space="preserve"; the text and properties are as they were.
        let plain = |xml: String| xml.replace(r#" xml:space="preserve""#, "");
        assert_eq!(plain(xml(&document)), plain(before));
    }

    #[test]
    fn a_tab_that_cannot_be_written_leaves_nothing_behind() {
        let mut document = fixture();
        let paragraph = (0..document.paragraph_count())
            .find(|&index| {
                document
                    .paragraph(index)
                    .is_some_and(|p| p.node_id.is_some())
            })
            .expect("a bound paragraph");
        // As in a note: an id the body's XML does not have.
        document.paragraph_mut(paragraph).unwrap().node_id = Some(XmlNodeId::new(u32::MAX - 1));
        let state = |document: &WordDocument| {
            let paragraph = document.paragraph(paragraph).unwrap();
            let text: String = paragraph.runs.iter().map(|run| run.text.as_str()).collect();
            (text, format!("{:?}", paragraph.properties))
        };
        let before = state(&document);
        let mut selection = None;
        let mut ctx = CommandContext::new(&mut document, &mut selection);
        let tab = PositionalTab {
            ordinal: 0,
            alignment: PositionalTabAlignment::Right,
            relative_to_indent: false,
            leader: None,
        };
        InsertPositionalTabCommand::new(paragraph, 0, tab)
            .apply(&mut ctx)
            .expect_err("no XML to write to");
        assert_eq!(state(&document), before);
    }
}
