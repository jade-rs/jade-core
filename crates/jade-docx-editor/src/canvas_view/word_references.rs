//! The browser entry points for Word's 参考資料 tools beyond inserting a
//! plain TOC: 目次 options (levels, links, page numbers, leaders, styles),
//! 図表目次, 手動作成目次, the 文献目録 style and source manager, document
//! variables, and showing field codes (⌥F9 / ⇧F9).

use super::word_session::DetachedSession;
use super::*;
use crate::commands::snapshot_edit::SnapshotEditCommand;
use crate::fields::{self, FieldCodeView, FieldCommand};
use crate::word::references::index::{
    EntryReference, IndexDialog, IndexLanguage, IndexLayout, MarkEntryDialog, WordIndex,
};
use crate::word::references::notes::{NoteConversion, WordNotes};
use crate::word::references::toc::{self, WordToc};
use crate::word::WordSession;
use crate::word_document::{BuiltInToc, CitationSourceInfo, CrossReferenceKind};
use jade_docx_reader::document::TocOptions;
use std::collections::HashMap;

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct TableOfContentsJs {
    index: usize,
    start: usize,
    end: usize,
    instruction: String,
    /// The caret is in it.
    contains_caret: bool,
    /// One of the 目次 gallery's, in its content control.
    built_in: bool,
    /// A `TOC` field, which updates. A 手動作成目次 has none: its
    /// `instruction` is empty and its options are the defaults.
    has_field: bool,
    /// A 図表目次.
    table_of_figures: bool,
    /// The settings its field code gives, as
    /// `insertTableOfContentsWithOptions` takes them, and its tabs' leader.
    options: TocOptions,
    leader: String,
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ManualTocLineJs {
    level: u8,
    text: String,
    #[serde(default)]
    page: String,
}

#[derive(serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct DocumentVariableJs {
    name: String,
    value: String,
}

/// 索引登録's choices.
#[derive(Default, serde::Deserialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
struct IndexEntryJs {
    main: String,
    main_reading: String,
    sub: String,
    sub_reading: String,
    /// 相互参照: the text in place of a page number (`→ 契約`).
    cross_reference: Option<String>,
    /// ページ範囲: the bookmark whose pages the entry has.
    bookmark: Option<String>,
    bold: bool,
    italic: bool,
}

impl IndexEntryJs {
    fn dialog(self) -> MarkEntryDialog {
        let reference = match (self.cross_reference, self.bookmark) {
            (Some(target), _) => EntryReference::CrossReference(target),
            (None, Some(bookmark)) => EntryReference::PageRange(bookmark),
            (None, None) => EntryReference::CurrentPage,
        };
        MarkEntryDialog {
            main_reading: self.main_reading,
            sub: self.sub,
            sub_reading: self.sub_reading,
            reference,
            bold: self.bold,
            italic: self.italic,
            ..MarkEntryDialog::for_text(&self.main)
        }
    }
}

/// 索引's choices; one left out is the document's or Word's own.
#[derive(Default, serde::Deserialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
struct IndexJs {
    columns: Option<u8>,
    /// A heading before each row's or letter's entries.
    headings: bool,
    right_align: bool,
    /// The right-aligned numbers' tab leader.
    leader: Option<String>,
    /// 追い込み.
    run_in: bool,
    /// `japanese` or `english`.
    language: Option<String>,
}

impl IndexJs {
    fn dialog(self, document: &WordDocument) -> Result<IndexDialog, String> {
        let japanese = match self.language.as_deref() {
            None => document.uses_japanese_styles(),
            Some("japanese") => true,
            Some("english") => false,
            Some(other) => return Err(format!("unknown index language {other}")),
        };
        Ok(IndexDialog {
            layout: if self.run_in {
                IndexLayout::RunIn
            } else {
                IndexLayout::Indented
            },
            columns: self.columns.unwrap_or(2).clamp(1, 4),
            language: if japanese {
                IndexLanguage::Japanese
            } else {
                IndexLanguage::English
            },
            right_align: self.right_align,
            leader: match self.leader.as_deref() {
                None | Some("dot") => "dot",
                Some("hyphen") => "hyphen",
                Some("underscore") => "underscore",
                Some("none") => "none",
                Some(other) => return Err(format!("unknown tab leader {other}")),
            },
            headings: self.headings,
        })
    }
}

