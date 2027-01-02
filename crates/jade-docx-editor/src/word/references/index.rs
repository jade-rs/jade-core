//! 索引 and 引用文献一覧: index entries marked with `XE` — main entry,
//! subentry, reading (読み), a cross-reference, the current page or a
//! bookmarked range, bold or italic numbers — and the index built from
//! them (`INDEX \e \h \c \y \z`), in Japanese reading order with あかさたな
//! headings; citations marked with `TA` and the table of authorities built
//! by category (`TOA \h \c \p \e`).

use std::collections::HashMap;

use crate::word_document::{FieldBlock, FieldBlockLine, WordDocument};
use jade_selection::TextPosition;

use super::edit_document;
use super::toc::WordToc;
use crate::word::{Position, WordSession};

pub use crate::index_lines::*;

/// Each laid-out paragraph's page label ([`WordToc::paragraph_page_labels`]),
/// or `None` in a session without labels.
fn page_labels<S: WordSession + ?Sized>(session: &S) -> Option<HashMap<usize, String>> {
    session
        .has_page_labels()
        .then(|| session.paragraph_page_labels())
}

/// The page `paragraph` starts on at the last layout, with its label from
/// `labels` ([`page_labels`]); the physical number when there are none.
/// `None` for a paragraph the layout did not reach, or on a page the
/// layout has no label for.
fn page_at<S: WordSession + ?Sized>(
    session: &S,
    labels: Option<&HashMap<usize, String>>,
    paragraph: usize,
) -> Option<PageAt> {
    let page = session.paragraph_page(paragraph)?;
    let label = match labels {
        Some(labels) => labels.get(&paragraph)?.clone(),
        None => page.to_string(),
    };
    Some((page, label))
}

/// Indexes and tables of authorities over every session.
pub trait WordIndex: WordSession {
    /// Every marked entry, in document order.
    fn index_entries(&self) -> Vec<IndexEntry> {
        field_entries(self.word_document())
    }

    /// 登録: an `XE` field at the end of the selection, one undo step.
    fn mark_index_entry(&mut self, dialog: &MarkEntryDialog) -> Result<(), String> {
        let instruction = dialog.instruction()?;
        let at = self
            .selection_range()
            .map(|range| range.normalized().1)
            .unwrap_or(TextPosition::new(0, 0));
        edit_document(self, "mark_index_entry", true, move |document, _| {
            document
                .insert_inline_field(at, &instruction, "")
                .map(|_| ())
        })
    }

    /// すべて登録: an `XE` after the first occurrence of the main entry's
    /// text in each paragraph, one undo step. Returns how many.
    fn mark_all_index_entries(&mut self, dialog: &MarkEntryDialog) -> Result<usize, String> {
        let instruction = dialog.instruction()?;
        let needle = dialog.main.trim().to_string();
        if needle.is_empty() {
            return Err("登録 (メイン) を入力してください".to_string());
        }
        let document = self.word_document();
        let mut places = Vec::new();
        for paragraph in 0..document.paragraph_count() {
            if !document.is_top_level_body_paragraph_surface(paragraph) {
                continue;
            }
            let Some(model) = document.paragraph(paragraph) else {
                continue;
            };
            let text: String = model.runs.iter().map(|run| run.text.as_str()).collect();
            if let Some(start) = text.find(&needle) {
                places.push(TextPosition::new(paragraph, start + needle.len()));
            }
        }
        let count = places.len();
        if count == 0 {
            return Err("文書に見つかりません".to_string());
        }
        edit_document(self, "mark_all_index_entries", true, move |document, _| {
            // From the end, so earlier places keep their offsets.
            for model in places.iter().rev() {
                let at = document.model_to_rendered_text_position(*model);
                document.insert_inline_field(at, &instruction, "")?;
            }
            Ok(())
        })?;
        Ok(count)
    }

    /// The index's lines as the dialog would build them at the last
    /// layout: each page written as the label its PAGE field displays.
    fn index_preview(&self, dialog: &IndexDialog) -> Vec<FieldBlockLine> {
        let labels = page_labels(self);
        self.index_lines_with(dialog, &self.index_entries(), labels.as_ref())
    }

