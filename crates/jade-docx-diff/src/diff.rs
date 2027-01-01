//! 段落 → 表 → 行 → 文字 の 4 段で比べる。
//!
//! どの段でも「先に対応を付けてから中身を比べる」形は同じで、対応付けは
//! [`jade_diff_align`] に任せる。内容が一致するものを錨として固定し、隙間だけ
//! 総当たりするので、長い文書でも現実的な時間で終わる。

use diff_support::{MAX_LCS_CELLS, trimmed_lcs_diff};
use jade_diff_align::{
    Pairing, Ruri30m, Step, lcs_diff, pair_with_anchors, ruri_paragraph_score, similarity,
};
use serde::Serialize;
use std::hash::Hash;

use crate::ir::{BlockIr, CellIr, DocumentIr, ParagraphIr, RowIr, TableIr, normalize};

/// 出力 JSON の契約バージョン。
pub const DIFF_SCHEMA_VERSION: u32 = 1;

#[derive(Debug, Clone)]
pub struct DiffOptions {
    /// 段落同士を同じ段落とみなす最小スコア。
    pub paragraph_match_score: f64,
    /// 表の行同士を同じ行とみなす最小スコア。
    pub row_match_score: f64,
    /// 1 区間あたりに許す総当たりの組数。
    pub max_pairwise: usize,
}