fn json_js<T: serde::Serialize>(value: &T) -> JsValue {
    value
        .serialize(&serde_wasm_bindgen::Serializer::json_compatible())
        .unwrap_or(JsValue::NULL)
}

/// Word's defaults for a 目次 with `patch` (camelCase `TocOptions` fields)
/// over them. Unknown fields are refused.
fn toc_options(patch: JsValue) -> Result<TocOptions, JsValue> {
    let mut merged = serde_json::to_value(TocOptions {
        outline_min: 1,
        outline_max: 3,
        hyperlinks: true,
        ..TocOptions::default()
    })
    .map_err(|error| JsValue::from_str(&error.to_string()))?;
    if !(patch.is_null() || patch.is_undefined()) {
        let patch: serde_json::Value = serde_wasm_bindgen::from_value(patch)
            .map_err(|error| JsValue::from_str(&format!("invalid TOC options: {error}")))?;
        let (Some(patch), Some(target)) = (patch.as_object(), merged.as_object_mut()) else {
            return Err(JsValue::from_str("TOC options must be an object"));
        };
        for (key, value) in patch {
            target.insert(key.clone(), value.clone());
        }
    }
    serde_json::from_value(merged)
        .map_err(|error| JsValue::from_str(&format!("invalid TOC options: {error}")))
}

/// A leader as Word's 目次 dialog names it: `dot`, `hyphen`, `underscore`,
/// `middleDot` or `none`.
fn leader_of(leader: Option<String>) -> String {
    leader
        .filter(|leader| !leader.is_empty())
        .unwrap_or_else(|| "dot".to_string())
}

impl OffscreenDocumentView {
    /// What a PAGE field shows on each paragraph's page, for a page
    /// reference to be written with; empty for the other kinds.
    pub(super) fn cross_reference_page_labels(
        &self,
        kind: CrossReferenceKind,
    ) -> Result<HashMap<usize, String>, JsValue> {
        if kind != CrossReferenceKind::Page || self.state.borrow().preview_mode {
            return Ok(HashMap::new());
        }
        self.complete_layout()?;
        self.read_word_session(|session| session.paragraph_page_labels())
    }

