use rustc_hash::FxHashMap;

use crate::document::Run;
use crate::docx_xml::{DocxXmlDocument, XmlElement, XmlNode, XmlNodeId};
use crate::word_document::{NoteParts, NoteRunBatch, WordDocument};

use super::paragraph_undo::needs_full_run_xml;
use super::{CommandContext, CommandError, CommandResult};

pub(crate) struct ParagraphRunsBackup {
    pub paragraph_index: usize,
    pub runs: Vec<Run>,
    run_xml: Vec<(XmlNodeId, RunXmlBackup)>,
}

enum RunXmlBackup {
    Properties(Option<XmlElement>),
    WholeRun(XmlElement),
}

pub(crate) fn capture_paragraph_runs(
    ctx: &mut CommandContext<'_>,
    start: usize,
    end: usize,
) -> CommandResult<Vec<ParagraphRunsBackup>> {
    if start > end {
        return Err(CommandError::InvalidSelection);
    }

    let paragraph_count = ctx.document.paragraph_count();
    if paragraph_count == 0 || start >= paragraph_count || end >= paragraph_count {
        return Err(CommandError::ParagraphUnavailable);
    }

    let mut backups = Vec::with_capacity(end.saturating_sub(start) + 1);
    let mut notes = NoteParts::default();
    for paragraph_index in start..=end {
        let paragraph = ctx
            .document
            .paragraph(paragraph_index)
            .ok_or(CommandError::ParagraphUnavailable)?;
        let run_xml = if ctx.document.is_note_paragraph_surface(paragraph_index) {
            // Ordinary note runs have no part-local XML bindings to save.
            if paragraph.runs.iter().any(|run| run.node_id.is_some()) {
                ctx.document
                    .note_paragraph_xml_in(paragraph_index, &mut notes)
                    .map(|(raw, _)| capture_run_xml(raw, &paragraph.runs))
                    .unwrap_or_default()
            } else {
                Vec::new()
            }
        } else {
            ctx.document
                .raw_document
                .as_ref()
                .map(|raw| capture_run_xml(raw, &paragraph.runs))
                .unwrap_or_default()
        };
        backups.push(ParagraphRunsBackup {
            paragraph_index,
            runs: paragraph.runs.clone(),
            run_xml,
        });
    }
    Ok(backups)
}

pub(crate) fn restore_paragraph_runs(
    ctx: &mut CommandContext<'_>,
    backups: Vec<ParagraphRunsBackup>,
) -> CommandResult<()> {
    let mut backups = backups.into_iter().peekable();
    let mut note_runs = None;
    while let Some(backup) = backups.next() {
        let Some(paragraph) = ctx.document.paragraph_mut(backup.paragraph_index) else {
            ctx.document.flush_note_run_batch(note_runs);
            return Err(CommandError::ParagraphUnavailable);
        };
        // Formatting edits keep run ids, so a restored run can land on an
        // element whose `w:rPr` the edit rewrote; rebuild those. Drawings are
        // not changed by these edits and keep their source XML.
        let restyled = restyled_run_ids(&paragraph.runs, &backup.runs);
        paragraph.runs = backup.runs;
        if backup.run_xml.is_empty() {
            let next = backups
                .peek()
                .filter(|next| next.run_xml.is_empty())
                .map(|next| next.paragraph_index);
            ctx.document.sync_batched_run_properties(
                backup.paragraph_index,
                next,
                &restyled,
                false,
                &mut note_runs,
            );
            continue;
        }
        ctx.document.flush_note_run_batch(note_runs.take());
        ctx.document
            .sync_paragraph_run_properties(backup.paragraph_index, &restyled);
        // The model normalizes some authored properties (for example, a font
        // name shadowed by its theme). Undo must restore that source XML too.
        if ctx
            .document
            .is_note_paragraph_surface(backup.paragraph_index)
        {
            let _ = ctx
                .document
                .update_note_paragraph_xml(backup.paragraph_index, |raw, _| {
                    restore_run_xml(raw, backup.run_xml);
                });
        } else if let Some(raw) = ctx.document.raw_document.as_mut() {
            restore_run_xml(raw, backup.run_xml);
        }
    }
    ctx.document.flush_note_run_batch(note_runs);
    Ok(())
}

