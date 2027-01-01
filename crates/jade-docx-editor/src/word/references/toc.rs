//! 目次 beyond the default: the 目次 dialog — page numbers shown and
//! right-aligned, the tab leader, the levels, styles mapped to levels,
//! links — the 図表目次 for a caption label, the 手動作成目次 to type over,
//! and 目次の更新 of the whole table or its page numbers only.

use std::cell::Cell;
use std::collections::HashMap;
use std::rc::Rc;

use jade_selection::{SelectionRange, TextPosition};

use super::edit_document;
use crate::commands::document_edit::DocumentEditCommand;
use crate::commands::Command;
use crate::document::{RunFieldKind, TocOptions};
use crate::word::{WordFormatting, WordSession};
use crate::word_document::{BuiltInToc, FieldBlock, WordDocument};

/// タブ リーダー.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TabLeader {
    None,
    Dots,
    Dashes,
    Underline,
}

impl TabLeader {
    pub const ALL: [TabLeader; 4] = [
        TabLeader::None,
        TabLeader::Dots,
        TabLeader::Dashes,
        TabLeader::Underline,
    ];

    /// `w:tab/@w:leader`.
    pub fn token(self) -> &'static str {
        match self {
            TabLeader::None => "none",
            TabLeader::Dots => "dot",
            TabLeader::Dashes => "hyphen",
            TabLeader::Underline => "underscore",
        }
    }

    pub fn from_token(token: &str) -> Self {
        match token {
            "none" => TabLeader::None,
            "hyphen" => TabLeader::Dashes,
            "underscore" => TabLeader::Underline,
            _ => TabLeader::Dots,
        }
    }

    /// What the list shows.
    pub fn sample(self) -> &'static str {
        match self {
            TabLeader::None => "(なし)",
            TabLeader::Dots => "........",
            TabLeader::Dashes => "--------",
            TabLeader::Underline => "________",
        }
    }
}

/// What the dialog builds.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TocKind {
    /// 目次: from headings (and styles mapped to levels).
    Contents,
    /// 図表目次: from the captions of a label, or every caption.
    Figures {
        label: String,
        /// ラベルと番号を含める.
        include_label: bool,
    },
}

/// The 目次 / 図表目次 dialog.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TocDialog {
    pub kind: TocKind,
    /// ページ番号を表示する.
    pub show_page_numbers: bool,
    /// ページ番号を右揃えにする.
    pub right_align: bool,
    pub leader: TabLeader,
    /// ハイパーリンクを使う.
    pub hyperlinks: bool,
    /// アウトライン レベル: 1 to this.
    pub levels: u8,
    /// オプション: the paragraph styles and the level each gives, `None`
    /// for none: (style id, its name, level).
    pub styles: Vec<(String, String, Option<u8>)>,
    /// アウトライン レベル: paragraphs' own outline levels count too.
    pub outline_levels: bool,
    /// The table the dialog was opened on, which OK replaces.
    pub replacing: Option<usize>,
}

impl TocDialog {
    /// The engine's options for the dialog.
    pub fn options(&self) -> TocOptions {
        let mut options = TocOptions {
            outline_min: 1,
            outline_max: self.levels.clamp(1, 9),
            hyperlinks: self.hyperlinks,
            hide_page_numbers: !self.show_page_numbers,
            page_number_separator: (self.show_page_numbers && !self.right_align)
                .then(|| " ".to_string()),
            use_applied_outline_levels: self.outline_levels,
            custom_style_levels: self
                .styles
                .iter()
                .filter(|(id, name, level)| level.is_some() && builtin_level(id, name) != *level)
                .filter_map(|(id, _, level)| level.map(|level| (id.clone(), level)))
                .collect(),
            ..TocOptions::default()
        };
        if let TocKind::Figures {
            label,
            include_label,
        } = &self.kind
        {
            options.caption_label = Some(label.clone());
            options.omit_caption_label_and_number = !include_label;
            options.custom_style_levels.clear();
            options.use_applied_outline_levels = false;
        }
        options
    }