    /// Runs an action that makes tables of contents — it returns their
    /// order — as one undo step, and brings their page numbers to the
    /// layout with them in.
    pub(super) fn run_toc_session(
        &self,
        name: &'static str,
        anchor: Option<usize>,
        action: impl FnOnce(&mut DetachedSession<'_>) -> Result<Option<usize>, String> + 'static,
    ) -> Result<JsValue, JsValue> {
        if !self.document_commands_allowed() {
            return Ok(JsValue::NULL);
        }
        // The first numbers come from the layout as it is, completed.
        self.complete_layout()?;
        let since = self.state.borrow().command_executor.history_revision();
        let made = Rc::new(Cell::new(None));
        let sink = Rc::clone(&made);
        let payload = self.run_word_session_at(name, anchor, move |session| {
            sink.set(action(session)?);
            Ok(())
        })?;
        self.settle_tables_of_contents(payload, anchor, made.get().into_iter().collect(), since)
    }

    /// Writes the page numbers of `tables` the edit just made changed by its
    /// own length, as part of its undo step
    /// (`WordToc::settle_toc_page_numbers`), and leaves the layout complete.
    /// `since` is the history's revision before the edit: one that recorded
    /// nothing leaves these a step of their own. Returns the edit's `payload`
    /// with what this repainted.
    pub(super) fn settle_tables_of_contents(
        &self,
        mut payload: JsValue,
        anchor: Option<usize>,
        tables: Vec<usize>,
        since: u64,
    ) -> Result<JsValue, JsValue> {
        for _ in 0..toc::MAX_TOC_PASSES {
            if !self.complete_layout()? {
                break;
            }
            let stale: Vec<(usize, HashMap<String, String>)> =
                self.read_word_session(|session| {
                    tables
                        .iter()
                        .map(|&index| (index, session.stale_toc_page_numbers(index)))
                        .filter(|(_, pages)| !pages.is_empty())
                        .collect()
                })?;
            if stale.is_empty() {
                break;
            }
            let revision = self.state.borrow().command_executor.history_revision();
            let repainted =
                self.apply_document_command_at(anchor, move |_| toc::refresh_page_numbers(stale))?;
            payload = match revision == since {
                true => repainted,
                false => self.join_repaint(payload, repainted, revision)?,
            };
        }
        self.complete_layout()?;
        Ok(payload)
    }

    /// Makes the edit recorded after `revision` part of the undo step before
    /// it. Returns its payload, `repainted`, with what the one of that step,
    /// `before`, repainted.
    pub(super) fn join_repaint(
        &self,
        before: JsValue,
        repainted: JsValue,
        revision: u64,
    ) -> Result<JsValue, JsValue> {
        self.state
            .borrow_mut()
            .command_executor
            .join_latest_undo(revision);
        if let (Some(before), Some(after)) =
            (before.dyn_ref::<Object>(), repainted.dyn_ref::<Object>())
        {
            let regions = JsValue::from_str("dirtyRegions");
            let all = Array::from(&Reflect::get(before, &regions)?)
                .concat(&Array::from(&Reflect::get(after, &regions)?));
            Reflect::set(after, &regions, &all)?;
            let result = JsValue::from_str("result");
            Reflect::set(after, &result, &Reflect::get(before, &result)?)?;
        }
        Ok(repainted)
    }

    /// 目次の挿入 at the caret.
    pub(super) fn insert_toc_at_caret(
        &self,
        options: TocOptions,
        leader: String,
    ) -> Result<JsValue, JsValue> {
        let caret = self.current_selection().normalized().0.paragraph;
        self.run_toc_session("insert_table_of_contents", Some(caret), move |session| {
            session.build_toc("insert_table_of_contents", None, options, leader)
        })
    }

    /// Repaints with the field codes `view` asks for shown in place of
    /// their results.
    fn show_field_code_view(&self, view: FieldCodeView) -> Result<JsValue, JsValue> {
        self.prepare_field_xml()?;
        let display = {
            let mut state = self.state.borrow_mut();
            state.field_code_view = view;
            let view = state.field_code_view.clone();
            state
                .word_doc
                .as_ref()
                .map(|document| fields::field_code_display(document, &view))
        };
        self.rerender_after_display_change(move |renderer| {
            renderer.set_field_code_display(display);
        })
    }
}

#[wasm_bindgen]
impl OffscreenDocumentView {
    /// 索引の挿入 as Word's dialog opens: two columns in a section of their
    /// own, each entry with its pages, after the caret's paragraph.
    #[wasm_bindgen(js_name = insertIndex)]
    pub fn insert_index(&self) -> Result<JsValue, JsValue> {
        self.insert_index_as(IndexJs::default())
    }

    /// 索引の挿入 with its choices: `columns`, `headings`, `rightAlign`,
    /// `leader`, `runIn` and `language` (`japanese` or `english`).
    #[wasm_bindgen(js_name = insertIndexWithOptions)]
    pub fn insert_index_with_options(&self, options: JsValue) -> Result<JsValue, JsValue> {
        self.insert_index_as(word_models::from_js(options, "index")?)
    }