/// Saves adjacent note writes on both successful and partial formatting edits.
pub(super) fn format_paragraph_runs<T>(
    document: &mut WordDocument,
    paragraphs: impl IntoIterator<Item = T>,
    mut format: impl FnMut(&mut WordDocument, T, &mut Option<NoteRunBatch>) -> CommandResult<()>,
) -> CommandResult<()> {
    let mut notes = None;
    let result = paragraphs
        .into_iter()
        .try_for_each(|paragraph| format(document, paragraph, &mut notes));
    document.flush_note_run_batch(notes);
    result
}

fn restyled_run_ids(current: &[Run], restored: &[Run]) -> Vec<XmlNodeId> {
    // Short paragraphs cost less to scan. In long ones, reuse the first
    // binding for each id, just as the ordered search does after a run split.
    if !restored.iter().any(|run| run.node_id.is_some()) {
        return Vec::new();
    }
    let current_by_id = (current.len().min(restored.len()) > 48).then(|| {
        let mut by_id = FxHashMap::with_capacity_and_hasher(current.len(), Default::default());
        for run in current {
            if let Some(id) = run.node_id {
                by_id.entry(id).or_insert(run);
            }
        }
        by_id
    });
    restored
        .iter()
        .filter_map(|run| {
            let id = run.node_id?;
            let current = match &current_by_id {
                Some(by_id) => by_id.get(&id).copied(),
                None => current
                    .iter()
                    .find(|candidate| candidate.node_id == Some(id)),
            }?;
            (current.properties != run.properties).then_some(id)
        })
        .collect()
}

fn capture_run_xml(raw: &DocxXmlDocument, runs: &[Run]) -> Vec<(XmlNodeId, RunXmlBackup)> {
    runs.iter()
        .filter_map(|run| {
            let id = run.node_id?;
            let element = raw.element(id)?;
            if needs_full_run_xml(run, element) {
                return Some((id, RunXmlBackup::WholeRun(element.clone())));
            }
            let properties = element.children.iter().find_map(|child| match child {
                XmlNode::Element(element) if element.name == "w:rPr" => Some(element.clone()),
                _ => None,
            });
            Some((id, RunXmlBackup::Properties(properties)))
        })
        .collect()
}

fn restore_run_xml(raw: &mut DocxXmlDocument, snapshots: Vec<(XmlNodeId, RunXmlBackup)>) {
    raw.edit_subtrees(snapshots, |run, backup| match backup {
        RunXmlBackup::WholeRun(source) => *run = source,
        RunXmlBackup::Properties(properties) => {
            run.children.retain(
                |child| !matches!(child, XmlNode::Element(element) if element.name == "w:rPr"),
            );
            if let Some(properties) = properties {
                run.children.insert(0, XmlNode::Element(properties));
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document::RunProperties;

    #[test]
    fn formatting_undo_matches_first_current_binding_and_keeps_restore_order() {
        let run: Run = serde_json::from_str(r#"{"text":"abc"}"#).unwrap();
        let with_id = |number| Run {
            node_id: Some(XmlNodeId::new(number)),
            ..run.clone()
        };
        let bold = |run| Run {
            properties: Some(RunProperties {
                bold: Some(true),
                ..Default::default()
            }),
            ..run
        };
        let mut current = vec![
            with_id(1),
            bold(with_id(1)),
            with_id(2),
            with_id(3),
            bold(run.clone()),
        ];
        let mut restored = vec![
            bold(with_id(3)),
            with_id(1),
            bold(with_id(2)),
            bold(with_id(9)),
            bold(with_id(3)),
            run.clone(),
        ];
        let expected = [XmlNodeId::new(3), XmlNodeId::new(2), XmlNodeId::new(3)];
        assert_eq!(restyled_run_ids(&current, &restored), expected);
        current.extend(std::iter::repeat_n(run.clone(), 64));
        restored.extend(std::iter::repeat_n(run, 64));
        assert_eq!(restyled_run_ids(&current, &restored), expected);
    }
}