    /// The preview's lines: (level, text, page).
    pub fn preview(&self) -> Vec<(u8, String, &'static str)> {
        match &self.kind {
            TocKind::Contents => (1..=self.levels.min(3))
                .map(|level| {
                    (
                        level,
                        format!("見出し {level}"),
                        ["1", "3", "5"][level as usize - 1],
                    )
                })
                .collect(),
            TocKind::Figures {
                label,
                include_label,
            } => (1..=3)
                .map(|number| {
                    let text = if *include_label {
                        format!("{label} {number}: テキスト")
                    } else {
                        "テキスト".to_string()
                    };
                    (1, text, ["1", "3", "5"][number - 1])
                })
                .collect(),
        }
    }
}

/// The level a built-in heading style has by itself, by its id or name
/// (`Heading2`, `heading 2`, `見出し 2`).
fn builtin_level(id: &str, name: &str) -> Option<u8> {
    [id, name].into_iter().find_map(|value| {
        let normalized: String = value
            .chars()
            .filter(|ch| !ch.is_whitespace())
            .flat_map(char::to_lowercase)
            .collect();
        normalized
            .strip_prefix("heading")
            .or_else(|| normalized.strip_prefix("見出し"))?
            .parse()
            .ok()
    })
}

/// Whether a `TOC` instruction builds a table of figures (`\\c` or `\\a`).
pub fn is_table_of_figures(instruction: &str) -> bool {
    crate::document::parse_toc_switches(instruction)
        .caption_label
        .is_some()
}

/// Tables of contents over every session.
pub trait WordToc: WordSession {
    /// The table of contents (or figures) a paragraph is in, by its order.
    fn toc_at(&self, paragraph: usize) -> Option<usize> {
        self.word_document().table_of_contents_at(paragraph)
    }

    /// The table 目次の更新 updates: the one at the caret, else the first. A
    /// 手動作成目次 has nothing to update, and the caret in one names no
    /// other table.
    fn toc_to_update(&self) -> Option<usize> {
        let caret = self.selection_range().map(|range| range.focus.paragraph);
        if caret.is_some_and(|paragraph| {
            self.word_document()
                .manual_table_of_contents_at(paragraph)
                .is_some()
        }) {
            return None;
        }
        caret
            .and_then(|paragraph| self.toc_at(paragraph))
            .or_else(|| (!self.word_document().tables_of_contents().is_empty()).then_some(0))
    }

    /// The 目次 dialog: the caret's table's settings when it is in one,
    /// Word's defaults otherwise.
    fn toc_dialog(&self, figures: Option<&str>) -> TocDialog {
        let document = self.word_document();
        let contents = document.tables_of_contents();
        let replacing = self
            .selection_range()
            .and_then(|range| self.toc_at(range.focus.paragraph))
            .filter(|&index| {
                let is_figures = crate::document::parse_toc_switches(&contents[index].instruction)
                    .caption_label
                    .is_some();
                is_figures == figures.is_some()
            });
        let current = replacing.map(|index| {
            (
                crate::document::parse_toc_switches(&contents[index].instruction),
                document.toc_leader(&contents[index]),
            )
        });
        let styles = self
            .paragraph_styles()
            .into_iter()
            .map(|style| {
                let level = builtin_level(&style.id, &style.name);
                (style.id, style.name, level)
            })
            .collect();
        let mut dialog = TocDialog {
            kind: match figures {
                Some(label) => TocKind::Figures {
                    label: label.to_string(),
                    include_label: true,
                },
                None => TocKind::Contents,
            },
            show_page_numbers: true,
            right_align: true,
            leader: TabLeader::Dots,
            hyperlinks: true,
            levels: 3,
            styles,
            outline_levels: true,
            replacing,
        };
        if let Some((options, leader)) = current {
            dialog.show_page_numbers = !options.hide_page_numbers;
            dialog.right_align = options.page_number_separator.is_none();
            dialog.leader = TabLeader::from_token(&leader);
            dialog.hyperlinks = options.hyperlinks;
            dialog.levels = options.outline_max.clamp(1, 9);
            dialog.outline_levels = options.use_applied_outline_levels;
            for (style, level) in options.custom_style_levels {
                if let Some(entry) = dialog
                    .styles
                    .iter_mut()
                    .find(|(id, name, _)| id.eq_ignore_ascii_case(&style) || *name == style)
                {
                    entry.2 = Some(level);
                }
            }
            if let (
                TocKind::Figures {
                    label,
                    include_label,
                },
                Some(caption),
            ) = (&mut dialog.kind, options.caption_label)
            {
                *label = caption;
                *include_label = !options.omit_caption_label_and_number;
            }
        }
        dialog
    }