    fn insert_index_as(&self, options: IndexJs) -> Result<JsValue, JsValue> {
        if self.document_commands_allowed() {
            self.complete_layout()?;
        }
        self.run_word_session("word_insert_index", move |session| {
            let dialog = options.dialog(session.word_document())?;
            session.insert_index(&dialog)
        })
    }

    /// 索引の更新: every index built again; the result is how many.
    #[wasm_bindgen(js_name = updateIndexes)]
    pub fn update_indexes(&self) -> Result<JsValue, JsValue> {
        if self.document_commands_allowed() {
            self.complete_layout()?;
        }
        self.run_word_session("word_update_indexes", move |session| {
            session.update_indexes()
        })
    }

    /// 索引登録 with its choices: `main`, `mainReading`, `sub`,
    /// `subReading`, `crossReference` or `bookmark`, `bold` and `italic`,
    /// at the selection's end.
    #[wasm_bindgen(js_name = markIndexEntryWithOptions)]
    pub fn mark_index_entry_with_options(&self, entry: JsValue) -> Result<JsValue, JsValue> {
        let entry: IndexEntryJs = word_models::from_js(entry, "index entry")?;
        self.run_word_session("word_mark_index_entry", move |session| {
            WordIndex::mark_index_entry(session, &entry.dialog())
        })
    }

    /// すべて登録: the entry marked at its text's first place in each
    /// paragraph; the result is how many.
    #[wasm_bindgen(js_name = markAllIndexEntries)]
    pub fn mark_all_index_entries(&self, entry: JsValue) -> Result<JsValue, JsValue> {
        let entry: IndexEntryJs = word_models::from_js(entry, "index entry")?;
        self.run_word_session("word_mark_all_index_entries", move |session| {
            session.mark_all_index_entries(&entry.dialog())
        })
    }

    /// ブックマーク ▸ 追加: `name` around the selected text, or at the caret;
    /// a bookmark of that name moves here. `createBookmark` marks the
    /// caret's whole paragraph instead.
    #[wasm_bindgen(js_name = addBookmark)]
    pub fn add_bookmark(&self, name: String) -> Result<JsValue, JsValue> {
        use crate::word::references::bookmarks::WordBookmarks;
        self.run_word_session("word_add_bookmark", move |session| {
            session.add_bookmark(&name)
        })
    }

    /// 脚注と文末脚注 ▸ 変換 on every note: `footnotesToEndnotes`,
    /// `endnotesToFootnotes` or `swap`.
    #[wasm_bindgen(js_name = convertAllNotes)]
    pub fn convert_all_notes(&self, conversion: String) -> Result<JsValue, JsValue> {
        let conversion = match conversion.as_str() {
            "footnotesToEndnotes" => NoteConversion::FootnotesToEndnotes,
            "endnotesToFootnotes" => NoteConversion::EndnotesToFootnotes,
            "swap" => NoteConversion::Swap,
            other => {
                return Err(JsValue::from_str(&format!(
                    "unknown note conversion {other}"
                )))
            }
        };
        self.run_word_session("word_convert_all_notes", move |session| {
            session.convert_all_notes(conversion)
        })
    }

    /// 目次 with Word's dialog options, at the caret:
    /// `options` names `TocOptions` fields in camelCase (`outlineMin`,
    /// `outlineMax`, `hyperlinks`, `hidePageNumbers`, `customStyleLevels`,
    /// `captionLabel` for a 図表目次, …) over Word's defaults. `outlineMax: 0`
    /// takes no outline levels, only `customStyleLevels`' styles, which can
    /// so skip a heading level. `leader` is
    /// `dot`, `hyphen`, `underscore`, `middleDot` or `none`.
    #[wasm_bindgen(js_name = insertTableOfContentsWithOptions)]
    pub fn insert_table_of_contents_with_options(
        &self,
        options: JsValue,
        leader: Option<String>,
    ) -> Result<JsValue, JsValue> {
        let options = toc_options(options)?;
        let leader = leader_of(leader);
        self.insert_toc_at_caret(options, leader)
    }