    /// The index's lines for `entries`, with the pages' labels read once
    /// by the caller ([`page_labels`]).
    fn index_lines_with(
        &self,
        dialog: &IndexDialog,
        entries: &[IndexEntry],
        labels: Option<&HashMap<usize, String>>,
    ) -> Vec<FieldBlockLine> {
        let page_of = |paragraph: usize| page_at(self, labels, paragraph);
        let range_of = |name: &str| self.bookmark_pages(name, labels);
        index_lines(entries, dialog, &page_of, &range_of)
    }

    /// Lays the document out through its end before an index or a table
    /// of authorities reads its pages. A session that cannot finish it
    /// (part of the document stays unlaid, so those pages have no label)
    /// writes nothing: an entry there would lose its page number.
    fn complete_layout_for_pages(&mut self) -> Result<(), String> {
        if self.complete_layout() {
            Ok(())
        } else {
            Err("ページのレイアウトが完了していないため、ページ番号を取得できません".to_string())
        }
    }

    /// A bookmark's first and last pages, with their labels from `labels`
    /// (see [`page_at`]).
    fn bookmark_pages(
        &self,
        name: &str,
        labels: Option<&HashMap<usize, String>>,
    ) -> Option<(PageAt, PageAt)> {
        let document = self.word_document();
        let start = document.bookmark_position(name)?;
        let end = document.bookmark_end_position(name).unwrap_or(start);
        Some((
            page_at(self, labels, start.paragraph)?,
            page_at(self, labels, end.paragraph)?,
        ))
    }

    /// 索引の挿入, after the caret's paragraph, one undo step. The session
    /// lays the document out through its end first
    /// ([`Self::complete_layout_for_pages`]), so an entry past a lazy or
    /// bounded layout gets its page; one that cannot inserts nothing.
    fn insert_index(&mut self, dialog: &IndexDialog) -> Result<(), String> {
        let entries = self.index_entries();
        if entries.is_empty() {
            return Err("索引項目が登録されていません".to_string());
        }
        self.complete_layout_for_pages()?;
        let labels = page_labels(self);
        let lines = self.index_lines_with(dialog, &entries, labels.as_ref());
        if lines.is_empty() {
            return Err("索引項目が登録されていません".to_string());
        }
        let instruction = dialog.instruction();
        let columns = dialog.columns.max(1);
        let after = self
            .selection_range()
            .map(|range| range.normalized().1.paragraph)
            .unwrap_or(0);
        edit_document(self, "insert_index", false, move |document, selection| {
            // In columns, the index gets a continuous section of its own,
            // made first: the field's paragraphs are written as they are,
            // and a break inserted beside them later would write them again
            // from the model, which has no field in it.
            let (after, section_end) = if columns > 1 {
                let after = document.paragraph_for_sections_after(after)?;
                (after, Some(open_section(document, after)?))
            } else {
                (after, None)
            };
            let caret = document.insert_field_block(after, &instruction, &lines)?;
            *selection = Some(caret);
            if let Some(index) = section_end {
                set_columns(document, index, columns)?;
            }
            Ok(())
        })
    }

    /// 索引の更新: every index built again under its own instruction, the
    /// layout completed first as [`Self::insert_index`]: a session that
    /// cannot complete it leaves every index as it is.
    fn update_indexes(&mut self) -> Result<usize, String> {
        let blocks: Vec<_> = self
            .word_document()
            .field_blocks()
            .into_iter()
            .filter(|block| block.name() == "INDEX")
            .collect();
        if blocks.is_empty() {
            return Err("更新する索引がありません".to_string());
        }
        let rebuilt = self.rebuilt_blocks(blocks)?;
        let count = rebuilt.len();
        edit_document(self, "update_index", true, move |document, _| {
            for (block, lines) in rebuilt.iter().rev() {
                document.replace_field_block(block, &block.instruction, lines)?;
            }
            Ok(())
        })?;
        Ok(count)
    }