    /// OK: the table built as the dialog says, at the caret or over the
    /// table it was opened on — one undo step ([`Self::build_toc`]).
    fn apply_toc_dialog(&mut self, dialog: &TocDialog) -> Result<(), String> {
        self.build_toc(
            "table_of_contents",
            dialog.replacing,
            dialog.options(),
            dialog.leader.token().to_string(),
        )
        .map(|_| ())
    }

    /// Where 参考資料 puts what it inserts: the start of the selection.
    fn toc_insertion_point(&self) -> TextPosition {
        self.selection_range()
            .map_or(TextPosition::new(0, 0), |range| range.normalized().0)
    }

    /// A table of contents built from `options` with `leader`'s tabs: over
    /// the `replacing`-th table, or at the caret, which then goes after it
    /// — one undo step named `name`. Returns the table's order.
    ///
    /// The entries get the number their heading's page displays with the
    /// table in, as Word writes it: the session lays the document out
    /// through its end, and again with the table
    /// ([`Self::settle_toc_page_numbers`]). An entry whose page the layout
    /// did not reach keeps the number it had (a new table's, the generated
    /// placeholder), as do all in a session without page labels.
    fn build_toc(
        &mut self,
        name: &'static str,
        replacing: Option<usize>,
        options: TocOptions,
        leader: String,
    ) -> Result<Option<usize>, String> {
        let at = self.toc_insertion_point();
        self.edit_toc(name, move |document, selection| match replacing {
            Some(index) => {
                keep_selection_beside(document, selection, index, |document| {
                    document.replace_table_of_contents(index, &options, &leader)
                })?;
                Ok(Some(index))
            }
            None => {
                let (_, caret) = document.insert_table_of_contents_at(at, &options, &leader)?;
                *selection = Some(caret);
                Ok(inserted_before(document, caret))
            }
        })
    }

    /// The 目次 gallery: 自動作成の目次 or 手動作成目次 at the caret, or in
    /// the place of the gallery table the document has. One undo step, with
    /// the page numbers [`Self::build_toc`] gives. Returns the table's
    /// order; `None` for a 手動作成目次, which is no field.
    fn insert_built_in_toc(&mut self, kind: BuiltInToc) -> Result<Option<usize>, String> {
        let at = self.toc_insertion_point();
        self.edit_toc("insert_table_of_contents", move |document, selection| {
            let caret = document.insert_built_in_table_of_contents(at, kind)?;
            *selection = Some(caret);
            Ok(match kind {
                BuiltInToc::Manual => None,
                BuiltInToc::Automatic1 | BuiltInToc::Automatic2 => inserted_before(document, caret),
            })
        })
    }

    /// 目次の削除: the `index`-th table, or the one at the caret, else the
    /// first, with its content control and heading. One undo step.
    fn remove_toc(&mut self, index: Option<usize>) -> Result<(), String> {
        let at = self.toc_insertion_point();
        edit_document(
            self,
            "remove_table_of_contents",
            false,
            move |document, selection| {
                *selection = Some(document.remove_table_of_contents(index, at)?);
                Ok(())
            },
        )
    }