    /// The 目次 gallery: `automatic1` (自動作成の目次 1, headed 内容),
    /// `automatic2` (自動作成の目次 2, headed 目次) or `manual`
    /// (手動作成目次), at the caret or in the place of the gallery table the
    /// document has. In a content control as Word's; one undo step.
    #[wasm_bindgen(js_name = insertBuiltInTableOfContents)]
    pub fn insert_built_in_table_of_contents(&self, kind: String) -> Result<JsValue, JsValue> {
        let kind = match kind.as_str() {
            "automatic1" => BuiltInToc::Automatic1,
            "automatic2" => BuiltInToc::Automatic2,
            "manual" => BuiltInToc::Manual,
            _ => {
                return Err(JsValue::from_str(
                    "a built-in table of contents is 'automatic1', 'automatic2' or 'manual'",
                ))
            }
        };
        let caret = self.current_selection().normalized().0.paragraph;
        self.run_toc_session("insert_table_of_contents", Some(caret), move |session| {
            session.insert_built_in_toc(kind)
        })
    }

    /// 目次の更新 of table `index`, or, for `undefined`, the one at the
    /// caret, else the first: made again from the headings, or, with
    /// `page_numbers_only`, its page numbers alone. A gallery table keeps
    /// its content control and heading. One undo step; an error when there
    /// is no such table, it is locked, or it is a 手動作成目次.
    #[wasm_bindgen(js_name = updateTableOfContentsAt)]
    pub fn update_table_of_contents_at(
        &self,
        index: Option<usize>,
        page_numbers_only: bool,
    ) -> Result<JsValue, JsValue> {
        let caret = self.current_selection().normalized().0.paragraph;
        self.run_toc_session("update_table_of_contents", Some(caret), move |session| {
            let index = index
                .or_else(|| session.toc_to_update())
                .ok_or_else(|| toc::nothing_to_update(session.word_document()).to_string())?;
            session.update_toc_at(index, page_numbers_only)?;
            Ok(Some(index))
        })
    }

    /// 目次の削除: takes out table `index`, or, for `undefined`, the one at
    /// the caret, else the first — a gallery table with its content control
    /// and heading, a 手動作成目次 among them. One undo step.
    #[wasm_bindgen(js_name = removeTableOfContents)]
    pub fn remove_table_of_contents(&self, index: Option<usize>) -> Result<JsValue, JsValue> {
        if !self.document_commands_allowed() {
            return Ok(JsValue::NULL);
        }
        let caret = self.current_selection().normalized().0.paragraph;
        let payload =
            self.run_word_session_at("remove_table_of_contents", Some(caret), move |session| {
                session.remove_toc(index)
            })?;
        self.complete_layout()?;
        Ok(payload)
    }

    /// Whether `removeTableOfContents` has a table to take out.
    #[wasm_bindgen(js_name = hasTableOfContents)]
    pub fn has_table_of_contents(&self) -> Result<bool, JsValue> {
        self.prepare_field_xml()?;
        Ok(self
            .state
            .borrow()
            .word_doc
            .as_ref()
            .is_some_and(WordDocument::has_table_of_contents))
    }