impl Default for DiffOptions {
    fn default() -> Self {
        Self {
            paragraph_match_score: 0.34,
            row_match_score: 0.34,
            max_pairwise: 40_000,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    Added,
    Removed,
    Modified,
    Moved,
    Unchanged,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ChangeKind {
    Added,
    Removed,
    Changed,
    Moved,
    Unchanged,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SegmentKind {
    Equal,
    Insert,
    Delete,
}

#[derive(Debug, Clone, Serialize)]
pub struct Segment {
    pub kind: SegmentKind,
    pub text: String,
}

/// 本文の並びに現れるものの差分 1 件。
#[derive(Debug, Clone, Serialize)]
#[serde(tag = "block", rename_all = "snake_case")]
pub enum BlockChange {
    Paragraph(ParagraphChange),
    Table(TableChange),
}

impl BlockChange {
    pub fn kind(&self) -> ChangeKind {
        match self {
            BlockChange::Paragraph(change) => change.kind,
            BlockChange::Table(change) => change.kind,
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct ParagraphChange {
    pub kind: ChangeKind,
    pub old_index: Option<usize>,
    pub new_index: Option<usize>,
    pub old_text: Option<String>,
    pub new_text: Option<String>,
    /// 番号を付けない本文。画面上の段落と突き合わせるのはこちら。
    ///
    /// `old_text` / `new_text` は箇条書きの番号を含む。番号は numbering.xml から
    /// 組み立てられるもので文書の中に run として存在しないため、描画されている
    /// 段落に装飾を重ねたい側が使えるのは番号なしのほうになる。
    pub old_body_text: Option<String>,
    pub new_body_text: Option<String>,
    /// `w14:paraId` が一致したことで対応が付いたか。
    ///
    /// 一致していれば Word 上で同じ段落だと言い切れる。文面が大きく変わって
    /// いても対応は確かなので、画面でもそう見せられる。
    pub matched_by_para_id: bool,
    /// 位置だけが動いたか。
    pub moved: bool,
    /// 変更履歴が残ったままの段落か (どちらかの側で)。
    pub has_tracked_changes: bool,
    /// `changed` のときだけ入る文字単位の内訳。
    pub segments: Vec<Segment>,
}

impl ParagraphChange {
    /// 箇条書きの番号を除いた、本文だけの内訳。
    ///
    /// `segments` は番号込みの `old_text` / `new_text` の内訳。番号は文書の中に
    /// 文字として無いので、本文を組み直す側がそのまま使うと番号を書き込んで
    /// しまう。片側だけが番号だった文字は、もう片側だけの文字として残す。
    pub fn body_segments(&self) -> Vec<Segment> {
        let prefix = |text: &Option<String>, body: &Option<String>| match (text, body) {
            (Some(text), Some(body)) => text.chars().count().saturating_sub(body.chars().count()),
            _ => 0,
        };
        let mut old_prefix = prefix(&self.old_text, &self.old_body_text);
        let mut new_prefix = prefix(&self.new_text, &self.new_body_text);
        if old_prefix == 0 && new_prefix == 0 {
            return self.segments.clone();
        }

        let mut out: Vec<Segment> = Vec::new();
        for segment in &self.segments {
            for ch in segment.text.chars() {
                let on_old = segment.kind != SegmentKind::Insert;
                let on_new = segment.kind != SegmentKind::Delete;
                let skip_old = on_old && old_prefix > 0;
                let skip_new = on_new && new_prefix > 0;
                old_prefix -= usize::from(skip_old);
                new_prefix -= usize::from(skip_new);
                let kind = match (on_old && !skip_old, on_new && !skip_new) {
                    (true, true) => SegmentKind::Equal,
                    (true, false) => SegmentKind::Delete,
                    (false, true) => SegmentKind::Insert,
                    (false, false) => continue,
                };
                match out.last_mut() {
                    Some(last) if last.kind == kind => last.text.push(ch),
                    _ => out.push(Segment {
                        kind,
                        text: ch.to_string(),
                    }),
                }
            }
        }
        out
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct TableChange {
    pub kind: ChangeKind,
    pub old_index: Option<usize>,
    pub new_index: Option<usize>,
    pub moved: bool,
    pub rows: Vec<RowChange>,
}

#[derive(Debug, Clone, Serialize)]
pub struct RowChange {
    pub kind: ChangeKind,
    pub old_index: Option<usize>,
    pub new_index: Option<usize>,
    pub moved: bool,
    pub cells: Vec<CellChange>,
}

impl RowChange {
    /// 両側にある行で、セルの数が違うか。
    pub fn cells_differ(&self) -> bool {
        self.kind == ChangeKind::Changed
            && self
                .cells
                .iter()
                .any(|cell| matches!(cell.kind, ChangeKind::Added | ChangeKind::Removed))
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct CellChange {
    pub kind: ChangeKind,
    pub old_index: Option<usize>,
    pub new_index: Option<usize>,
    /// セルの中身。表の入れ子もここに入る。
    pub blocks: Vec<BlockChange>,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct DiffSummary {
    pub paragraphs_added: usize,
    pub paragraphs_removed: usize,
    pub paragraphs_changed: usize,
    pub paragraphs_moved: usize,
    pub tables_added: usize,
    pub tables_removed: usize,
    pub table_rows_added: usize,
    pub table_rows_removed: usize,
    pub table_rows_changed: usize,
}

/// 結果を読むときに知っておくべきこと。
#[derive(Debug, Clone, Default, Serialize)]
pub struct Diagnostics {
    pub old_paragraphs: usize,
    pub new_paragraphs: usize,
    /// `w14:paraId` を持つ段落の数。少ないと対応付けは本文頼りになる。
    pub old_paragraphs_with_para_id: usize,
    pub new_paragraphs_with_para_id: usize,
    /// 変更履歴が残ったままの段落の数。
    ///
    /// 比較は履歴を反映した後 (accept 後) の本文で行う。履歴が残っていると
    /// 画面に見えている文字と違うものを比べることになるので、断っておく。
    pub old_paragraphs_with_tracked_changes: usize,
    pub new_paragraphs_with_tracked_changes: usize,
}

impl Diagnostics {
    /// paraId がほとんど無い文書か。
    ///
    /// Word 以外が書き出した docx では paraId が振られないことがある。その場合
    /// 対応付けは本文の一致と類似度だけが頼りになる。
    pub fn para_ids_missing(&self) -> bool {
        let old_missing =
            self.old_paragraphs > 0 && self.old_paragraphs_with_para_id * 2 < self.old_paragraphs;
        let new_missing =
            self.new_paragraphs > 0 && self.new_paragraphs_with_para_id * 2 < self.new_paragraphs;
        old_missing || new_missing
    }

    /// 変更履歴が残っているか。
    pub fn has_tracked_changes(&self) -> bool {
        self.old_paragraphs_with_tracked_changes > 0 || self.new_paragraphs_with_tracked_changes > 0
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct DocumentDiff {
    pub schema_version: u32,
    pub old_file: String,
    pub new_file: String,
    pub summary: DiffSummary,
    pub diagnostics: Diagnostics,
    pub blocks: Vec<BlockChange>,
}

impl DocumentDiff {
    pub fn has_changes(&self) -> bool {
        self.blocks
            .iter()
            .any(|block| block.kind() != ChangeKind::Unchanged)
    }
}

/// 2 つの docx を比較する。
pub fn diff_documents(
    old_file: &str,
    new_file: &str,
    old: &DocumentIr,
    new: &DocumentIr,
    options: &DiffOptions,
) -> DocumentDiff {
    diff_documents_with_embeddings(old_file, new_file, old, new, options, &Ruri30m::default())
}

/// Compare documents with ruri-30m assistance for changed Japanese text.
pub fn diff_documents_with_ruri(
    old_file: &str,
    new_file: &str,
    old: &DocumentIr,
    new: &DocumentIr,
    options: &DiffOptions,
) -> anyhow::Result<DocumentDiff> {
    let embeddings = Ruri30m::load(alignment_texts(old), alignment_texts(new))?;
    Ok(diff_documents_with_embeddings(
        old_file,
        new_file,
        old,
        new,
        options,
        &embeddings,
    ))
}

fn alignment_texts(document: &DocumentIr) -> Vec<String> {
    fn collect(blocks: &[BlockIr], out: &mut Vec<String>) {
        for block in blocks {
            out.push(normalize(&block.text()));
            if let BlockIr::Table(table) = block {
                for row in &table.rows {
                    out.push(normalize(&row.text()));
                    for cell in &row.cells {
                        collect(&cell.blocks, out);
                    }
                }
            }
        }
    }

    let mut texts = Vec::new();
    collect(&document.blocks, &mut texts);
    texts
}

fn diff_documents_with_embeddings(
    old_file: &str,
    new_file: &str,
    old: &DocumentIr,
    new: &DocumentIr,
    options: &DiffOptions,
    embeddings: &Ruri30m,
) -> DocumentDiff {
    let blocks = diff_blocks(&old.blocks, &new.blocks, options, embeddings);

    let mut summary = DiffSummary::default();
    for block in &blocks {
        accumulate(&mut summary, block);
    }

    let mut diagnostics = Diagnostics::default();
    collect_diagnostics(&old.blocks, &mut diagnostics, true);
    collect_diagnostics(&new.blocks, &mut diagnostics, false);

    DocumentDiff {
        schema_version: DIFF_SCHEMA_VERSION,
        old_file: old_file.to_string(),
        new_file: new_file.to_string(),
        summary,
        diagnostics,
        blocks,
    }
}

/// 本文の並びを対応付けて比べる。表の中のセルからも呼ばれる。
fn diff_blocks(
    old: &[BlockIr],
    new: &[BlockIr],
    options: &DiffOptions,
    embeddings: &Ruri30m,
) -> Vec<BlockChange> {
    let old_keys: Vec<_> = old.iter().map(anchor_key).collect();
    let new_keys: Vec<_> = new.iter().map(anchor_key).collect();

    let mut pairings = pair_with_anchors(
        &old_keys,
        &new_keys,
        options.paragraph_match_score,
        options.max_pairwise,
        |i, j| block_score(&old[i], &new[j], embeddings),
    );
    recover_moves(&mut pairings, &old_keys, &new_keys, old, new);

    // 並べ替えは `old` / `new` の中の位置で行う。段落と表は別々の通し番号を
    // 持つので、番号で並べると表が段落を追い越して先頭に集まる。
    let mut out: Vec<(Option<usize>, Option<usize>, BlockChange)> = Vec::new();
    for pairing in &pairings {
        out.push(match *pairing {
            Pairing::Matched {
                old: o,
                new: n,
                moved,
            } => {
                let change = diff_block(&old[o], &new[n], moved, options, embeddings);
                (Some(o), Some(n), change)
            }
            Pairing::Removed(o) => (Some(o), None, one_sided_block(&old[o], true)),
            Pairing::Added(n) => (None, Some(n), one_sided_block(&new[n], false)),
        });
    }

    // 新しいほうの並びで見せる。消えたものは旧の並びで直前だった位置の後ろへ。
    out.sort_by_key(|(_, new, _)| new.unwrap_or(usize::MAX));
    reposition_removed(
        &mut out,
        |(_, new, _)| new.is_none(),
        |(old, _, _)| old.map_or(0, |old| old + 1),
    );
    out.into_iter().map(|(_, _, change)| change).collect()
}

/// 順番が入れ替わっただけのものを拾い直す。
///
/// 錨は順序を保てるものしか選べないので、後ろへ動かした段落は錨から外れて
/// 「消えた + 生えた」に割れる。鍵が同じまま位置だけ変わっているなら、それは
/// 移動として報告したい。段落 1 つを章の末尾へ送るのはよくある直し方で、
/// 追加と削除として出すと差分の量が実際の倍に見える。
fn recover_moves<K: Hash + Eq>(
    pairings: &mut Vec<Pairing>,
    old_keys: &[K],
    new_keys: &[K],
    old: &[BlockIr],
    new: &[BlockIr],
) {
    use std::collections::{HashMap, VecDeque};

    let mut removed: HashMap<&K, VecDeque<usize>> = HashMap::new();
    for pairing in pairings.iter() {
        if let Pairing::Removed(index) = *pairing {
            if !is_moveable(&old[index]) {
                continue;
            }
            removed
                .entry(&old_keys[index])
                .or_default()
                .push_back(index);
        }
    }
    if removed.is_empty() {
        return;
    }

    let mut paired: HashMap<usize, usize> = HashMap::new();
    for pairing in pairings.iter() {
        let Pairing::Added(new_index) = *pairing else {
            continue;
        };
        if !is_moveable(&new[new_index]) {
            continue;
        }
        // 同じ鍵が複数残っているときは出現順に組ませる。
        if let Some(candidates) = removed.get_mut(&new_keys[new_index])
            && let Some(old_index) = candidates.pop_front()
        {
            paired.insert(old_index, new_index);
        }
    }
    if paired.is_empty() {
        return;
    }

    let moved_new: std::collections::HashSet<usize> = paired.values().copied().collect();
    pairings.retain(|pairing| !matches!(pairing, Pairing::Added(n) if moved_new.contains(n)));
    for pairing in pairings.iter_mut() {
        if let Pairing::Removed(old_index) = *pairing
            && let Some(new_index) = paired.get(&old_index)
        {
            *pairing = Pairing::Matched {
                old: old_index,
                new: *new_index,
                moved: true,
            };
        }
    }
}

/// 移動として拾い直してよいものか。
///
/// 空の段落は文書のあちこちにあり、どれとどれが同じものだったのかを決める
/// 手掛かりがない (Word はコピー & ペーストで paraId ごと複製するので、
/// 識別子も当てにならない)。読み手にとっても、空行が動いたという報告に
/// 価値はない。中身のあるものだけを移動として扱う。
fn is_moveable(block: &BlockIr) -> bool {
    let text = match block {
        BlockIr::Paragraph(paragraph) => &paragraph.text,
        BlockIr::Table(table) => &table.signature(),
    };
    is_moveable_text(text)
}

/// 移動として報告する値のある本文か。
fn is_moveable_text(text: &str) -> bool {
    normalize(text).chars().count() >= 2
}

/// 錨に使う鍵。
///
/// paraId があればそれを最優先にする。Word が振る識別子なので、同じ文書から
/// 派生した 2 つのファイルでは、直していない段落がこれで一発で揃う。無いとき
/// (Word 以外が書き出した docx など) は正規化した本文で代える。
#[derive(Debug, PartialEq, Eq, Hash)]
enum AnchorKey<'a> {
    ParagraphId(&'a str),
    ParagraphText(String),
    Table(String),
}

fn anchor_key(block: &BlockIr) -> AnchorKey<'_> {
    match block {
        BlockIr::Paragraph(paragraph) => match &paragraph.para_id {
            Some(para_id) => AnchorKey::ParagraphId(para_id),
            None => AnchorKey::ParagraphText(normalize(&paragraph.text)),
        },
        BlockIr::Table(table) => AnchorKey::Table(normalize(&table.signature())),
    }
}

/// 文字列の似ぐあい。0.0 〜 1.0。
///
/// 長い文には文字 bigram の Dice 係数がよく効くが、短い文では bigram の数が
/// 足りずに破綻する。「第3回」と「第4回」は共通の bigram が 1 つも無いので
/// 0.0 になってしまう。表のセルはこの長さのものばかりなので、短いときは
/// 文字単位の一致数 (LCS) で測り直す。
fn lexical_score(old: &str, new: &str) -> f64 {
    const SHORT: usize = 8;

    let dice = similarity(old, new);
    let old_chars: Vec<char> = old.chars().filter(|c| !c.is_whitespace()).collect();
    let new_chars: Vec<char> = new.chars().filter(|c| !c.is_whitespace()).collect();
    if old_chars.len() > SHORT && new_chars.len() > SHORT {
        return dice;
    }
    if old_chars.is_empty() && new_chars.is_empty() {
        return 1.0;
    }
    if old_chars.is_empty() || new_chars.is_empty() {
        return 0.0;
    }

    let common = lcs_diff(&old_chars, &new_chars)
        .iter()
        .filter(|step| matches!(step, Step::Equal(..)))
        .count();
    let ratio = 2.0 * common as f64 / (old_chars.len() + new_chars.len()) as f64;
    ratio.max(dice)
}

fn score_table_text(old: &str, new: &str, embeddings: &Ruri30m) -> f64 {
    lexical_score(old, new).max(embeddings.score(old, new))
}

/// 錨で決まらなかった隙間を埋めるためのスコア。
fn block_score(old: &BlockIr, new: &BlockIr, embeddings: &Ruri30m) -> f64 {
    match (old, new) {
        (BlockIr::Paragraph(a), BlockIr::Paragraph(b)) => {
            // paraId が一致するなら、文面がどれだけ変わっていても同じ段落。
            // 全面的に書き直された条文がここで拾える。
            if let (Some(old_id), Some(new_id)) = (&a.para_id, &b.para_id)
                && old_id == new_id
            {
                return 1.0;
            }
            let old = normalize(&a.text);
            let new = normalize(&b.text);
            ruri_paragraph_score(
                embeddings.get(&old),
                embeddings.get(&new),
                lexical_score(&old, &new),
            )
        }
        (BlockIr::Table(a), BlockIr::Table(b)) => {
            score_table_text(&normalize(&a.text()), &normalize(&b.text()), embeddings)
        }
        // 段落と表は別物。
        _ => 0.0,
    }
}

fn diff_block(
    old: &BlockIr,
    new: &BlockIr,
    moved: bool,
    options: &DiffOptions,
    embeddings: &Ruri30m,
) -> BlockChange {
    match (old, new) {
        (BlockIr::Paragraph(a), BlockIr::Paragraph(b)) => {
            BlockChange::Paragraph(diff_paragraph(a, b, moved))
        }
        (BlockIr::Table(a), BlockIr::Table(b)) => {
            BlockChange::Table(diff_table(a, b, moved, options, embeddings))
        }
        // 対応付けが段落と表を組ませることはない (スコアが 0)。念のため
        // 片側ずつに割っておく。
        _ => one_sided_block(new, false),
    }
}

fn diff_paragraph(old: &ParagraphIr, new: &ParagraphIr, moved: bool) -> ParagraphChange {
    let matched_by_para_id = match (&old.para_id, &new.para_id) {
        (Some(old_id), Some(new_id)) => old_id == new_id,
        _ => false,
    };
    let text_changed = old.text != new.text;

    ParagraphChange {
        kind: if text_changed {
            ChangeKind::Changed
        } else if moved && is_moveable_text(&new.text) {
            // 空行が動いたという報告に読み手の得るものはない。対応付けの
            // 途中でも並び替えは起きるので、報告するところで落とす。
            ChangeKind::Moved
        } else {
            ChangeKind::Unchanged
        },
        old_index: Some(old.index),
        new_index: Some(new.index),
        old_text: Some(old.text.clone()),
        new_text: Some(new.text.clone()),
        old_body_text: Some(old.body_text.clone()),
        new_body_text: Some(new.body_text.clone()),
        matched_by_para_id,
        moved,
        has_tracked_changes: old.has_tracked_changes() || new.has_tracked_changes(),
        segments: if text_changed {
            segment_text(&old.text, &new.text)
        } else {
            Vec::new()
        },
    }
}

fn diff_table(
    old: &TableIr,
    new: &TableIr,
    moved: bool,
    options: &DiffOptions,
    embeddings: &Ruri30m,
) -> TableChange {
    let old_keys: Vec<String> = old.rows.iter().map(row_key).collect();
    let new_keys: Vec<String> = new.rows.iter().map(row_key).collect();

    let pairings = pair_with_anchors(
        &old_keys,
        &new_keys,
        options.row_match_score,
        options.max_pairwise,
        |i, j| {
            score_table_text(
                &normalize(&old.rows[i].text()),
                &normalize(&new.rows[j].text()),
                embeddings,
            )
        },
    );

    let mut rows: Vec<RowChange> = Vec::new();
    for pairing in &pairings {
        match *pairing {
            Pairing::Matched {
                old: o,
                new: n,
                moved,
            } => rows.push(diff_row(
                &old.rows[o],
                &new.rows[n],
                moved,
                options,
                embeddings,
            )),
            Pairing::Removed(o) => rows.push(one_sided_row(&old.rows[o], true)),
            Pairing::Added(n) => rows.push(one_sided_row(&new.rows[n], false)),
        }
    }
    // 消えた行は末尾ではなく、旧の表で直前だった行の後ろに見せる。
    rows.sort_by_key(|row| row.new_index.unwrap_or(usize::MAX));
    reposition_removed(
        &mut rows,
        |row| row.new_index.is_none(),
        |row| row.old_index.unwrap_or(0),
    );

    let changed = rows.iter().any(|row| row.kind != ChangeKind::Unchanged);
    TableChange {
        kind: if changed {
            ChangeKind::Changed
        } else if moved {
            ChangeKind::Moved
        } else {
            ChangeKind::Unchanged
        },
        old_index: Some(old.index),
        new_index: Some(new.index),
        moved,
        rows,
    }
}

/// 行の錨。行全体の本文で見る。
///
/// jade の新旧対照表は 1 列目だけで行を見分けているが、1 列目が同じで 2 列目
/// だけ違う行が並ぶ表 (「第1条 | 内容」のような対照表そのもの) では取り違える。
/// 行全体を使い、それで決まらないぶんは類似度に任せる。
fn row_key(row: &RowIr) -> String {
    format!("r:{}", normalize(&row.text()))
}

fn diff_row(
    old: &RowIr,
    new: &RowIr,
    moved: bool,
    options: &DiffOptions,
    embeddings: &Ruri30m,
) -> RowChange {
    // セルは位置で突き合わせる。列の並びは表の形そのものなので、内容で
    // 入れ替えると見た目と対応しなくなる。
    let width = old.cells.len().max(new.cells.len());
    let mut cells: Vec<CellChange> = Vec::new();
    for index in 0..width {
        let old_cell = old.cells.get(index);
        let new_cell = new.cells.get(index);
        cells.push(match (old_cell, new_cell) {
            (Some(a), Some(b)) => diff_cell(a, b, options, embeddings),
            (Some(a), None) => one_sided_cell(a, true),
            (None, Some(b)) => one_sided_cell(b, false),
            (None, None) => unreachable!("width はどちらかの長さ"),
        });
    }

    let changed = cells.iter().any(|cell| cell.kind != ChangeKind::Unchanged);
    RowChange {
        kind: if changed {
            ChangeKind::Changed
        } else if moved {
            ChangeKind::Moved
        } else {
            ChangeKind::Unchanged
        },
        old_index: Some(old.index),
        new_index: Some(new.index),
        moved,
        cells,
    }
}

fn diff_cell(
    old: &CellIr,
    new: &CellIr,
    options: &DiffOptions,
    embeddings: &Ruri30m,
) -> CellChange {
    let blocks = diff_blocks(&old.blocks, &new.blocks, options, embeddings);
    let changed = blocks
        .iter()
        .any(|block| block.kind() != ChangeKind::Unchanged);
    CellChange {
        kind: if changed {
            ChangeKind::Changed
        } else {
            ChangeKind::Unchanged
        },
        old_index: Some(old.index),
        new_index: Some(new.index),
        blocks,
    }
}

/// 動いたものを「元の位置で消えた」と「移った先で入った」に分ける。
///
/// 変更履歴には位置だけの変更が無い。分けずに組み立てると、動いた段落は
/// 印の無いまま新の位置に出て、すべて却下しても旧の並びに戻らない。
pub fn split_moves(blocks: &mut Vec<BlockChange>) {
    for block in std::mem::take(blocks) {
        match block {
            BlockChange::Paragraph(change) if change.moved => {
                let side = |removed: bool| {
                    let text = |text: &Option<String>, on: bool| text.clone().filter(|_| on);
                    BlockChange::Paragraph(ParagraphChange {
                        kind: one_sided_kind(removed),
                        old_index: change.old_index.filter(|_| removed),
                        new_index: change.new_index.filter(|_| !removed),
                        old_text: text(&change.old_text, removed),
                        new_text: text(&change.new_text, !removed),
                        old_body_text: text(&change.old_body_text, removed),
                        new_body_text: text(&change.new_body_text, !removed),
                        moved: false,
                        segments: Vec::new(),
                        ..change.clone()
                    })
                };
                blocks.extend([side(true), side(false)]);
            }
            BlockChange::Table(change) if change.moved => {
                blocks.extend([true, false].map(|removed| {
                    let rows = change.rows.iter();
                    BlockChange::Table(TableChange {
                        kind: one_sided_kind(removed),
                        old_index: change.old_index.filter(|_| removed),
                        new_index: change.new_index.filter(|_| !removed),
                        moved: false,
                        rows: rows.filter_map(|row| side_of_row(row, removed)).collect(),
                    })
                }));
            }
            BlockChange::Table(mut change) => {
                for mut row in std::mem::take(&mut change.rows) {
                    if row.moved {
                        let sides = [true, false].map(|removed| side_of_row(&row, removed));
                        change.rows.extend(sides.into_iter().flatten());
                        // 入れ替わっただけの行しか無くても、表は変わっている。
                        if change.kind == ChangeKind::Unchanged {
                            change.kind = ChangeKind::Changed;
                        }
                        continue;
                    }
                    for cell in &mut row.cells {
                        split_moves(&mut cell.blocks);
                    }
                    change.rows.push(row);
                }
                blocks.push(BlockChange::Table(change));
            }
            block => blocks.push(block),
        }
    }
}

fn one_sided_kind(removed: bool) -> ChangeKind {
    if removed {
        ChangeKind::Removed
    } else {
        ChangeKind::Added
    }
}

/// 行の、旧または新の側だけ。中身の内訳は行ごと印を付けるので要らない。
fn side_of_row(row: &RowChange, removed: bool) -> Option<RowChange> {
    let index = if removed {
        row.old_index
    } else {
        row.new_index
    };
    index.map(|_| RowChange {
        kind: one_sided_kind(removed),
        old_index: row.old_index.filter(|_| removed),
        new_index: row.new_index.filter(|_| !removed),
        moved: false,
        cells: Vec::new(),
    })
}

fn one_sided_block(block: &BlockIr, removed: bool) -> BlockChange {
    let kind = if removed {
        ChangeKind::Removed
    } else {
        ChangeKind::Added
    };
    match block {
        BlockIr::Paragraph(paragraph) => BlockChange::Paragraph(ParagraphChange {
            kind,
            old_index: removed.then_some(paragraph.index),
            new_index: (!removed).then_some(paragraph.index),
            old_text: removed.then(|| paragraph.text.clone()),
            new_text: (!removed).then(|| paragraph.text.clone()),
            old_body_text: removed.then(|| paragraph.body_text.clone()),
            new_body_text: (!removed).then(|| paragraph.body_text.clone()),
            matched_by_para_id: false,
            moved: false,
            has_tracked_changes: paragraph.has_tracked_changes(),
            segments: Vec::new(),
        }),
        BlockIr::Table(table) => BlockChange::Table(TableChange {
            kind,
            old_index: removed.then_some(table.index),
            new_index: (!removed).then_some(table.index),
            moved: false,
            rows: table
                .rows
                .iter()
                .map(|row| one_sided_row(row, removed))
                .collect(),
        }),
    }
}

fn one_sided_row(row: &RowIr, removed: bool) -> RowChange {
    RowChange {
        kind: if removed {
            ChangeKind::Removed
        } else {
            ChangeKind::Added
        },
        old_index: removed.then_some(row.index),
        new_index: (!removed).then_some(row.index),
        moved: false,
        cells: row
            .cells
            .iter()
            .map(|cell| one_sided_cell(cell, removed))
            .collect(),
    }
}

fn one_sided_cell(cell: &CellIr, removed: bool) -> CellChange {
    CellChange {
        kind: if removed {
            ChangeKind::Removed
        } else {
            ChangeKind::Added
        },
        old_index: removed.then_some(cell.index),
        new_index: (!removed).then_some(cell.index),
        blocks: cell
            .blocks
            .iter()
            .map(|block| one_sided_block(block, removed))
            .collect(),
    }
}

/// 消えたものを、旧の並びで直前だった位置の後ろへ戻す。
///
/// 置き場所は「自分より後ろの旧の番号を持つ、最初の残っているもの」の前。
/// 消えたものを番号順に見れば、この位置は戻ることがないので 1 回なめれば済む。
fn reposition_removed<T>(
    items: &mut Vec<T>,
    is_removed: impl Fn(&T) -> bool,
    old_order: impl Fn(&T) -> usize,
) {
    let (mut removed, kept): (Vec<T>, Vec<T>) = items.drain(..).partition(is_removed);
    removed.sort_by_key(&old_order);

    let mut removed = removed.into_iter().peekable();
    for item in kept {
        let order = old_order(&item);
        while let Some(before) = removed.next_if(|candidate| old_order(candidate) < order) {
            items.push(before);
        }
        items.push(item);
    }
    items.extend(removed);
}

/// 文字列の編集手順。
///
/// 共通の接頭辞だけを先に落とす。`lcs_diff` は先頭が一致する限り必ず `Equal` を
/// 取るので、接頭辞を落としても結果は変わらない。接尾辞は落とさない: 同じ長さの
/// 並べ方が複数あるとき、接尾辞を先に固定すると `lcs_diff` と違う並べ方になりうる。
/// 残りが LCS の表 ([`MAX_LCS_CELLS`]) に収まるなら従来どおり [`lcs_diff`] で解き、
/// 収まらないときだけ、接尾辞の除去と Myers 法・上限付きの表を備えた
/// `trimmed_lcs_diff` に回す。
fn char_steps(old: &[char], new: &[char]) -> Vec<Step> {
    let prefix = old.iter().zip(new).take_while(|(a, b)| a == b).count();
    let (old_rest, new_rest) = (&old[prefix..], &new[prefix..]);

    let rest = if old_rest.len().saturating_mul(new_rest.len()) <= MAX_LCS_CELLS {
        lcs_diff(old_rest, new_rest)
    } else {
        trimmed_lcs_diff(old_rest, new_rest)
    };

    let mut out = Vec::with_capacity(prefix + rest.len());
    out.extend((0..prefix).map(|index| Step::Equal(index, index)));
    out.extend(rest.into_iter().map(|step| match step {
        Step::Equal(o, n) => Step::Equal(prefix + o, prefix + n),
        Step::Removed(o) => Step::Removed(prefix + o),
        Step::Added(n) => Step::Added(prefix + n),
    }));
    out
}

/// 文字単位の内訳。日本語には単語境界が無いので文字で見る。
pub fn segment_text(old: &str, new: &str) -> Vec<Segment> {
    let old_chars: Vec<char> = old.chars().collect();
    let new_chars: Vec<char> = new.chars().collect();
    let steps = char_steps(&old_chars, &new_chars);

    let mut out: Vec<Segment> = Vec::new();
    for step in steps {
        let (kind, ch) = match step {
            Step::Equal(o, _) => (SegmentKind::Equal, old_chars[o]),
            Step::Removed(o) => (SegmentKind::Delete, old_chars[o]),
            Step::Added(n) => (SegmentKind::Insert, new_chars[n]),
        };
        match out.last_mut() {
            Some(last) if last.kind == kind => last.text.push(ch),
            _ => out.push(Segment {
                kind,
                text: ch.to_string(),
            }),
        }
    }
    out
}

fn accumulate(summary: &mut DiffSummary, block: &BlockChange) {
    match block {
        BlockChange::Paragraph(change) => match change.kind {
            ChangeKind::Added => summary.paragraphs_added += 1,
            ChangeKind::Removed => summary.paragraphs_removed += 1,
            ChangeKind::Changed => summary.paragraphs_changed += 1,
            ChangeKind::Moved => summary.paragraphs_moved += 1,
            ChangeKind::Unchanged => {}
        },
        BlockChange::Table(change) => {
            match change.kind {
                ChangeKind::Added => {
                    // まるごと足された表の中身は数えない。「表 1 つ追加」で
                    // 済む話を行の数まで並べると、どれだけ直したのかが
                    // 読み取れなくなる。中身は明細に入っている。
                    summary.tables_added += 1;
                    return;
                }
                ChangeKind::Removed => {
                    summary.tables_removed += 1;
                    return;
                }
                _ => {}
            }
            for row in &change.rows {
                match row.kind {
                    ChangeKind::Added => summary.table_rows_added += 1,
                    ChangeKind::Removed => summary.table_rows_removed += 1,
                    // 入れ子の表が変わっただけの行は数えない。内側の行を
                    // すでに数えているので、外側まで足すと 1 箇所の直しが
                    // 2 行の変更に見える。
                    ChangeKind::Changed if changed_outside_nested_tables(row) => {
                        summary.table_rows_changed += 1
                    }
                    _ => {}
                }
                if row.kind == ChangeKind::Added || row.kind == ChangeKind::Removed {
                    continue;
                }
                for cell in &row.cells {
                    for inner in &cell.blocks {
                        accumulate(summary, inner);
                    }
                }
            }
        }
    }
}

/// その行そのものが変わったか (入れ子の表の中だけの変更を除く)。
fn changed_outside_nested_tables(row: &RowChange) -> bool {
    row.cells.iter().any(|cell| {
        cell.kind != ChangeKind::Unchanged
            && cell.blocks.iter().any(|block| match block {
                BlockChange::Paragraph(change) => change.kind != ChangeKind::Unchanged,
                // 表そのものが増減したなら、それはこの行の変更。
                BlockChange::Table(change) => {
                    matches!(change.kind, ChangeKind::Added | ChangeKind::Removed)
                }
            })
    })
}

fn collect_diagnostics(blocks: &[BlockIr], diagnostics: &mut Diagnostics, old_side: bool) {
    for block in blocks {
        match block {
            BlockIr::Paragraph(paragraph) => {
                if old_side {
                    diagnostics.old_paragraphs += 1;
                    if paragraph.para_id.is_some() {
                        diagnostics.old_paragraphs_with_para_id += 1;
                    }
                    if paragraph.has_tracked_changes() {
                        diagnostics.old_paragraphs_with_tracked_changes += 1;
                    }
                } else {
                    diagnostics.new_paragraphs += 1;
                    if paragraph.para_id.is_some() {
                        diagnostics.new_paragraphs_with_para_id += 1;
                    }
                    if paragraph.has_tracked_changes() {
                        diagnostics.new_paragraphs_with_tracked_changes += 1;
                    }
                }
            }
            BlockIr::Table(table) => {
                for row in &table.rows {
                    for cell in &row.cells {
                        collect_diagnostics(&cell.blocks, diagnostics, old_side);
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn segments(old: &str, new: &str) -> Vec<(SegmentKind, String)> {
        segment_text(old, new)
            .into_iter()
            .map(|segment| (segment.kind, segment.text))
            .collect()
    }

    /// 変更前の実装 (全体を `lcs_diff` に渡す) をそのまま残した基準。
    fn reference_segments(old: &str, new: &str) -> Vec<(SegmentKind, String)> {
        let old_chars: Vec<char> = old.chars().collect();
        let new_chars: Vec<char> = new.chars().collect();
        let mut out: Vec<(SegmentKind, String)> = Vec::new();
        for step in lcs_diff(&old_chars, &new_chars) {
            let (kind, ch) = match step {
                Step::Equal(o, _) => (SegmentKind::Equal, old_chars[o]),
                Step::Removed(o) => (SegmentKind::Delete, old_chars[o]),
                Step::Added(n) => (SegmentKind::Insert, new_chars[n]),
            };
            match out.last_mut() {
                Some(last) if last.0 == kind => last.1.push(ch),
                _ => out.push((kind, ch.to_string())),
            }
        }
        out
    }

    #[test]
    fn segment_text_small_cases_are_unchanged() {
        let cases = [
            ("", ""),
            ("abc", ""),
            ("", "abc"),
            ("abc", "abc"),
            ("abc", "abd"),
            ("the cat sat", "the bat sat"),
            ("第三条 甲は乙に支払う", "第三条 甲は丙に支払う"),
            ("aXbXc", "abc"),
            ("abab", "baba"),
            ("aab", "ab"),
            ("ba", "aba"),
            ("abcabc", "acbacb"),
        ];
        for (old, new) in cases {
            assert_eq!(
                segments(old, new),
                reference_segments(old, new),
                "{old:?} -> {new:?}"
            );
        }
        assert_eq!(
            segments("abc", "aXc"),
            vec![
                (SegmentKind::Equal, "a".to_owned()),
                (SegmentKind::Delete, "b".to_owned()),
                (SegmentKind::Insert, "X".to_owned()),
                (SegmentKind::Equal, "c".to_owned()),
            ]
        );
    }

    #[test]
    fn segment_text_matches_full_lcs_on_random_small_inputs() {
        let mut state = 0x2545_f491_4f6c_dd1du64;
        let mut next = || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state
        };
        for _ in 0..5000 {
            let mut gen_string = |max_len: u64| {
                let len = next() % (max_len + 1);
                (0..len)
                    .map(|_| ['a', 'b', 'c', '日'][(next() % 4) as usize])
                    .collect::<String>()
            };
            let (old, new) = (gen_string(14), gen_string(14));
            assert_eq!(
                segments(&old, &new),
                reference_segments(&old, &new),
                "{old:?} -> {new:?}"
            );
        }
    }

    #[test]
    fn segment_text_handles_a_long_paragraph_with_one_edit() {
        // 全体を `lcs_diff` に渡すと 20_000 x 20_000 = 4e8 セルの表が要る。
        let old: String = (0..20_000)
            .map(|i| char::from_u32(0x3041 + (i % 80) as u32).unwrap())
            .collect();
        let mut new_chars: Vec<char> = old.chars().collect();
        new_chars[10_000] = 'X';
        let new: String = new_chars.iter().collect();

        let result = segments(&old, &new);
        assert_eq!(result.len(), 4);
        assert_eq!(result[0].0, SegmentKind::Equal);
        assert_eq!(result[0].1.chars().count(), 10_000);
        assert_eq!(
            result[1],
            (
                SegmentKind::Delete,
                old.chars().nth(10_000).unwrap().to_string()
            )
        );
        assert_eq!(result[2], (SegmentKind::Insert, "X".to_owned()));
        assert_eq!(result[3].0, SegmentKind::Equal);
        assert_eq!(result[3].1.chars().count(), 9_999);
    }

    fn paragraph(text: &str, para_id: Option<&str>) -> BlockIr {
        BlockIr::Paragraph(ParagraphIr {
            index: 1,
            para_id: para_id.map(str::to_owned),
            text: text.to_owned(),
            body_text: text.to_owned(),
            original_text: text.to_owned(),
            in_textbox: false,
            in_shape: false,
        })
    }

    #[test]
    fn paragraph_id_anchor_borrows_the_existing_id() {
        let block = paragraph("body", Some("paragraph-id"));
        let BlockIr::Paragraph(paragraph) = &block else {
            unreachable!();
        };

        let AnchorKey::ParagraphId(key) = anchor_key(&block) else {
            panic!("paraId should be used as the anchor");
        };

        assert!(std::ptr::eq(key, paragraph.para_id.as_deref().unwrap()));
    }

    #[test]
    fn paragraph_id_and_text_anchors_are_distinct_namespaces() {
        let by_id = paragraph("other", Some("same"));
        let by_text = paragraph("same", None);

        assert_ne!(anchor_key(&by_id), anchor_key(&by_text));
    }
}