    /// 目次の更新: the table at the caret (or the first) made again, or —
    /// `page_numbers_only` — its page numbers brought up to date with its
    /// entries left as they are. One undo step.
    ///
    /// The session lays the document out through its end first
    /// ([`WordSession::complete_layout`]), and again with the table made
    /// ([`Self::settle_toc_page_numbers`]). Returns how many entries were
    /// left without a page number because their page was still not laid
    /// out (a session that cannot complete its layout): an update that
    /// wrote every number returns 0.
    fn update_toc(&mut self, page_numbers_only: bool) -> Result<usize, String> {
        let index = self
            .toc_to_update()
            .ok_or_else(|| nothing_to_update(self.word_document()).to_string())?;
        self.update_toc_at(index, page_numbers_only)
    }

    /// [`Self::update_toc`] of the `index`-th table of contents (tables of
    /// figures among them). A locked one is an error either way.
    fn update_toc_at(&mut self, index: usize, page_numbers_only: bool) -> Result<usize, String> {
        let document = self.word_document();
        let block = document
            .tables_of_contents()
            .into_iter()
            .nth(index)
            .ok_or_else(|| nothing_to_update(document).to_string())?;
        if document.is_field_block_locked(&block) {
            return Err("the table of contents is locked".to_string());
        }
        if !page_numbers_only {
            let (_, left) =
                self.edit_toc_counting("update_table_of_contents", move |document, selection| {
                    keep_selection_beside(document, selection, index, |document| {
                        document.update_table_of_contents_at(index)
                    })?;
                    Ok(Some(index))
                })?;
            return Ok(left);
        }
        self.complete_layout();
        let (pages, skipped) = self.toc_page_numbers(index);
        edit_document(self, "update_page_numbers", true, move |document, _| {
            document.refresh_toc_page_numbers(index, &pages).map(|_| ())
        })?;
        Ok(skipped)
    }

    /// Runs an edit that makes a table of contents, and returns the table's
    /// order as the edit gives it. Its entries are numbered from the layout
    /// as it was, then settled.
    fn edit_toc(
        &mut self,
        name: &'static str,
        edit: impl Fn(&mut WordDocument, &mut Option<SelectionRange>) -> Result<Option<usize>, String>
            + 'static,
    ) -> Result<Option<usize>, String> {
        self.edit_toc_counting(name, edit).map(|(index, _)| index)
    }

    /// [`Self::edit_toc`], with how many entries no layout gave a number.
    fn edit_toc_counting(
        &mut self,
        name: &'static str,
        edit: impl Fn(&mut WordDocument, &mut Option<SelectionRange>) -> Result<Option<usize>, String>
            + 'static,
    ) -> Result<(Option<usize>, usize), String> {
        self.complete_layout();
        let labels = self.has_page_labels().then(|| self.paragraph_page_labels());
        let made = Rc::new(Cell::new((None, 0)));
        let sink = Rc::clone(&made);
        edit_document(self, name, false, move |document, selection| {
            let paragraphs = document.paragraph_count();
            let previous: Vec<_> = match &labels {
                Some(_) => (0..document.tables_of_contents().len())
                    .map(|index| toc_page_results_at(document, index))
                    .collect(),
                None => Vec::new(),
            };
            let index = edit(document, selection)?;
            sink.set((index, 0));
            if let (Some(labels), Some(index)) = (&labels, index) {
                let previous = previous.into_iter().nth(index).unwrap_or_default();
                let added = document.paragraph_count() as isize - paragraphs as isize;
                let (left, _) =
                    label_rebuilt_toc(document, index, added, &previous, |paragraph| {
                        labels.get(&paragraph).cloned()
                    })?;
                sink.set((Some(index), left));
            }
            Ok(())
        })?;
        let (index, mut left) = made.get();
        if let Some(index) = index {
            if self.settle_toc_page_numbers(&[index])? {
                left = self.toc_page_numbers(index).1;
            }
        }
        Ok((index, left))
    }