    /// The document's tables of contents and figures, in order, then its
    /// 手動作成目次 tables (`hasField: false`). Each one's `index` is what
    /// the update, replace and remove calls take.
    #[wasm_bindgen(js_name = tablesOfContents)]
    pub fn tables_of_contents(&self) -> Result<JsValue, JsValue> {
        self.prepare_field_xml()?;
        let caret = self.current_selection().focus.paragraph;
        let state = self.state.borrow();
        let Some(document) = state.word_doc.as_ref() else {
            return Ok(json_js(&Vec::<TableOfContentsJs>::new()));
        };
        let at_caret = document.table_of_contents_at(caret);
        let mut tables: Vec<TableOfContentsJs> = document
            .tables_of_contents()
            .into_iter()
            .enumerate()
            .map(|(index, block)| {
                let options = document.toc_options(&block);
                TableOfContentsJs {
                    index,
                    start: block.start,
                    end: block.end,
                    contains_caret: at_caret == Some(index),
                    built_in: document.is_built_in_table_of_contents(&block),
                    has_field: true,
                    table_of_figures: options.caption_label.is_some(),
                    leader: document.toc_leader(&block),
                    options,
                    instruction: block.instruction,
                }
            })
            .collect();
        let fields = tables.len();
        let at_caret = document.manual_table_of_contents_at(caret);
        tables.extend(
            document
                .manual_tables_of_contents()
                .into_iter()
                .enumerate()
                .map(|(index, table)| TableOfContentsJs {
                    index: fields + index,
                    start: table.start,
                    end: table.end,
                    instruction: table.instruction,
                    contains_caret: at_caret == Some(index),
                    built_in: true,
                    has_field: false,
                    table_of_figures: false,
                    options: TocOptions::headings(1, 3),
                    leader: "dot".to_string(),
                }),
        );
        Ok(json_js(&tables))
    }

    /// Rebuilds table of contents `index` with new options (目次 ▸ 変更).
    #[wasm_bindgen(js_name = replaceTableOfContents)]
    pub fn replace_table_of_contents(
        &self,
        index: usize,
        options: JsValue,
        leader: Option<String>,
    ) -> Result<JsValue, JsValue> {
        let options = toc_options(options)?;
        let leader = leader_of(leader);
        if !self.document_commands_allowed() {
            return Ok(JsValue::NULL);
        }
        // The repaint keeps the table's page in view.
        let at = self
            .state
            .borrow()
            .word_doc
            .as_ref()
            .and_then(|document| document.tables_of_contents().get(index).map(|b| b.start));
        self.run_toc_session("replace_table_of_contents", at, move |session| {
            session.build_toc("replace_table_of_contents", Some(index), options, leader)
        })
    }

    /// 手動作成目次: a 目次 heading and `lines` (`{ level, text, page }`) to
    /// type over after the caret's paragraph — set as generated contents
    /// are, but not a field.
    #[wasm_bindgen(js_name = insertManualTableOfContents)]
    pub fn insert_manual_table_of_contents(
        &self,
        heading: String,
        lines: JsValue,
        leader: Option<String>,
    ) -> Result<JsValue, JsValue> {
        let lines: Vec<ManualTocLineJs> = serde_wasm_bindgen::from_value(lines)
            .map_err(|error| JsValue::from_str(&format!("invalid TOC lines: {error}")))?;
        if lines.iter().any(|line| !(1..=9).contains(&line.level)) {
            return Err(JsValue::from_str("TOC levels run from 1 to 9"));
        }
        let lines: Vec<(u8, String, String)> = lines
            .into_iter()
            .map(|line| (line.level, line.text, line.page))
            .collect();
        let leader = leader_of(leader);
        let (start, _) = self.current_selection().normalized();
        let after = start.paragraph;
        self.apply_document_command(move |_| {
            Box::new(SnapshotEditCommand::new(
                "insert_manual_table_of_contents",
                move |document| {
                    document
                        .insert_manual_table_of_contents(after, &heading, &lines, &leader)
                        .map(|_| ())
                },
            ))
        })
    }

    /// The 文献目録 style (`APA`, `MLA`, `SIST02`, …); `null` without sources.
    #[wasm_bindgen(js_name = bibliographyStyle)]
    pub fn bibliography_style(&self) -> Option<String> {
        self.state
            .borrow()
            .word_doc
            .as_ref()
            .and_then(WordDocument::bibliography_style)
    }

