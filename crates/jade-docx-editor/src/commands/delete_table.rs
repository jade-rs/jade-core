use super::body_element_undo::BodyElementUndo;
use super::{Command, CommandContext, CommandError, CommandResult};
use crate::word_document::range_markers::lone_markers;
use crate::word_document::{WordDocument, WordDocumentSnapshot};
use jade_docx_layout::selection::SelectionRange;

/// Removes a whole table (Word's 表の削除) with undo support.
///
/// A top-level table is detached from the body, and undo puts the element back
/// and rolls the round-trip XML back, so that both keep the node ids the older
/// history entries refer to.
///
/// A table nested in a cell or a text box is removed from its container
/// instead, and undo restores a package snapshot: the container's raw XML
/// changes shape (a paragraph may have to be appended so the cell stays
/// valid), which the element-level backup cannot express.
pub struct DeleteTableCommand {
    table_order_index: usize,
    backup: Option<DeleteTableBackup>,
    previous_selection: Option<SelectionRange>,
}

enum DeleteTableBackup {
    TopLevel(Box<BodyElementUndo>),
    Nested(Box<WordDocumentSnapshot>),
}

impl DeleteTableCommand {
    pub fn new(table_order_index: usize) -> Self {
        Self {
            table_order_index,
            backup: None,
            previous_selection: None,
        }
    }
}

impl DeleteTableCommand {
    /// Physical removal used after a revision decision as well as untracked edits.
    pub(crate) fn apply_untracked(&mut self, ctx: &mut CommandContext<'_>) -> CommandResult<()> {
        let previous_selection = *ctx.selection;
        let Some(body_index) = ctx
            .document
            .body_index_of_table_order(self.table_order_index)
        else {
            let snapshot = ctx
                .document
                .snapshot_including_package()
                .ok_or(CommandError::DocumentUnavailable)?;
            if let Err(error) = ctx
                .document
                .remove_nested_table_by_order(self.table_order_index)
            {
                ctx.document.restore_snapshot(snapshot);
                return Err(CommandError::Custom(error));
            }
            self.backup = Some(DeleteTableBackup::Nested(Box::new(snapshot)));
            self.previous_selection = previous_selection;
            return Ok(());
        };

        let mut undo = BodyElementUndo::begin(ctx, body_index)?;
        if let Err(error) = remove_top_level_table(ctx, self.table_order_index, body_index) {
            undo.abort(ctx)?;
            return Err(error);
        }
        undo.finish(ctx);
        self.backup = Some(DeleteTableBackup::TopLevel(Box::new(undo)));
        self.previous_selection = previous_selection;
        Ok(())
    }
}

fn remove_top_level_table(
    ctx: &mut CommandContext<'_>,
    table_order_index: usize,
    body_index: usize,
) -> CommandResult<()> {
    let table_node_id = ctx
        .document
        .table_by_order(table_order_index)
        .and_then(|table| table.node_id);
    if let (Some(raw), Some(node_id)) = (ctx.document.raw_document.as_mut(), table_node_id) {
        let path = raw
            .path(node_id)
            .ok_or_else(|| CommandError::Custom("table raw XML node is not indexed".to_string()))?;
        let place = (raw.parent_id(node_id)).zip(path.as_slice().last().copied());
        let node = raw
            .remove_node(&path)
            .map_err(|err| CommandError::Custom(err.to_string()))?;
        // A range that goes on outside the table starts or ends in its place.
        let markers = lone_markers(&node);
        if let Some((parent, at)) = place.filter(|_| !markers.is_empty()) {
            raw.insert_nodes_preserving_ids(parent, at, markers)
                .map_err(|err| CommandError::Custom(err.to_string()))?;
        }
    }
    let document = ctx
        .document
        .document_mut()
        .ok_or(CommandError::DocumentUnavailable)?;
    let body = document
        .body
        .as_mut()
        .ok_or(CommandError::DocumentUnavailable)?;
    body.elements.remove(body_index);
    WordDocument::rebuild_section_ranges(document);
    ctx.document.rebuild_paragraph_surfaces();
    Ok(())
}