    /// Brings tables' page numbers to the layout the document has with the
    /// tables in it: their own length can move the headings to other pages.
    /// Part of the undo step before it. Returns whether the session could:
    /// one that cannot lay out after an edit
    /// ([`WordSession::lay_out_edit`]) leaves them.
    fn settle_toc_page_numbers(&mut self, tables: &[usize]) -> Result<bool, String> {
        // New numbers can only move lines when one gets wider, so the
        // second layout is nearly always the last.
        for _ in 0..MAX_TOC_PASSES {
            if !self.lay_out_edit() {
                return Ok(false);
            }
            let stale: Vec<_> = tables
                .iter()
                .map(|&index| (index, self.stale_toc_page_numbers(index)))
                .filter(|(_, pages)| !pages.is_empty())
                .collect();
            if stale.is_empty() {
                break;
            }
            self.extend_last_edit(refresh_page_numbers(stale))?;
        }
        Ok(true)
    }

    /// The numbers of a table that differ from what the last layout shows.
    fn stale_toc_page_numbers(&self, index: usize) -> HashMap<String, String> {
        if !self.has_page_labels() {
            return HashMap::new();
        }
        let shown = toc_page_results_at(self.word_document(), index);
        let mut pages = self.toc_page_numbers(index).0;
        pages.retain(|name, page| shown.get(name) != Some(page));
        pages
    }

    /// The number each entry of a table refers to, by its bookmark: what
    /// the page its paragraph is on now displays (its section's restart and
    /// format, as Word writes; the physical page without a layout's labels).
    /// With it, how many entries are on a page the layout did not reach.
    fn toc_page_numbers(&self, index: usize) -> (HashMap<String, String>, usize) {
        let document = self.word_document();
        let labelled = self.has_page_labels();
        let mut skipped = 0;
        let mut pages = HashMap::new();
        let Some(block) = document.tables_of_contents().into_iter().nth(index) else {
            return (pages, skipped);
        };
        for (name, paragraph) in toc_page_references(document, &block) {
            let label = match self.paragraph_page(paragraph) {
                Some(page) => match self.page_label(page) {
                    Some(label) => Some(label.text),
                    None if labelled => None,
                    None => Some(page.to_string()),
                },
                None => None,
            };
            match label {
                Some(label) => {
                    pages.insert(name, label);
                }
                None if labelled => skipped += 1,
                None => {}
            }
        }
        (pages, skipped)
    }

    /// The label of the page each laid-out paragraph starts on, by
    /// paragraph index, for the paragraphs on labelled pages.
    fn paragraph_page_labels(&self) -> HashMap<usize, String> {
        let mut by_page: HashMap<usize, Option<String>> = HashMap::new();
        (0..self.word_document().paragraph_count())
            .filter_map(|paragraph| {
                let page = self.paragraph_page(paragraph)?;
                let label = by_page
                    .entry(page)
                    .or_insert_with(|| self.page_label(page).map(|label| label.text))
                    .clone()?;
                Some((paragraph, label))
            })
            .collect()
    }

    /// 手動作成目次: a 目次 heading and lines to type over.
    fn insert_manual_toc(&mut self) -> Result<(), String> {
        self.insert_built_in_toc(BuiltInToc::Manual).map(|_| ())
    }
}

impl<T: WordSession + ?Sized> WordToc for T {}

/// Layouts a table's page numbers may take to settle.
pub(crate) const MAX_TOC_PASSES: usize = 3;

/// Writes page numbers (bookmark → page) into tables of contents, by their
/// order.
pub(crate) fn refresh_page_numbers(
    tables: Vec<(usize, HashMap<String, String>)>,
) -> Box<dyn Command> {
    Box::new(DocumentEditCommand::new(
        "update_page_numbers",
        Box::new(move |document, _| {
            for (index, pages) in &tables {
                document.refresh_toc_page_numbers(*index, pages)?;
            }
            Ok(())
        }),
    ))
}