    /// Sets the 文献目録 style: `name` as Word lists it and the style file
    /// Word selects (`\APASixthEditionOfficeOnline.xsl`, …).
    #[wasm_bindgen(js_name = setBibliographyStyle)]
    pub fn set_bibliography_style(
        &self,
        name: String,
        selected_style: String,
    ) -> Result<JsValue, JsValue> {
        self.apply_document_command(move |_| {
            Box::new(crate::word::references::citations::set_style_command(
                name,
                selected_style,
            ))
        })
    }

    /// 資料文献の管理 ▸ 削除: keeps sources that are cited in the document.
    #[wasm_bindgen(js_name = removeCitationSource)]
    pub fn remove_citation_source(&self, tag: String) -> Result<JsValue, JsValue> {
        self.apply_document_command(move |_| {
            Box::new(crate::word::references::citations::delete_source_command(
                tag,
            ))
        })
    }

    /// 資料文献の管理 ▸ 編集: updates the source and its live references.
    #[wasm_bindgen(js_name = replaceCitationSource)]
    pub fn replace_citation_source(
        &self,
        tag: String,
        source: JsValue,
    ) -> Result<JsValue, JsValue> {
        let source: CitationSourceInfo = serde_wasm_bindgen::from_value(source)
            .map_err(|error| JsValue::from_str(&format!("invalid citation source: {error}")))?;
        self.apply_document_command(move |_| {
            Box::new(crate::word::references::citations::edit_source_command(
                tag, source,
            ))
        })
    }

    /// The document variables (`w:docVars`) DOCVARIABLE fields read.
    #[wasm_bindgen(js_name = documentVariables)]
    pub fn document_variables(&self) -> JsValue {
        let state = self.state.borrow();
        let variables: Vec<DocumentVariableJs> = state
            .word_doc
            .as_ref()
            .map(fields::document_variables)
            .unwrap_or_default()
            .into_iter()
            .map(|(name, value)| DocumentVariableJs { name, value })
            .collect();
        json_js(&variables)
    }

    /// Replaces the document variables (`[{ name, value }]`).
    #[wasm_bindgen(js_name = setDocumentVariables)]
    pub fn set_document_variables(&self, variables: JsValue) -> Result<JsValue, JsValue> {
        let variables: Vec<DocumentVariableJs> = serde_wasm_bindgen::from_value(variables)
            .map_err(|error| JsValue::from_str(&format!("invalid document variables: {error}")))?;
        if variables
            .iter()
            .any(|variable| variable.name.trim().is_empty())
        {
            return Err(JsValue::from_str("a document variable needs a name"));
        }
        let variables: Vec<(String, String)> = variables
            .into_iter()
            .map(|variable| (variable.name, variable.value))
            .collect();
        self.apply_document_command(move |_| Box::new(FieldCommand::variables(variables)))
    }

    /// ⌥F9: shows every field's code (`true`) or every result (`false`).
    #[wasm_bindgen(js_name = setFieldCodesShown)]
    pub fn set_field_codes_shown(&self, all: bool) -> Result<JsValue, JsValue> {
        self.show_field_code_view(FieldCodeView {
            all,
            ..FieldCodeView::default()
        })
    }

    /// ⇧F9: toggles the fields the selection touches between code and
    /// result.
    #[wasm_bindgen(js_name = toggleFieldCodesAtSelection)]
    pub fn toggle_field_codes_at_selection(&self) -> Result<JsValue, JsValue> {
        self.prepare_field_xml()?;
        let selection = self.current_selection();
        let view = {
            let state = self.state.borrow();
            let Some(document) = state.word_doc.as_ref() else {
                return Ok(JsValue::NULL);
            };
            let mut view = state.field_code_view.clone();
            for id in fields::field_toggle_ids(document, selection) {
                if !view.toggled.remove(&id) {
                    view.toggled.insert(id);
                }
            }
            view
        };
        self.show_field_code_view(view)
    }

    /// Whether every field shows its code (⌥F9 is on).
    #[wasm_bindgen(js_name = fieldCodesShown)]
    pub fn field_codes_shown(&self) -> bool {
        self.state.borrow().field_code_view.all
    }
}