    /// Each block with its lines at the current layout; one whose
    /// instruction the generator does not know, or with nothing marked for
    /// it, is left out.
    fn rebuilt_blocks(
        &mut self,
        blocks: Vec<FieldBlock>,
    ) -> Result<Vec<(FieldBlock, Vec<FieldBlockLine>)>, String> {
        self.complete_layout_for_pages()?;
        let labels = page_labels(self);
        let document = self.word_document();
        let japanese = document.uses_japanese_styles();
        let page_of = |paragraph: usize| page_at(self, labels.as_ref(), paragraph);
        Ok(blocks
            .into_iter()
            .filter_map(|block| {
                let lines = generated_lines(document, &block.instruction, japanese, &page_of)?;
                Some((block, lines))
            })
            .collect())
    }

    /// 引用文の登録: a `TA` field at the end of the selection.
    fn mark_citation(&mut self, dialog: &MarkCitationDialog) -> Result<(), String> {
        let instruction = dialog.instruction()?;
        let at = self
            .selection_range()
            .map(|range| range.normalized().1)
            .unwrap_or(TextPosition::new(0, 0));
        edit_document(self, "mark_citation", true, move |document, _| {
            document
                .insert_inline_field(at, &instruction, "")
                .map(|_| ())
        })
    }

    /// 引用文献一覧の挿入: a `TOA` field per category, one undo step, the
    /// layout completed first as [`Self::insert_index`].
    fn insert_table_of_authorities(&mut self, dialog: &AuthoritiesDialog) -> Result<(), String> {
        let entries = authority_entries(self.word_document());
        if entries.is_empty() {
            return Err("引用文が登録されていません".to_string());
        }
        self.complete_layout_for_pages()?;
        let categories: Vec<u8> = match dialog.category {
            Some(category) => vec![category],
            None => {
                let mut categories: Vec<u8> = entries.iter().map(|entry| entry.category).collect();
                categories.sort_unstable();
                categories.dedup();
                categories
            }
        };
        let labels = page_labels(self);
        let page_of = |paragraph: usize| page_at(self, labels.as_ref(), paragraph);
        let blocks: Vec<(String, Vec<FieldBlockLine>)> = categories
            .iter()
            .map(|category| {
                let mut instruction = format!("TOA \\h \\c \"{category}\"");
                if dialog.passim {
                    instruction.push_str(" \\p");
                }
                (
                    instruction,
                    authorities_lines(&entries, *category, dialog, &page_of),
                )
            })
            .collect();
        let after = self
            .selection_range()
            .map(|range| range.normalized().1.paragraph)
            .unwrap_or(0);
        edit_document(
            self,
            "insert_table_of_authorities",
            false,
            move |document, selection| {
                let mut anchor = after;
                for (instruction, lines) in &blocks {
                    let caret = document.insert_field_block(anchor, instruction, lines)?;
                    anchor = caret.focus.paragraph;
                    *selection = Some(caret);
                }
                Ok(())
            },
        )
    }

    /// 引用文献一覧の更新: each table built again under its instruction,
    /// the layout completed first as [`Self::update_indexes`].
    fn update_tables_of_authorities(&mut self) -> Result<usize, String> {
        let blocks: Vec<_> = self
            .word_document()
            .field_blocks()
            .into_iter()
            .filter(|block| block.name() == "TOA")
            .collect();
        if blocks.is_empty() {
            return Err("更新する引用文献一覧がありません".to_string());
        }
        let rebuilt = self.rebuilt_blocks(blocks)?;
        let count = rebuilt.len();
        edit_document(
            self,
            "update_table_of_authorities",
            true,
            move |document, _| {
                for (block, lines) in rebuilt.iter().rev() {
                    document.replace_field_block(block, &block.instruction, lines)?;
                }
                Ok(())
            },
        )?;
        Ok(count)
    }

    /// The caret's place, as the dialogs report where things went.
    fn caret_position(&self) -> Position {
        self.selection_range()
            .map(|range| (range.focus.paragraph, range.focus.offset))
            .unwrap_or((0, 0))
    }
}

impl<T: WordSession + ?Sized> WordIndex for T {}