/// Why there is no table to update.
pub(crate) fn nothing_to_update(document: &WordDocument) -> &'static str {
    if document.manual_tables_of_contents().is_empty() {
        "更新する目次がありません"
    } else {
        "手動作成目次は更新できません"
    }
}

/// The table just inserted before `caret`: the last one that ends above it.
fn inserted_before(document: &WordDocument, caret: SelectionRange) -> Option<usize> {
    let caret = caret.focus.paragraph;
    document
        .tables_of_contents()
        .iter()
        .rposition(|block| block.end < caret || block.end == caret && block.start < caret)
}

/// Keeps a selection where it was around the `index`-th table while `make`
/// makes it again with another number of lines: one after the table moves
/// along, one in its lines goes to its start.
fn keep_selection_beside(
    document: &mut WordDocument,
    selection: &mut Option<SelectionRange>,
    index: usize,
    make: impl FnOnce(&mut WordDocument) -> Result<usize, String>,
) -> Result<(), String> {
    let block = |document: &WordDocument| document.tables_of_contents().into_iter().nth(index);
    let before = block(document);
    let inside = |position: TextPosition| {
        before
            .as_ref()
            .is_some_and(|block| position.paragraph >= block.start)
            && document.table_of_contents_at(position.paragraph) == Some(index)
    };
    let moved = selection.map(|range| (inside(range.anchor), inside(range.focus)));
    make(document)?;
    if let (Some(range), Some((anchor, focus)), Some(before), Some(after)) =
        (selection, moved, before, block(document))
    {
        for (position, inside) in [(&mut range.anchor, anchor), (&mut range.focus, focus)] {
            if inside {
                *position = TextPosition::new(after.start, 0);
            } else if position.paragraph >= before.end {
                position.paragraph = position.paragraph - before.end + after.end;
            }
        }
    }
    Ok(())
}

/// Where a paragraph after a table of contents was made or put in was at the
/// last layout: the table's own lines are new (`None`), and what follows
/// them moved by the paragraphs the edit `added`. The table's last
/// paragraph can be the document's own, holding the field's end alone.
pub(crate) fn paragraph_before_rebuild(
    paragraph: usize,
    after: &FieldBlock,
    added: isize,
) -> Option<usize> {
    if paragraph < after.start {
        Some(paragraph)
    } else if paragraph >= after.end {
        paragraph.checked_add_signed(-added)
    } else {
        None
    }
}

/// Writes the page numbers of the `index`-th table of contents, just made
/// or put in by an edit that `added` paragraphs, from `label_of`: the
/// label, at the last layout, of the page a paragraph (in that layout's
/// numbering) starts on. An entry without a label (a page the layout did
/// not reach) gets its number from `previous` (bookmark → the result the
/// table had, [`toc_page_results_at`]), or stays as generated. Returns
/// how many entries had no label, and how many numbers it changed.
pub(crate) fn label_rebuilt_toc(
    document: &mut WordDocument,
    index: usize,
    added: isize,
    previous: &HashMap<String, String>,
    label_of: impl Fn(usize) -> Option<String>,
) -> Result<(usize, usize), String> {
    let after = document
        .tables_of_contents()
        .into_iter()
        .nth(index)
        .ok_or_else(|| "no table of contents found to update".to_string())?;
    let mut left = 0;
    let mut pages = HashMap::new();
    for (name, paragraph) in toc_page_references(document, &after) {
        match paragraph_before_rebuild(paragraph, &after, added).and_then(&label_of) {
            Some(label) => {
                pages.insert(name, label);
            }
            None => {
                left += 1;
                if let Some(result) = previous.get(&name) {
                    pages.insert(name, result.clone());
                }
            }
        }
    }
    let changed = document.refresh_toc_page_numbers(index, &pages)?;
    Ok((left, changed))
}