impl Command for DeleteTableCommand {
    fn name(&self) -> &'static str {
        "delete_table"
    }

    fn apply(&mut self, ctx: &mut CommandContext<'_>) -> CommandResult<()> {
        let Some(_) = ctx.document.revision_session() else {
            return self.apply_untracked(ctx);
        };
        let row_count = ctx
            .document
            .table_by_order(self.table_order_index)
            .ok_or_else(|| {
                CommandError::Custom(format!("table {} was not found", self.table_order_index))
            })?
            .rows
            .len();
        let snapshot = ctx
            .document
            .snapshot_including_package()
            .ok_or(CommandError::DocumentUnavailable)?;
        let previous_selection = *ctx.selection;
        let result = (|| {
            let cancelled = ctx
                .document
                .track_table_rows_deletion(self.table_order_index, (0..row_count).rev())
                .map_err(CommandError::Custom)?;
            for row in cancelled {
                if ctx
                    .document
                    .table_by_order(self.table_order_index)
                    .is_some_and(|table| table.rows.len() == 1)
                {
                    self.apply_untracked(ctx)?;
                } else {
                    ctx.document
                        .delete_table_row(self.table_order_index, row)
                        .map_err(CommandError::Custom)?;
                }
            }
            Ok(())
        })();
        if result.is_err() {
            ctx.document.restore_snapshot(snapshot);
            return result;
        }
        self.backup = Some(DeleteTableBackup::Nested(Box::new(snapshot)));
        self.previous_selection = previous_selection;
        Ok(())
    }

    fn undo(&mut self, ctx: &mut CommandContext<'_>) -> CommandResult<()> {
        let backup = self
            .backup
            .take()
            .ok_or_else(|| CommandError::Custom("delete_table backup is missing".into()))?;
        match backup {
            DeleteTableBackup::Nested(snapshot) => ctx.document.restore_snapshot(*snapshot),
            DeleteTableBackup::TopLevel(undo) => undo.undo(ctx)?,
        }
        *ctx.selection = self.previous_selection;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::{CommandContext, CommandExecutor};
    use crate::document::{
        Body, BodyElement, Document, Paragraph, Run, SectionRange, StyleMap, Table, TableCell,
        TableRow,
    };
    use crate::word_document::WordDocument;
    use jade_docx_reader::docx_xml::{DocxXmlDocument, XmlNodeId};

    fn make_paragraph(text: &str) -> BodyElement {
        BodyElement::from_paragraph(Paragraph {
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
        })
    }

    fn make_cell(text: &str) -> TableCell {
        TableCell {
            blocks: vec![make_paragraph(text)],
            style: StyleMap::default(),
            class_name: None,
            span: None,
            vertical_merge: None,
            text_direction: None,
            margins: None,
            vertical_align: None,
            node_id: None,
        }
    }

    fn make_table(texts: &[&str]) -> Table {
        Table {
            rows: vec![TableRow {
                revision: None,
                cells: texts.iter().map(|text| make_cell(text)).collect(),
                style: StyleMap::default(),
                class_name: None,
                is_header: false,
                cant_split: false,
                grid_before: None,
                grid_after: None,
                alignment: None,
                width_before: None,
                width_after: None,
                cell_spacing: None,
                cell_spacing_exception: None,
                indentation_exception: None,
                cell_margins: None,
                borders: None,
                height: None,
                height_rule: None,
                node_id: None,
            }],
            columns: Vec::new(),
            style: StyleMap::default(),
            cell_style: StyleMap::default(),
            style_name: None,
            class_name: None,
            col_band_size: None,
            row_band_size: None,
            look: Default::default(),
            resolved_style: None,
            borders: None,
            cell_margins: None,
            cell_spacing: None,
            table_layout: None,
            bidi_visual: false,
            node_id: None,
        }
    }

    fn document_with_table_between_paragraphs() -> WordDocument {
        WordDocument::from_document(Document {
            body: Some(Body {
                elements: vec![
                    make_paragraph("before"),
                    BodyElement::Table(Box::new(make_table(&["X1", "X2"]))),
                    make_paragraph("after"),
                ],
            }),
            sections: vec![SectionRange {
                start: 0,
                end: 3,
                properties: None,
            }],
            ..Document::default()
        })
    }

    fn body_element_count(doc: &WordDocument) -> usize {
        doc.document
            .as_ref()
            .and_then(|d| d.body.as_ref())
            .map(|body| body.elements.len())
            .unwrap_or(0)
    }

    #[test]
    fn tracked_table_delete_and_insert_cancellation_support_undo_redo() {
        for inserted in [false, true] {
            let mut document = document_with_table_between_paragraphs();
            document.set_revision_session(Some(crate::word_document::RevisionSession {
                author: Some("LAWGUE".into()),
                ..Default::default()
            }));
            if inserted {
                let mark = document.new_row_revision(jade_docx_reader::RevisionKind::Inserted);
                document.set_table_row_revision(0, 0, mark).unwrap();
            }
            let mut selection = None;
            let mut executor = CommandExecutor::new();
            let mut context = CommandContext::new(&mut document, &mut selection);
            executor
                .execute(Box::new(DeleteTableCommand::new(0)), &mut context)
                .unwrap();
            assert_eq!(context.document.table_by_order(0).is_none(), inserted);
            if !inserted {
                assert!(context.document.table_by_order(0).unwrap().rows[0]
                    .revision
                    .as_ref()
                    .unwrap()
                    .is_deletion());
            }
            assert!(executor.undo(&mut context).unwrap());
            let row = &context.document.table_by_order(0).unwrap().rows[0];
            assert_eq!(row.revision.is_some(), inserted);
            assert_eq!(row.cells.len(), 2);
            assert!(executor.redo(&mut context).unwrap());
            assert_eq!(context.document.table_by_order(0).is_none(), inserted);
            assert!(executor.undo(&mut context).unwrap());
            assert_eq!(
                context.document.table_by_order(0).unwrap().rows[0]
                    .cells
                    .len(),
                2
            );
        }
    }

    #[test]
    fn delete_table_supports_undo_and_redo() {
        let mut word_doc = document_with_table_between_paragraphs();
        let mut selection = None;
        let mut executor = CommandExecutor::new();

        assert_eq!(body_element_count(&word_doc), 3);
        assert!(word_doc.table_by_order(0).is_some());

        {
            let mut ctx = CommandContext::new(&mut word_doc, &mut selection);
            executor
                .execute(Box::new(DeleteTableCommand::new(0)), &mut ctx)
                .expect("delete table");
        }
        assert_eq!(body_element_count(&word_doc), 2);
        assert!(word_doc.table_by_order(0).is_none());
        assert_eq!(word_doc.document.as_ref().unwrap().sections[0].end, 2);

        {
            let mut ctx = CommandContext::new(&mut word_doc, &mut selection);
            assert!(executor.undo(&mut ctx).expect("undo delete table"));
        }
        assert_eq!(body_element_count(&word_doc), 3);
        let table = word_doc.table_by_order(0).expect("table restored");
        assert_eq!(table.rows.len(), 1);
        assert_eq!(table.rows[0].cells.len(), 2);
        assert_eq!(word_doc.document.as_ref().unwrap().sections[0].end, 3);

        {
            let mut ctx = CommandContext::new(&mut word_doc, &mut selection);
            assert!(executor.redo(&mut ctx).expect("redo delete table"));
        }
        assert_eq!(body_element_count(&word_doc), 2);
        assert!(word_doc.table_by_order(0).is_none());
        assert_eq!(word_doc.document.as_ref().unwrap().sections[0].end, 2);
    }

    fn fixture_path(name: &str) -> std::path::PathBuf {
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../public/fixtures")
            .join(name)
    }

    fn total_table_count(doc: &WordDocument) -> usize {
        (0..)
            .take_while(|order| doc.table_by_order(*order).is_some())
            .count()
    }

    #[test]
    fn delete_table_removes_a_nested_table_and_keeps_the_host_cell_valid() {
        // A table whose first cell holds a nested table: order 0 = outer,
        // order 1 = nested. Word's 表の削除 on the nested table removes only
        // that table; the host cell keeps its paragraph.
        let mut outer = make_table(&["host"]);
        outer.rows[0].cells[0]
            .blocks
            .push(BodyElement::Table(Box::new(make_table(&["inner"]))));
        let mut word_doc = WordDocument::from_document(Document {
            body: Some(Body {
                elements: vec![BodyElement::Table(Box::new(outer))],
            }),
            ..Document::default()
        });
        let mut selection = None;
        let mut executor = CommandExecutor::new();

        {
            let mut ctx = CommandContext::new(&mut word_doc, &mut selection);
            executor
                .execute(Box::new(DeleteTableCommand::new(1)), &mut ctx)
                .expect("delete nested table");
        }
        assert_eq!(body_element_count(&word_doc), 1);
        assert!(word_doc.table_by_order(1).is_none(), "nested table removed");
        let host = word_doc.table_by_order(0).expect("outer table intact");
        assert_eq!(host.rows[0].cells[0].blocks.len(), 1);
        assert!(matches!(
            host.rows[0].cells[0].blocks[0],
            BodyElement::Paragraph(_)
        ));

        {
            let mut ctx = CommandContext::new(&mut word_doc, &mut selection);
            assert!(executor.undo(&mut ctx).expect("undo nested delete"));
        }
        let host = word_doc.table_by_order(0).expect("outer table intact");
        assert_eq!(host.rows[0].cells[0].blocks.len(), 2);
        assert!(
            word_doc.table_by_order(1).is_some(),
            "nested table restored"
        );
    }

    #[test]
    fn delete_table_removes_a_nested_table_from_a_real_package() {
        let data =
            std::fs::read(fixture_path("table-nested.docx")).expect("read nested table fixture");
        let mut word_doc =
            futures::executor::block_on(WordDocument::load(&data, &Default::default()))
                .expect("load nested table fixture");
        let before_tables = total_table_count(&word_doc);
        assert!(before_tables >= 2, "fixture nests at least one table");
        // The last table in depth-first order is nested (the fixture has a
        // single top-level table).
        let nested_order = before_tables - 1;
        assert!(word_doc.body_index_of_table_order(nested_order).is_none());
        let mut selection = None;
        let mut executor = CommandExecutor::new();

        {
            let mut ctx = CommandContext::new(&mut word_doc, &mut selection);
            executor
                .execute(Box::new(DeleteTableCommand::new(nested_order)), &mut ctx)
                .expect("delete nested table");
        }
        assert_eq!(total_table_count(&word_doc), before_tables - 1);
        let exported = word_doc.export_docx().expect("export after nested delete");
        let reopened =
            futures::executor::block_on(WordDocument::load(&exported, &Default::default()))
                .expect("reopen after nested delete");
        assert_eq!(total_table_count(&reopened), before_tables - 1);

        {
            let mut ctx = CommandContext::new(&mut word_doc, &mut selection);
            assert!(executor.undo(&mut ctx).expect("undo nested delete"));
        }
        assert_eq!(total_table_count(&word_doc), before_tables);
        let exported = word_doc.export_docx().expect("export after undo");
        let reopened =
            futures::executor::block_on(WordDocument::load(&exported, &Default::default()))
                .expect("reopen after undo");
        assert_eq!(total_table_count(&reopened), before_tables);
    }

    #[test]
    fn delete_table_raw_failure_keeps_model_table() {
        let mut word_doc = document_with_table_between_paragraphs();
        word_doc.table_mut_by_order(0).expect("table").node_id = Some(XmlNodeId::new(9999));
        word_doc.raw_document = Some(
            DocxXmlDocument::parse(
                r#"<w:document xmlns:w="urn:w"><w:body><w:p/></w:body></w:document>"#,
            )
            .expect("raw document"),
        );
        let mut selection = None;
        let mut executor = CommandExecutor::new();

        let result = {
            let mut ctx = CommandContext::new(&mut word_doc, &mut selection);
            executor.execute(Box::new(DeleteTableCommand::new(0)), &mut ctx)
        };

        assert!(result.is_err());
        assert_eq!(body_element_count(&word_doc), 3);
        assert!(word_doc.table_by_order(0).is_some());
        assert!(!executor.can_undo());
    }
}