/// Opens a continuous section after paragraph `after`, empty but for the
/// paragraph whose mark ends it: what goes in after `after` lands in it.
fn open_section(document: &mut WordDocument, after: usize) -> Result<usize, String> {
    use crate::word_document::SectionBreakType;
    let end = document
        .paragraph(after)
        .map(|paragraph| paragraph.runs.iter().map(|run| run.text.len()).sum())
        .unwrap_or(0);
    let caret = document.rendered_paragraph_len(after);
    let index = document.insert_recorded_section_break_at(
        after,
        end,
        Some(caret),
        SectionBreakType::Continuous,
    )?;
    let last =
        document.insert_recorded_section_break_at(index, 0, None, SectionBreakType::Continuous)?;
    document.clear_paragraph_formatting(index);
    // It ends with the mark that was there before.
    document.recording_paragraph_formats(|document| document.clear_paragraph_formatting(last));
    Ok(index)
}

/// Lays the section holding paragraph `paragraph` out in `columns`
/// columns, as Word lays an index out.
fn set_columns(document: &mut WordDocument, paragraph: usize, columns: u8) -> Result<(), String> {
    use jade_docx_headless_api::{
        HeadlessCommand, HeadlessEditRequest, HeadlessSectionColumns, HeadlessSectionLayoutPatch,
        HeadlessSectionScope,
    };
    let section = document
        .section_index_for_paragraph(paragraph)
        .ok_or_else(|| "the index's section is unavailable".to_string())?;
    let request = HeadlessEditRequest {
        commands: vec![HeadlessCommand::SetSectionLayout {
            scope: HeadlessSectionScope::Index { index: section },
            patch: Box::new(HeadlessSectionLayoutPatch {
                columns: Some(HeadlessSectionColumns {
                    count: u32::from(columns),
                    space: 21.0,
                    equal_width: true,
                    separator: false,
                    columns: Vec::new(),
                }),
                ..HeadlessSectionLayoutPatch::default()
            }),
        }],
    };
    crate::headless_api::apply_headless_commands_to_document(document, &request)
        .map(|_| ())
        .map_err(|error| format!("{error:?}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(main: &str, sub: Option<&str>, reading: Option<&str>, paragraph: usize) -> IndexEntry {
        IndexEntry {
            main: main.to_string(),
            sub: sub.map(str::to_string),
            main_reading: reading.map(str::to_string),
            sub_reading: None,
            see: None,
            range: None,
            bold: false,
            italic: false,
            identifier: None,
            paragraph,
        }
    }

    #[test]
    fn the_mark_entry_dialog_writes_its_switches() {
        let mut dialog = MarkEntryDialog::for_text("契約");
        dialog.main_reading = "けいやく".to_string();
        dialog.sub = "解除".to_string();
        dialog.bold = true;
        assert_eq!(
            dialog.instruction().unwrap(),
            r#"XE "契約:解除" \y "けいやく" \b"#
        );
        dialog.reference = EntryReference::CrossReference("→ 合意".to_string());
        let parsed = parse_entry(&dialog.instruction().unwrap(), 4).unwrap();
        assert_eq!(parsed.sub.as_deref(), Some("解除"));
        assert_eq!(parsed.see.as_deref(), Some("→ 合意"));
        assert_eq!(parsed.main_reading.as_deref(), Some("けいやく"));
        assert!(parsed.bold);
    }

    #[test]
    fn japanese_entries_sort_by_reading_under_their_rows() {
        let entries = vec![
            entry("契約", None, Some("けいやく"), 1),
            entry("秘密", None, Some("ひみつ"), 2),
            entry("情報", None, Some("じょうほう"), 3),
            entry("契約", Some("解除"), None, 5),
            entry("API", None, None, 4),
        ];
        let dialog = IndexDialog::default();
        let lines = index_lines(
            &entries,
            &dialog,
            &|paragraph| Some((paragraph, paragraph.to_string())),
            &|_| None,
        );
        let texts: Vec<&str> = lines.iter().map(|line| line.text.as_str()).collect();
        assert_eq!(
            texts,
            ["A", "API", "か", "契約", "解除", "さ", "情報", "は", "秘密"]
        );
        assert_eq!(lines[3].page.as_deref(), Some("1"));
        assert_eq!(lines[4].page.as_deref(), Some("5"));
        assert_eq!(heading_of("ぱん", IndexLanguage::Japanese), "は");
        assert_eq!(heading_of("ゆめ", IndexLanguage::Japanese), "や");
    }

    #[test]
    fn page_ranges_and_cross_references() {
        let mut ranged = entry("期間", None, Some("きかん"), 1);
        ranged.range = Some("Term".to_string());
        let mut see = entry("期限", None, Some("きげん"), 2);
        see.see = Some("→ 期間".to_string());
        let lines = index_lines(
            &[ranged, see],
            &IndexDialog {
                headings: false,
                ..IndexDialog::default()
            },
            &|paragraph| Some((paragraph, paragraph.to_string())),
            &|_| Some(((3, "3".to_string()), (5, "5".to_string()))),
        );
        assert_eq!(lines[0].page.as_deref(), Some("3–5"));
        assert_eq!(lines[1].page.as_deref(), Some("→ 期間"));
        let run_in = index_lines(
            &[
                entry("契約", None, None, 1),
                entry("契約", Some("解除"), None, 2),
            ],
            &IndexDialog {
                layout: IndexLayout::RunIn,
                headings: false,
                ..IndexDialog::default()
            },
            &|paragraph| Some((paragraph, paragraph.to_string())),
            &|_| None,
        );
        assert_eq!(run_in[0].text, "契約, 1: 解除, 2");
    }

    /// Physical pages 1 and 3 both show "1" after a restart: two
    /// references, written in physical order, as the TOA and F9 count them.
    #[test]
    fn the_same_label_on_two_physical_pages_is_two_references() {
        let labels = |paragraph: usize| match paragraph {
            1 => Some((1, "1".to_string())),
            2 => Some((2, "i".to_string())),
            _ => Some((3, "1".to_string())),
        };
        let entries = [
            entry("A", None, None, 3),
            entry("A", None, None, 1),
            entry("A", None, None, 2),
            entry("A", None, None, 1),
        ];
        let dialog = IndexDialog {
            headings: false,
            ..IndexDialog::default()
        };
        let lines = index_lines(&entries, &dialog, &labels, &|_| None);
        assert_eq!(lines[0].page.as_deref(), Some("1, i, 1"));
    }

    #[test]
    fn the_index_instruction_round_trips() {
        let dialog = IndexDialog::default();
        assert_eq!(
            dialog.instruction(),
            "INDEX \\h \"あ\" \\c \"2\" \\y \\z \"1041\""
        );
        let back = dialog_from_instruction(&dialog.instruction());
        assert_eq!(back.columns, 2);
        assert_eq!(back.language, IndexLanguage::Japanese);
        assert!(back.headings);
    }

    #[test]
    fn authorities_list_by_category_with_passim() {
        let dialog = MarkCitationDialog {
            long: "最判平成元年1月1日".to_string(),
            short: "平成元年判決".to_string(),
            category: 1,
        };
        let marked = parse_authority(&dialog.instruction().unwrap(), 1).unwrap();
        assert_eq!(marked.short.as_deref(), Some("平成元年判決"));
        let mut entries = vec![marked];
        for paragraph in 2..7 {
            entries.push(AuthorityEntry {
                long: None,
                short: Some("平成元年判決".to_string()),
                category: 1,
                paragraph,
            });
        }
        let lines = authorities_lines(&entries, 1, &AuthoritiesDialog::default(), &|p| {
            Some((p, p.to_string()))
        });
        assert_eq!(lines[0].text, "判例");
        assert_eq!(lines[1].text, "最判平成元年1月1日");
        assert_eq!(lines[1].page.as_deref(), Some("前掲"));
        let lines = authorities_lines(
            &entries,
            1,
            &AuthoritiesDialog {
                passim: false,
                ..AuthoritiesDialog::default()
            },
            &|p| Some((p, p.to_string())),
        );
        assert_eq!(lines[1].page.as_deref(), Some("1, 2, 3, 4, 5, 6"));
    }
}