/// The page numbers the `index`-th table of contents shows now, by its
/// entries' bookmarks: each page-number PAGEREF's result (not `\p`'s).
pub(crate) fn toc_page_results_at(
    document: &WordDocument,
    index: usize,
) -> HashMap<String, String> {
    let mut results: HashMap<String, String> = HashMap::new();
    let Some(block) = document.tables_of_contents().into_iter().nth(index) else {
        return results;
    };
    for paragraph in block.start..=block.end {
        let Some(entry) = document.paragraph(paragraph) else {
            continue;
        };
        // A result split over formatted runs is one field: the runs share
        // the name and the source field.
        let mut current = None;
        for run in &entry.runs {
            let Some(field) = run.field.as_ref() else {
                current = None;
                continue;
            };
            let RunFieldKind::PageRef {
                name,
                relative_position: false,
                ..
            } = &field.kind
            else {
                current = None;
                continue;
            };
            let key = (name.clone(), field.source_field_id);
            let text = run.saved_result().to_string();
            if current.as_ref() == Some(&key) {
                if let Some(result) = results.get_mut(name) {
                    result.push_str(&text);
                }
            } else {
                results.entry(name.clone()).or_insert(text);
                current = Some(key);
            }
        }
    }
    results
}

/// The table's page-number PAGEREFs (not `\p`, which keeps its saved
/// relative text) and the paragraph each one's bookmark starts in.
fn toc_page_references(document: &WordDocument, block: &FieldBlock) -> Vec<(String, usize)> {
    let mut bookmarks = HashMap::new();
    for bookmark in document.document.iter().flat_map(|model| &model.bookmarks) {
        bookmarks.entry(bookmark.name.as_str()).or_insert(bookmark);
    }
    let live = document.live_bookmark_markers();
    let mut references = Vec::new();
    for paragraph in block.start..=block.end {
        let Some(entry) = document.paragraph(paragraph) else {
            continue;
        };
        for run in &entry.runs {
            let Some(RunFieldKind::PageRef {
                name,
                relative_position: false,
                ..
            }) = run.field.as_ref().map(|field| &field.kind)
            else {
                continue;
            };
            let target = bookmarks
                .get(name.as_str())
                .and_then(|bookmark| document.bookmark_start(bookmark, live.as_ref()));
            if let Some(position) = target {
                references.push((name.clone(), position.paragraph));
            }
        }
    }
    references
}

#[cfg(test)]
mod tests {
    use super::{TabLeader, TocDialog, TocKind};

    fn dialog() -> TocDialog {
        TocDialog {
            kind: TocKind::Contents,
            show_page_numbers: true,
            right_align: true,
            leader: TabLeader::Dots,
            hyperlinks: true,
            levels: 3,
            styles: vec![
                ("1".to_string(), "heading 1".to_string(), Some(1)),
                ("Quote".to_string(), "Quote".to_string(), Some(2)),
            ],
            outline_levels: true,
            replacing: None,
        }
    }

    #[test]
    fn the_dialog_says_which_switches() {
        let options = dialog().options();
        assert_eq!(options.outline_max, 3);
        assert!(options.hyperlinks);
        assert_eq!(options.page_number_separator, None);
        assert_eq!(options.custom_style_levels, [("Quote".to_string(), 2)]);
        let mut left = dialog();
        left.right_align = false;
        assert_eq!(left.options().page_number_separator.as_deref(), Some(" "));
        left.show_page_numbers = false;
        assert!(left.options().hide_page_numbers);
        let mut figures = dialog();
        figures.kind = TocKind::Figures {
            label: "図".to_string(),
            include_label: false,
        };
        let options = figures.options();
        assert_eq!(options.caption_label.as_deref(), Some("図"));
        assert!(options.omit_caption_label_and_number);
        assert!(options.custom_style_levels.is_empty());
    }
}
