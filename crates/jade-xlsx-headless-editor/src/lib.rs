//! Reading a workbook with no window.
//!
//! The browser and the native shell both go reader → layout → renderer to put
//! a sheet on a surface. A caller with no surface wants the same reader and the
//! same number formats, and none of the geometry: what a cell holds, what it
//! shows, and what formula is behind it.
//!
//! So this depends on `jade-xlsx-layout` only for `number_format` — the display
//! text has to be the text the shells draw, and a second implementation of the
//! format language would drift from it — and never lays anything out. Nothing
//! here measures a font or needs one.
//!
//! Writes patch the original workbook bytes and immediately reread the model,
//! so a headless `set` preserves parts it does not understand and a following
//! read sees exactly what will be exported.

pub mod advanced_filter;
mod auto_filter;
mod cell_shift;
mod charts;
mod conditional_formats;
mod current_region;
mod data_tables;
mod data_validations;
mod defined_names;
mod editable_ranges;
pub mod fill;
mod hyperlinks;
mod merge;
mod objects;
mod page_setup;
mod pivots;
mod protection;
mod range_authentication;
mod scenarios;
pub use range_authentication::{
    RangeAuthContext, RangeAuthentication, RangeEditRequirement, RangeUnlockCandidate,
    RangeUnlockStatus,
};
mod sheets;
mod sort;
mod sparklines;
mod tables;

/// A spilled value as a cell holds it.
fn spilled_value(value: &CellValue) -> NewValue {
    match value {
        CellValue::Number(number) => NewValue::Number(*number),
        CellValue::Text(text) => NewValue::Text(text.clone()),
        CellValue::Bool(flag) => NewValue::Bool(*flag),
        CellValue::Error(error) => NewValue::Error(error.clone()),
        CellValue::Empty => NewValue::Blank,
    }
}

fn formula_cache_state(cell: &Cell, needs_recalculation: bool) -> Option<FormulaState> {
    cell.formula.as_ref()?;
    Some(formula_value_state(&cell.value, needs_recalculation))
}

fn formula_value_state(value: &CellValue, needs_recalculation: bool) -> FormulaState {
    if matches!(value, CellValue::Empty) {
        FormulaState::Uncalculated
    } else if needs_recalculation {
        FormulaState::Stale
    } else {
        FormulaState::Cached
    }
}

use std::collections::{BTreeMap, BTreeSet, HashSet};

pub use charts::{chart_kind, chart_series, ChartChange, ChartKind, LegendPosition};
pub use conditional_formats::{ConditionalFormatView, ConditionalStyle, NewConditionalRule};
pub use jade_xlsx_calc::formula_text;
pub use jade_xlsx_calc::WhatIf;
use jade_xlsx_headless_api::{
    CellBorderView, CellInput, CellKind, CellView, CommentView, DataValidationView,
    DefinedNameSummary, FillSummary, FindHit, FormatSummary, FormulaState, FreezePaneSummary,
    HeaderFooterChange, HeaderFooterView, HyperlinkView, PageBreaksView, RangeView,
    RecalculationSummary, SetFormatSummary, ShapeKindView, ShapeView, SheetNoteView, SheetSummary,
    SheetText, SheetVisibility, SkippedFormula, StructureSummary, TableCellView, TableSummary,
    WorkbookSummary,
};
use jade_xlsx_layout::{column_label, number_format};
pub use jade_xlsx_reader::sparkline::{Sparkline, SparklineGroup};
pub use jade_xlsx_reader::SheetProtection;
use jade_xlsx_reader::{
    Axis, Cell, CellRange, CellRef, CellValue, DateSystem, HeaderFooter, Shape, ShapeKind, Sheet,
    StructureChange, Workbook,
};
pub use jade_xlsx_writer::chart_format::{
    AxisFormat, AxisId, AxisKind, ChartFormat, Crosses, ErrorBarFormat, Fill, LabelFormat,
    SeriesFormat, TableFormat, TrendlineFormat,
};
pub use jade_xlsx_writer::freeze_panes::Frozen;
pub use jade_xlsx_writer::ignored_errors::ErrorCheck;
pub use jade_xlsx_writer::outline::OutlineChange;
pub use jade_xlsx_writer::pivot_refresh::{
    pivot_configuration, PivotCreate, PivotDestination, PivotFieldOptions, PivotFilterSelection,
    PivotLayout, PivotMeasure, PivotMemberFilter, PivotPage, PivotReportLayout, PivotSource,
    PivotStyle, PivotUpdate,
};
pub use jade_xlsx_writer::protection::WorkbookProtectionInfo;
pub use jade_xlsx_writer::sheet_protection::SheetProtectionInfo;
pub use jade_xlsx_writer::SeriesReferences;
pub use jade_xlsx_writer::{BorderLine, BorderStyle, FormatChange};
use jade_xlsx_writer::{
    CachedValue, CachedValueEdit, CellEdit, NewValue, SheetCachedValues, SheetEdits,
};
pub use objects::ShapeAnchor;
pub use pivots::{PivotCreationSummary, PivotDeletionSummary, PivotRefreshSummary};
pub use sparklines::{new_group as new_sparkline_group, pair as pair_sparklines};
pub use tables::{TableOptions, TableResult, TableStyle, TableTotal, TableUpdate, TotalFunction};
use thiserror::Error;

#[derive(Debug, Error)]
pub enum HeadlessError {
    #[error("editable range: {0}")]
    EditableRange(String),
    #[error("cannot read the workbook: {0}")]
    Read(#[from] jade_xlsx_reader::XlsxError),
    #[error("no sheet called `{0}`")]
    NoSuchSheet(String),
    #[error("`{0}` is not a cell reference or range")]
    BadReference(String),
    #[error("duplicate cell reference `{0}` in one batch")]
    DuplicateReference(String),
    #[error("cannot change part of legacy array `{sheet}!{range}`")]
    PartialLegacyArray { sheet: String, range: String },
    /// A format change that names nothing to change.
    #[error("the format change names nothing to change")]
    EmptyFormatChange,
    /// A fill whose target is not the run grown along one axis. (The run is
    /// not called `source` here: thiserror reads that name as the cause.)
    #[error("`{target}` does not extend `{run}` along one axis: a fill grows its run by rows or by columns, never both, and never shrinks it")]
    FillShape { run: String, target: String },
    /// A range with more cells than a caller is likely to have meant.
    #[error("the range covers {cells} cells, more than the limit of {limit}")]
    RangeTooLarge { cells: u64, limit: u64 },
    #[error("cannot write the workbook: {0}")]
    Write(#[from] jade_xlsx_writer::WriteError),
    #[error("cannot recalculate: {0}")]
    Recalculation(#[from] jade_xlsx_calc::CalcError),
    /// A header/footer change that names nothing to change.
    #[error("the header/footer change names nothing to change")]
    EmptyHeaderFooterChange,
    /// A shape the sheet does not have, by name or id.
    #[error("the sheet has no shape `{0}`")]
    NoSuchShape(String),
    /// A picture, chart or group: nothing to put text into.
    #[error("shape `{0}` has no text body")]
    ShapeHasNoText(String),
    #[error("cannot read the package: {0}")]
    Package(#[from] jade_opc::OpcError),
    #[error("filter: {0}")]
    AutoFilter(String),
    /// What the sheet's protection forbids: a locked cell changed, or an
    /// operation the protection does not allow.
    #[error("sheet `{sheet}` is protected: {what}")]
    Protected { sheet: String, what: &'static str },
    /// A merge of one cell: there is nothing to merge it with.
    #[error("`{0}` is a single cell; a merge needs at least two")]
    MergeTooSmall(String),
    /// A merge that would overlap one the sheet already has.
    #[error("`{range}` overlaps the merged range `{existing}`")]
    MergeOverlaps { range: String, existing: String },
    /// Excel does not merge cells inside a table.
    #[error("`{range}` overlaps the table `{table}`, whose cells cannot be merged")]
    MergeInTable { range: String, table: String },
    /// An unmerge whose range touches no merged cell.
    #[error("`{0}` contains no merged cells")]
    NoSuchMerge(String),
}

impl HeadlessError {
    /// Whether the caller can fix this error by changing its arguments.
    pub fn is_invalid_input(&self) -> bool {
        matches!(
            self,
            HeadlessError::NoSuchSheet(_)
                | HeadlessError::EditableRange(_)
                | HeadlessError::AutoFilter(_)
                | HeadlessError::BadReference(_)
                | HeadlessError::DuplicateReference(_)
                | HeadlessError::PartialLegacyArray { .. }
                | HeadlessError::FillShape { .. }
                | HeadlessError::EmptyFormatChange
                | HeadlessError::Write(
                    jade_xlsx_writer::WriteError::ProtectedRange(_)
                        | jade_xlsx_writer::WriteError::Clipboard(_)
                        | jade_xlsx_writer::WriteError::ArrayMetadata(_)
                        | jade_xlsx_writer::WriteError::FormulaMarkup(_)
                        | jade_xlsx_writer::WriteError::DefinedName(_)
                        | jade_xlsx_writer::WriteError::DataValidation(_)
                        | jade_xlsx_writer::WriteError::Hyperlink(_)
                        | jade_xlsx_writer::WriteError::Table(_)
                        | jade_xlsx_writer::WriteError::PageSetup(_)
                        | jade_xlsx_writer::WriteError::Sort(_)
                        | jade_xlsx_writer::WriteError::BadColor { .. }
                        | jade_xlsx_writer::WriteError::BadFontSize
                        | jade_xlsx_writer::WriteError::BadAlignment(_)
                        | jade_xlsx_writer::WriteError::BadFreezePane
                        | jade_xlsx_writer::WriteError::NoSuchStyle { .. }
                        | jade_xlsx_writer::WriteError::NoSuchSheet(_)
                        | jade_xlsx_writer::WriteError::EmptyStructureChange
                        | jade_xlsx_writer::WriteError::StructureOutOfBounds { .. }
                        | jade_xlsx_writer::WriteError::PartialLegacyArray { .. }
                        | jade_xlsx_writer::WriteError::InvalidSheetName { .. }
                        | jade_xlsx_writer::WriteError::DuplicateSheetName(_)
                        | jade_xlsx_writer::WriteError::LastVisibleSheet(_)
                        | jade_xlsx_writer::WriteError::SheetPositionOutOfRange { .. }
                )
                | HeadlessError::RangeTooLarge { .. }
                | HeadlessError::MergeTooSmall(_)
                | HeadlessError::MergeOverlaps { .. }
                | HeadlessError::MergeInTable { .. }
                | HeadlessError::NoSuchMerge(_)
                | HeadlessError::EmptyHeaderFooterChange
                | HeadlessError::NoSuchShape(_)
                | HeadlessError::ShapeHasNoText(_)
                | HeadlessError::Write(
                    jade_xlsx_writer::WriteError::CellOutOfBounds { .. }
                        | jade_xlsx_writer::WriteError::NonFiniteNumber { .. }
                        | jade_xlsx_writer::WriteError::InvalidXmlCharacter { .. }
                        | jade_xlsx_writer::WriteError::EmptyFormula { .. }
                )
        )
    }
}

pub type Result<T> = std::result::Result<T, HeadlessError>;

/// What tells a written package from any other.
pub type PackageFingerprint = Vec<jade_opc::EntryFingerprint>;

/// How many cells one `range` call will materialise.
///
/// A caller that asks for `A1:XFD1048576` means the used range, not seventeen
/// billion empty cells; refusing beats spending the memory to find out.
pub const RANGE_CELL_LIMIT: u64 = 1_000_000;

/// A workbook opened for reading, and for writing back.
///
/// The original bytes are kept because a write is a patch of them, not a
/// regeneration: that is what lets a save leave every part it did not touch
/// exactly as it was.
pub struct HeadlessWorkbook {
    sheet_states: BTreeMap<String, editable_ranges::SheetState>,
    range_grants: Vec<editable_ranges::RangeGrant>,
    clipboard_origin: usize,
    range_auth_generation: u64,
    /// Set while a recalculation after an edit runs under Automatic except
    /// for Data Tables: the data tables then wait for Calculate Now (F9),
    /// as in Excel.
    data_tables_wait: bool,
    workbook: Workbook,
    source: Vec<u8>,
    automatic_height_base: Option<Vec<u8>>,
    /// The entries typing wrote deflated at the fastest level, by
    /// fingerprint; an export deflates them properly. Kept across undo, so
    /// that an entry brought back is still known.
    fast_entries: HashSet<jade_opc::EntryFingerprint>,
    /// Sheet entries typing wrote in order, by fingerprint: another write of
    /// the sheet gives it another, so a sheet still matching one needs no
    /// reading through to its end to be sure of its order.
    ordered_sheets: HashSet<jade_opc::EntryFingerprint>,
    /// The calculation engine's model from the last typing write, and the
    /// package it was left in step with: typing into that package again
    /// sets the values in it rather than building it from every cell.
    calc_session: Option<(Vec<jade_opc::EntryFingerprint>, jade_xlsx_calc::Session)>,
    /// The cells the last typing write changed — those typed and the
    /// formulas they recalculated — with the packages it found and left, for
    /// a view to lay out again only where they are (see
    /// [`Self::take_typed_changes`]).
    typed_changes: Option<TypedChanges>,
    /// The formula values the last recalculation on its own replaced, with the
    /// package it found, for fitting only their rows again.
    recalculated: Option<(Vec<jade_opc::EntryFingerprint>, TypedReversal)>,
    /// The model the last write replaced, with the package it was read from:
    /// Undo and Redo go back to it rather than reading that package again.
    displaced: Option<(Vec<jade_opc::EntryFingerprint>, Workbook)>,
    /// The rows or columns inserted or deleted since, when that is all the
    /// recalculation about to run has to follow.
    restructured: Option<StructureChange>,
    /// The package as it was when a view last asked for the typed changes,
    /// and so laid itself out.
    laid_out: Option<Vec<jade_opc::EntryFingerprint>>,
    calculation_time_zone: String,
    /// Where the application has the book saved and what its window shows,
    /// for CELL("filename") and INFO.
    document: jade_xlsx_calc::Document,
    source_time_zone: String,
    /// The bytes before each write, newest last. A write is a patch of the
    /// whole package, so the package itself is the cheapest faithful undo
    /// record: restoring it brings back every cell, cache and flag exactly.
    history: Vec<std::sync::Arc<HistorySnapshot>>,
    /// Writes undone and not yet redone, newest last.
    future: Vec<std::sync::Arc<HistorySnapshot>>,
    filter_row_state: BTreeMap<String, auto_filter::FilterRowState>,
}

struct HistorySnapshot {
    bytes: Vec<u8>,
    time_zone: String,
    filter_row_state: BTreeMap<String, auto_filter::FilterRowState>,
    /// For typing taken into the model in place: what it overwrote there,
    /// so taking it back needs no reading of the package.
    typed: Option<TypedReversal>,
}

/// What a typing write changed in the model, as it was before: each typed
/// cell (and whether its row was there), its text runs and reading, the
/// cached values of the formulas it recalculated, and the workbook's
/// calculation flags.
#[derive(Debug, Clone)]
struct TypedReversal {
    /// The package left by this write; later cache-only writes invalidate it.
    after: Vec<jade_opc::EntryFingerprint>,
    cells: Vec<TypedCell>,
    formulas: Vec<(usize, CellRef, CellValue)>,
    full_calculation_on_load: bool,
    calculation: (jade_xlsx_reader::CalculationMode, bool),
    /// The style table before the write, when the write was a format change.
    styles: Option<jade_xlsx_reader::StyleTable>,
}

#[derive(Debug, Clone)]
struct TypedCell {
    sheet: usize,
    at: CellRef,
    row_existed: bool,
    cell: Option<Cell>,
    rich_text: Option<Vec<jade_xlsx_reader::rich_text::TextRun>>,
    reading: Option<String>,
}

impl TypedCell {
    fn of(sheet: &Sheet, index: usize, at: CellRef) -> Self {
        let row = sheet
            .rows
            .binary_search_by_key(&at.row, |row| row.index)
            .ok()
            .map(|found| &sheet.rows[found]);
        Self {
            sheet: index,
            at,
            row_existed: row.is_some(),
            cell: row.and_then(|row| {
                row.cells
                    .binary_search_by_key(&at.column, |cell| cell.reference.column)
                    .ok()
                    .map(|found| row.cells[found].clone())
            }),
            rich_text: sheet.rich_text.get(&at).cloned(),
            reading: sheet.phonetic_readings.get(&at).cloned(),
        }
    }
}

impl TypedReversal {
    /// The model put back as it was before the write.
    fn apply(&self, workbook: &mut Workbook) {
        self.apply_to(&mut workbook.sheets);
        workbook.full_calculation_on_load = self.full_calculation_on_load;
        if let Some(styles) = &self.styles {
            workbook.styles = styles.clone();
        }
    }

    /// The sheets' cells put back, whether they hold every row or only the
    /// ones the write changed.
    fn apply_to(&self, sheets: &mut [Sheet]) {
        for (index, at, value) in &self.formulas {
            if let Some(cell) = sheets[*index].cell_at_mut(*at) {
                cell.value = value.clone();
            }
        }
        for typed in self.cells.iter().rev() {
            let sheet = &mut sheets[typed.sheet];
            if let Some(cell) = &typed.cell {
                *cell_entry(sheet, typed.at) = cell.clone();
            } else if let Ok(row) = sheet
                .rows
                .binary_search_by_key(&typed.at.row, |row| row.index)
            {
                let cells = &mut sheet.rows[row].cells;
                if let Ok(found) =
                    cells.binary_search_by_key(&typed.at.column, |cell| cell.reference.column)
                {
                    cells.remove(found);
                }
                if !typed.row_existed && cells.is_empty() {
                    sheet.rows.remove(row);
                }
            }
            match &typed.rich_text {
                Some(runs) => sheet.rich_text.insert(typed.at, runs.clone()),
                None => sheet.rich_text.remove(&typed.at),
            };
            match &typed.reading {
                Some(reading) => sheet.phonetic_readings.insert(typed.at, reading.clone()),
                None => sheet.phonetic_readings.remove(&typed.at),
            };
        }
    }

    /// What brings back the model as `workbook` holds it now, before this
    /// is applied; `after` is the package this one leads to.
    fn inverse(&self, workbook: &Workbook, after: Vec<jade_opc::EntryFingerprint>) -> Self {
        Self {
            after,
            cells: self
                .cells
                .iter()
                .map(|typed| TypedCell::of(&workbook.sheets[typed.sheet], typed.sheet, typed.at))
                .collect(),
            formulas: self
                .formulas
                .iter()
                .filter_map(|(sheet, at, _)| {
                    let cell = workbook.sheets[*sheet].cell_at(*at)?;
                    Some((*sheet, *at, cell.value.clone()))
                })
                .collect(),
            full_calculation_on_load: workbook.full_calculation_on_load,
            calculation: self.calculation,
            styles: self.styles.as_ref().map(|_| workbook.styles.clone()),
        }
    }

    /// The rows the write changed, by sheet index.
    fn rows(&self) -> BTreeMap<usize, BTreeSet<u32>> {
        let typed = self.cells.iter().map(|typed| (typed.sheet, typed.at));
        let formulas = self.formulas.iter().map(|(sheet, at, _)| (*sheet, *at));
        let mut rows = BTreeMap::<usize, BTreeSet<u32>>::new();
        for (sheet, at) in typed.chain(formulas) {
            rows.entry(sheet).or_default().insert(at.row);
        }
        rows
    }
}

/// A complete in-memory editing state for rolling back a compound command.
/// Immutable history payloads are shared; current source/model state is copied
/// once. A checkpoint can only be restored into the workbook that created it.
#[must_use]
pub struct EditCheckpoint {
    state: Box<HeadlessWorkbook>,
}

/// How many writes can be undone. Each step holds a whole package, so this
/// bounds memory at roughly a hundred copies of the file.
pub const UNDO_LIMIT: usize = 100;

/// What one typing write changed, between the packages it found and left.
struct TypedChanges {
    before: Vec<jade_opc::EntryFingerprint>,
    after: Vec<jade_opc::EntryFingerprint>,
    cells: Vec<(usize, CellRef)>,
}

/// New automatic heights in points, by row, for each sheet having any.
type RowHeightUpdates = Vec<(String, BTreeMap<u32, f32>)>;

/// The automatic rows of `sheet` whose needed height the change moved away
/// from what they hold.
fn refitted_rows(
    sheet: &Sheet,
    old_fit: &jade_xlsx_layout::resize::RowHeightFit,
    new_fit: &jade_xlsx_layout::resize::RowHeightFit,
) -> Option<(String, BTreeMap<u32, f32>)> {
    let needs = |fit: &jade_xlsx_layout::resize::RowHeightFit, row: u32| {
        fit.overrides
            .get(&row)
            .copied()
            .unwrap_or(fit.default_points)
    };
    let sizes: BTreeMap<u32, f32> = sheet
        .rows
        .iter()
        .filter(|row| !row.custom_height)
        .filter_map(|row| {
            let needed = needs(new_fit, row.index);
            let current = row
                .height_points
                .or(sheet.default_row_height_points)
                .unwrap_or(jade_xlsx_layout::units::DEFAULT_ROW_HEIGHT_POINTS);
            (needed != needs(old_fit, row.index) && needed != current)
                .then_some((row.index, needed))
        })
        .collect();
    (!sizes.is_empty()).then(|| (sheet.name.clone(), sizes))
}

/// The rows that are not the same in both sheets.
fn differing_rows(old: &Sheet, new: &Sheet) -> BTreeSet<u32> {
    let mut rows = BTreeSet::new();
    let (mut old, mut new) = (old.rows.iter().peekable(), new.rows.iter().peekable());
    loop {
        match (old.peek(), new.peek()) {
            (Some(was), Some(is)) if was.index == is.index => {
                if was != is {
                    rows.insert(is.index);
                }
                old.next();
                new.next();
            }
            (Some(was), Some(is)) if was.index < is.index => {
                rows.insert(was.index);
                old.next();
            }
            (Some(was), None) => {
                rows.insert(was.index);
                old.next();
            }
            (_, Some(is)) => {
                rows.insert(is.index);
                new.next();
            }
            (None, None) => return rows,
        }
    }
}

/// Whether every format index of `old` means in `new` what it meant: a
/// format change appends to the tables and leaves what they held.
fn styles_only_grew(
    old: &jade_xlsx_reader::StyleTable,
    new: &jade_xlsx_reader::StyleTable,
) -> bool {
    new.fonts.starts_with(&old.fonts)
        && new.cell_formats.starts_with(&old.cell_formats)
        && old.style_formats == new.style_formats
        && old.normal_style_index == new.normal_style_index
        && old.differential_styles == new.differential_styles
        && old.table_styles == new.table_styles
        && old
            .number_formats
            .iter()
            .all(|(id, code)| new.number_formats.get(id) == Some(code))
}

/// The width, in characters, Excel gives a column of a Calibri 11 sheet that
/// states no default.
const DEFAULT_COLUMN_WIDTH: f64 = 9.140625;

impl HeadlessWorkbook {
    pub fn edit_checkpoint(&self) -> EditCheckpoint {
        EditCheckpoint {
            state: Box::new(Self {
                sheet_states: self.sheet_states.clone(),
                range_grants: self.range_grants.clone(),
                clipboard_origin: self.clipboard_origin,
                range_auth_generation: self.range_auth_generation,
                data_tables_wait: false,
                workbook: self.workbook.clone(),
                source: self.source.clone(),
                automatic_height_base: self.automatic_height_base.clone(),
                fast_entries: self.fast_entries.clone(),
                ordered_sheets: self.ordered_sheets.clone(),
                // The engine's model is not copied; the next typing builds it.
                calc_session: None,
                typed_changes: None,
                recalculated: None,
                displaced: None,
                restructured: None,
                laid_out: None,
                calculation_time_zone: self.calculation_time_zone.clone(),
                document: self.document.clone(),
                source_time_zone: self.source_time_zone.clone(),
                history: self.history.clone(),
                future: self.future.clone(),
                filter_row_state: self.filter_row_state.clone(),
            }),
        }
    }
    /// Restores source/model, permissions, grants, row metrics and both history
    /// branches without re-opening the package or re-running calculation.
    pub fn restore_edit_checkpoint(&mut self, checkpoint: EditCheckpoint) -> bool {
        if self.clipboard_origin != checkpoint.state.clipboard_origin {
            return false;
        }
        *self = *checkpoint.state;
        true
    }

    /// Uses the caller's shared text measurer to fold height-cache updates into
    /// the pending edit. History restoration never schedules a re-measurement.
    pub fn refresh_automatic_row_heights(
        &mut self,
        options: &jade_xlsx_layout::LayoutOptions,
    ) -> Result<bool> {
        let Some(base) = self.automatic_height_base.as_ref() else {
            return Ok(false);
        };
        let updates = match self.typed_row_heights(base, options)? {
            Some(updates) => {
                debug_assert_eq!(
                    updates,
                    self.changed_row_heights(base, options)?,
                    "the rows typing changed fit as reading both packages has them"
                );
                updates
            }
            None => self.changed_row_heights(base, options)?,
        };
        let changed = !updates.is_empty();
        let mut bytes = self.source.clone();
        for (sheet, sizes) in updates {
            bytes = jade_xlsx_writer::dimensions::refresh_automatic_row_sizes(
                &bytes,
                &self.workbook,
                &sheet,
                &sizes,
            )?;
        }
        if changed {
            let workbook = jade_xlsx_reader::read_xlsx(&bytes)?;
            self.source = bytes;
            self.range_auth_generation = self.range_auth_generation.wrapping_add(1);
            self.workbook = workbook;
        }
        self.automatic_height_base = None;
        self.recalculated = None;
        Ok(changed)
    }

    /// The heights to refresh after a typing write alone, from the rows it
    /// changed and what it overwrote there: the package before it is not read
    /// again, nor the rest of the sheet measured. `None` when more than that
    /// write happened since `base`, or another row can decide a height.
    fn typed_row_heights(
        &self,
        base: &[u8],
        options: &jade_xlsx_layout::LayoutOptions,
    ) -> Result<Option<RowHeightUpdates>> {
        let print = jade_opc::package_fingerprint(&self.source)?;
        let typed = self
            .history
            .last()
            .and_then(|snapshot| Some((snapshot, snapshot.typed.as_ref()?)))
            .filter(|(snapshot, reversal)| reversal.after == print && snapshot.bytes == base)
            .map(|(_, reversal)| reversal);
        let reversal = match (typed, &self.recalculated) {
            (Some(reversal), _) => reversal,
            (None, Some((before, reversal)))
                if reversal.after == print && jade_opc::package_fingerprint(base)? == *before =>
            {
                reversal
            }
            _ => return Ok(None),
        };
        let changed = reversal.rows();
        let none = BTreeSet::new();
        let current: Vec<Sheet> = self
            .workbook
            .sheets
            .iter()
            .enumerate()
            .map(|(index, sheet)| {
                jade_xlsx_layout::resize::listed_rows(sheet, changed.get(&index).unwrap_or(&none))
            })
            .collect();
        let mut before = current.clone();
        reversal.apply_to(&mut before);
        let styles = &self.workbook.styles;
        let mut updates = Vec::new();
        for (index, rows) in &changed {
            if !self.workbook.sheets[*index].conditional_formats.is_empty() {
                return Ok(None);
            }
            let (old, new) = (&before[*index], &current[*index]);
            if new.rows.iter().all(|row| row.custom_height) {
                continue;
            }
            let fit = |sheet| {
                jade_xlsx_layout::resize::auto_fit_listed_rows(sheet, styles, rows, options)
            };
            let (Some(old_fit), Some(new_fit)) = (fit(old), fit(new)) else {
                return Ok(None);
            };
            updates.extend(refitted_rows(new, &old_fit, &new_fit));
        }
        Ok(Some(updates))
    }

    /// The heights to refresh after any other write, reading `base` to see
    /// what changed.
    fn changed_row_heights(
        &self,
        base: &[u8],
        options: &jade_xlsx_layout::LayoutOptions,
    ) -> Result<RowHeightUpdates> {
        use jade_xlsx_layout::resize::{auto_fit_all_rows, auto_fit_listed_rows};
        let before = jade_xlsx_reader::read_xlsx(base)?;
        let same_styles = before.styles == self.workbook.styles;
        let grown_styles = same_styles || styles_only_grew(&before.styles, &self.workbook.styles);
        let mut updates = Vec::new();
        for sheet in &self.workbook.sheets {
            let Some(old) = before
                .sheets
                .iter()
                .find(|old| old.part_name == sheet.part_name)
            else {
                continue;
            };
            if !sheet.rows.iter().any(|row| !row.custom_height) {
                continue;
            }
            let same_grid = old.columns == sheet.columns
                && old.merges == sheet.merges
                && old.conditional_formats == sheet.conditional_formats
                && old.default_column_width_chars == sheet.default_column_width_chars
                && old.default_row_height_points == sheet.default_row_height_points
                && old.default_row_custom_height == sheet.default_row_custom_height;
            if same_grid && same_styles && old.rows == sheet.rows {
                continue;
            }
            // A row that reads as it did, on the same columns and in the same
            // formats, still needs the height it needed.
            let rows = (same_grid
                && grown_styles
                && old.tables == sheet.tables
                && old.auto_filter == sheet.auto_filter
                && old.show_formulas == sheet.show_formulas
                && old.show_zeros == sheet.show_zeros
                && old.rich_text == sheet.rich_text
                && old.phonetic_readings == sheet.phonetic_readings)
                .then(|| differing_rows(old, sheet));
            let full_fit = || {
                (
                    auto_fit_all_rows(old, &before.styles, options),
                    auto_fit_all_rows(sheet, &self.workbook.styles, options),
                )
            };
            let listed = rows.as_ref().and_then(|rows| {
                Some((
                    auto_fit_listed_rows(old, &before.styles, rows, options)?,
                    auto_fit_listed_rows(sheet, &self.workbook.styles, rows, options)?,
                ))
            });
            #[cfg(debug_assertions)]
            if let Some((old_fit, new_fit)) = &listed {
                let (old_full, new_full) = full_fit();
                debug_assert_eq!(
                    refitted_rows(sheet, old_fit, new_fit),
                    refitted_rows(sheet, &old_full, &new_full),
                    "the rows that differ fit as the whole sheet has them"
                );
            }
            let (old_fit, new_fit) = listed.unwrap_or_else(full_fit);
            updates.extend(refitted_rows(sheet, &old_fit, &new_fit));
        }
        Ok(updates)
    }

    /// An environment-dependent view; raw document/history bytes stay intact.
    pub fn workbook_with_refreshed_row_metrics(
        &self,
        options: &jade_xlsx_layout::LayoutOptions,
    ) -> Workbook {
        self.workbook_with_refreshed_row_metrics_for_fonts(options, None)
    }

    pub fn workbook_with_refreshed_row_metrics_for_fonts(
        &self,
        options: &jade_xlsx_layout::LayoutOptions,
        families: Option<&HashSet<String>>,
    ) -> Workbook {
        let mut workbook = self.workbook.clone();
        for sheet in &mut workbook.sheets {
            if !sheet.rows.iter().any(|row| !row.custom_height) {
                continue;
            }
            let fit = jade_xlsx_layout::resize::auto_fit_all_rows(sheet, &workbook.styles, options);
            let matches_font = |name: &str| {
                families.is_none_or(|families| {
                    families
                        .iter()
                        .any(|family| name.eq_ignore_ascii_case(family))
                })
            };
            let normal_changed = matches_font(
                workbook
                    .styles
                    .normal_font()
                    .and_then(|font| font.name.as_deref())
                    .unwrap_or(&options.default_font.family),
            );
            let affected: HashSet<_> = sheet
                .rows
                .iter()
                .filter(|row| {
                    !row.custom_height
                        && (normal_changed
                            || row.cells.iter().any(|cell| {
                                let format = workbook.styles.cell_format(
                                    sheet.effective_style_index(cell.reference, cell.style_index),
                                );
                                let name = format
                                    .and_then(|format| workbook.styles.font(format))
                                    .and_then(|font| font.name.as_deref())
                                    .unwrap_or(&options.default_font.family);
                                matches_font(name)
                            }))
                })
                .map(|row| row.index)
                .collect();
            for row in sheet
                .rows
                .iter_mut()
                .filter(|row| affected.contains(&row.index))
            {
                row.height_points = Some(
                    fit.overrides
                        .get(&row.index)
                        .copied()
                        .unwrap_or(fit.default_points),
                );
            }
        }
        workbook
    }

    /// Synchronizes environment-dependent height caches only in the export.
    pub fn export_bytes_with_row_metrics(
        &self,
        options: &jade_xlsx_layout::LayoutOptions,
    ) -> Result<Vec<u8>> {
        self.export_bytes_with_row_metrics_for_fonts(options, None)
    }

    pub fn export_bytes_with_row_metrics_for_fonts(
        &self,
        options: &jade_xlsx_layout::LayoutOptions,
        families: Option<&HashSet<String>>,
    ) -> Result<Vec<u8>> {
        let measured = self.workbook_with_refreshed_row_metrics_for_fonts(options, families);
        let mut bytes = self.export_bytes()?;
        for (sheet, original) in measured.sheets.iter().zip(&self.workbook.sheets) {
            let sizes: BTreeMap<_, _> = sheet
                .rows
                .iter()
                .zip(&original.rows)
                .filter(|(row, old)| {
                    !row.custom_height
                        && row.height_points
                            != old
                                .height_points
                                .or(original.default_row_height_points)
                                .or(Some(jade_xlsx_layout::units::DEFAULT_ROW_HEIGHT_POINTS))
                })
                .filter_map(|(row, _)| row.height_points.map(|height| (row.index, height)))
                .collect();
            if !sizes.is_empty() {
                bytes = jade_xlsx_writer::dimensions::refresh_automatic_row_sizes(
                    &bytes,
                    &self.workbook,
                    &sheet.name,
                    &sizes,
                )?;
            }
        }
        Ok(bytes)
    }

    pub fn set_axis_sizes(
        &mut self,
        sheet: &str,
        axis: Axis,
        sizes: &BTreeMap<u32, f32>,
    ) -> Result<()> {
        self.packing_quickly(|book| book.set_axis_sizes_packed(sheet, axis, sizes))
    }

    fn set_axis_sizes_packed(
        &mut self,
        sheet: &str,
        axis: Axis,
        sizes: &BTreeMap<u32, f32>,
    ) -> Result<()> {
        if sizes.is_empty() {
            return Ok(());
        }
        let index = self.sheet_index(sheet)?;
        self.guard_axis_format(index, axis)?;
        let written = jade_xlsx_writer::dimensions::set_axis_sizes(
            &self.source,
            &self.workbook,
            sheet,
            axis,
            sizes,
        )?;
        let state = (axis == Axis::Rows).then(|| self.filter_state_for_row_sizes(sheet, sizes));
        self.commit_axis_sizes_with_filter_state(written, state)
    }

    /// Refuses resizing rows or columns of a protected sheet unless it
    /// allows formatting them.
    fn guard_axis_format(&self, index: usize, axis: Axis) -> Result<()> {
        if axis == Axis::Rows {
            self.guard(index, "formatting rows is not allowed", |p| p.format_rows)
        } else {
            self.guard(index, "formatting columns is not allowed", |p| {
                p.format_columns
            })
        }
    }

    fn commit_axis_sizes(&mut self, written: Vec<u8>) -> Result<()> {
        self.commit_axis_sizes_with_filter_state(written, None)
    }

    fn commit_axis_sizes_with_filter_state(
        &mut self,
        mut written: Vec<u8>,
        filter_state: Option<BTreeMap<String, auto_filter::FilterRowState>>,
    ) -> Result<()> {
        let mut workbook = jade_xlsx_reader::read_xlsx(&written)?;
        let visibility_changed =
            self.workbook
                .sheets
                .iter()
                .zip(&workbook.sheets)
                .any(|(before, after)| {
                    if before.default_rows_hidden != after.default_rows_hidden {
                        return true;
                    }
                    let exceptions = |sheet: &Sheet| {
                        sheet
                            .rows
                            .iter()
                            .filter(|row| row.hidden != sheet.default_rows_hidden)
                            .map(|row| row.index)
                            .collect::<HashSet<_>>()
                    };
                    exceptions(before) != exceptions(after)
                });
        if visibility_changed
            && workbook
                .sheets
                .iter()
                .flat_map(|sheet| &sheet.rows)
                .flat_map(|row| &row.cells)
                .any(|cell| cell.formula.is_some())
        {
            written = jade_xlsx_writer::mark_for_recalculation(&written)?;
            workbook = jade_xlsx_reader::read_xlsx(&written)?;
        }
        self.adopt(workbook);
        let before = std::mem::replace(&mut self.source, written);
        self.remember(before);
        if let Some(state) = filter_state {
            self.filter_row_state = state;
            let sheets: Vec<_> = self.filter_row_state.keys().cloned().collect();
            for sheet in sheets {
                self.persist_filter_row_state(&sheet)?;
            }
        }
        if visibility_changed {
            self.recalculate_after_edit();
        }
        self.carry_calc_session()
    }

    /// Applies an automatic row fit without pinning future wrapped content.
    pub fn set_fitted_row_sizes(&mut self, sheet: &str, sizes: &BTreeMap<u32, f32>) -> Result<()> {
        if sizes.is_empty() {
            return Ok(());
        }
        self.guard_axis_format(self.sheet_index(sheet)?, Axis::Rows)?;
        self.packing_quickly(|book| {
            let written = jade_xlsx_writer::dimensions::set_fitted_row_sizes(
                &book.source,
                &book.workbook,
                sheet,
                sizes,
            )?;
            book.commit_axis_sizes(written)
        })
    }

    /// Applies a default and sparse row exceptions as one undo transaction.
    pub fn set_row_sizes_with_default(
        &mut self,
        sheet: &str,
        default: f32,
        overrides: &BTreeMap<u32, f32>,
        custom_height: bool,
    ) -> Result<()> {
        self.guard_axis_format(self.sheet_index(sheet)?, Axis::Rows)?;
        self.packing_quickly(|book| {
            let written = jade_xlsx_writer::dimensions::set_row_sizes_with_default(
                &book.source,
                &book.workbook,
                sheet,
                default,
                overrides,
                custom_height,
            )?;
            book.commit_axis_sizes(written)
        })
    }

    pub fn set_axis_size(
        &mut self,
        sheet: &str,
        axis: Axis,
        first: u32,
        last: u32,
        size: f32,
    ) -> Result<()> {
        let limit = if axis == Axis::Rows {
            jade_xlsx_reader::model::MAX_ROW_COUNT
        } else {
            jade_xlsx_reader::model::MAX_COLUMN_COUNT
        };
        let index = self.sheet_index(sheet)?;
        self.guard_axis_format(index, axis)?;
        if first > last || last >= limit {
            return Err(jade_xlsx_writer::WriteError::StructureOutOfBounds {
                at: first,
                count: last.saturating_sub(first).saturating_add(1),
            }
            .into());
        }
        if axis == Axis::Rows && first == 0 && last == limit - 1 {
            return self.packing_quickly(|book| {
                let written = jade_xlsx_writer::dimensions::set_all_row_sizes(
                    &book.source,
                    &book.workbook,
                    sheet,
                    size,
                )?;
                let state = book.filter_state_for_all_row_sizes(sheet, size);
                book.commit_axis_sizes_with_filter_state(written, Some(state))
            });
        }
        if (last - first + 1) as usize > jade_xlsx_writer::dimensions::AXIS_SIZE_LIMIT {
            return Err(jade_xlsx_writer::WriteError::AxisFormatLimit {
                limit: jade_xlsx_writer::dimensions::AXIS_SIZE_LIMIT as u64,
            }
            .into());
        }
        self.set_axis_sizes(
            sheet,
            axis,
            &(first..=last).map(|index| (index, size)).collect(),
        )
    }

    pub fn open(bytes: &[u8]) -> Result<Self> {
        Self::open_in_time_zone(bytes, "UTC")
    }

    /// Open for editing, refreshing automatic-mode formulas before use.
    pub fn open_for_editing(bytes: &[u8]) -> Result<Self> {
        Self::open_for_editing_in_time_zone(bytes, "UTC")
    }

    pub fn open_for_editing_in_time_zone(bytes: &[u8], time_zone: &str) -> Result<Self> {
        let mut workbook = Self::open_in_time_zone(bytes, time_zone)?;
        workbook.recalculate_on_open()?;
        Ok(workbook)
    }

    /// Initialize automatic calculation without adding an Undo entry.
    /// Imported calculation-engine IDs cannot establish freshness for our engine.
    pub fn recalculate_on_open(&mut self) -> Result<Option<RecalculationSummary>> {
        if !self.workbook.calculation_mode.calculates_on_edit()
            || !self
                .workbook
                .sheets
                .iter()
                .flat_map(|sheet| &sheet.rows)
                .flat_map(|row| &row.cells)
                .any(|cell| cell.formula.is_some())
        {
            return Ok(None);
        }
        // The model this evaluation builds is the one the first typed value
        // goes into, rather than building it again then.
        self.recalculate_with_dependencies(false, true)
            .map(|(summary, _)| Some(summary))
    }

    /// Open without changing stored caches; the configured zone applies to
    /// subsequent edits and explicit recalculation.
    pub fn open_in_time_zone(bytes: &[u8], time_zone: &str) -> Result<Self> {
        jade_xlsx_calc::validate_time_zone(time_zone)?;
        // Reading the sheets finds which are in order, so the first edit
        // need not read its sheet through to the end to find out.
        let (workbook, in_order) = jade_xlsx_reader::read_xlsx_noting_order(bytes)?;
        let ordered_sheets = jade_opc::entry_fingerprints(bytes, &in_order)?
            .into_iter()
            .collect();
        Ok(Self::with_model(workbook, bytes, ordered_sheets, time_zone))
    }

    /// A workbook over `bytes`, already read as `workbook`.
    fn with_model(
        workbook: Workbook,
        bytes: &[u8],
        ordered_sheets: HashSet<jade_opc::EntryFingerprint>,
        time_zone: &str,
    ) -> Self {
        static ORIGINS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(1);
        let mut opened = Self {
            sheet_states: BTreeMap::new(),
            range_grants: Vec::new(),
            clipboard_origin: ORIGINS.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
            range_auth_generation: 0,
            data_tables_wait: false,
            workbook,
            source: bytes.to_vec(),
            automatic_height_base: None,
            fast_entries: HashSet::new(),
            ordered_sheets,
            calc_session: None,
            typed_changes: None,
            recalculated: None,
            displaced: None,
            restructured: None,
            laid_out: None,
            calculation_time_zone: time_zone.to_string(),
            document: Default::default(),
            source_time_zone: time_zone.to_string(),
            history: Vec::new(),
            future: Vec::new(),
            filter_row_state: BTreeMap::new(),
        };
        opened.initialize_filter_row_state();
        opened.refresh_sheet_states();
        opened
    }

    /// Reads a written package as the model, noting which of its sheets are in
    /// order: the next write to one need not find that out again.
    fn adopt_written(&mut self, written: &[u8]) -> Result<()> {
        let (workbook, in_order) = jade_xlsx_reader::read_xlsx_noting_order(written)?;
        self.ordered_sheets
            .extend(jade_opc::entry_fingerprints(written, &in_order)?);
        self.adopt(workbook);
        Ok(())
    }

    /// Makes `workbook` the model, keeping the one it replaces for Undo. To be
    /// called while `source` is still the package the old model reads as.
    fn adopt(&mut self, workbook: Workbook) {
        let replaced = std::mem::replace(&mut self.workbook, workbook);
        self.displaced = jade_opc::package_fingerprint(&self.source)
            .ok()
            .map(|print| (print, replaced));
    }

    /// Keeps the calculation model in step after `source` followed
    /// [`Self::adopt`] and nothing is to be recalculated: formats, sizes and
    /// notes, which no formula reads, and Undo, whose values the model takes
    /// with the next ones typed.
    fn carry_calc_session(&mut self) -> Result<()> {
        self.carry_calc_session_to(false)
    }

    /// [`Self::carry_calc_session`], or with `evaluates` for an evaluation
    /// that follows at once and sees to what formulas read besides cells.
    fn carry_calc_session_to(&mut self, evaluates: bool) -> Result<()> {
        let (Some((print, session)), Some((left, was))) = (&mut self.calc_session, &self.displaced)
        else {
            return Ok(());
        };
        if print != left {
            return Ok(());
        }
        let cells: usize = {
            let rows = self.workbook.sheets.iter().flat_map(|sheet| &sheet.rows);
            rows.map(|row| row.cells.len()).sum()
        };
        // Past a quarter of the cells a model built anew takes no longer, and
        // Undo of a large change is not to wait on what the next edit needs.
        let most = (cells / if evaluates { 4 } else { 50 }).max(1000);
        let room = most.saturating_sub(session.waiting());
        let Some(changes) = changed_values(was, &self.workbook, evaluates, room) else {
            return Ok(());
        };
        session.put_back(changes.values, changes.formulas);
        *print = jade_opc::package_fingerprint(&self.source)?;
        Ok(())
    }

    /// Evaluates in the model kept from before the last write, given the
    /// values that write changed. `None` when there is none to do it in.
    fn evaluate_in_kept_model(
        &mut self,
        manual: &BTreeMap<String, HashSet<u32>>,
    ) -> Result<Option<(jade_xlsx_calc::Recalculated, jade_xlsx_calc::Session)>> {
        if let Some(change) = self.restructured.take() {
            return self.evaluate_in_shifted_model(&change, manual);
        }
        self.carry_calc_session_to(true)?;
        let Some((print, mut session)) = self.calc_session.take() else {
            return Ok(None);
        };
        if print != jade_opc::package_fingerprint(&self.source)? {
            return Ok(None);
        }
        let outcome = jade_xlsx_calc::with_document(self.calculation_document(), || {
            jade_xlsx_calc::reevaluate(
                &mut session,
                &self.workbook,
                &self.calculation_time_zone,
                manual,
                &[],
                true,
            )
        });
        let Ok(Some(outcome)) = outcome else {
            return Ok(None);
        };
        debug_assert!(
            self.answers_as_a_fresh_model(&outcome, manual),
            "the kept model answers as a model built afresh"
        );
        let outcome = jade_xlsx_calc::Recalculated {
            cells: outcome.cells,
            ..Default::default()
        };
        Ok(Some((outcome, session)))
    }

    /// [`Self::evaluate_in_kept_model`] after rows or columns were inserted
    /// or deleted, in the model of the workbook as it was before.
    fn evaluate_in_shifted_model(
        &mut self,
        change: &StructureChange,
        manual: &BTreeMap<String, HashSet<u32>>,
    ) -> Result<Option<(jade_xlsx_calc::Recalculated, jade_xlsx_calc::Session)>> {
        let (Some((print, mut session)), Some((left, was))) =
            (self.calc_session.take(), &self.displaced)
        else {
            return Ok(None);
        };
        if print != *left {
            return Ok(None);
        }
        let outcome = jade_xlsx_calc::with_document(self.calculation_document(), || {
            jade_xlsx_calc::evaluate_shifted(
                &mut session,
                was,
                &self.workbook,
                change,
                &self.calculation_time_zone,
                manual,
            )
        });
        let Ok(Some(outcome)) = outcome else {
            return Ok(None);
        };
        debug_assert!(
            self.answers_as_a_fresh_model(&outcome, manual),
            "the moved model answers as a model built afresh"
        );
        let outcome = jade_xlsx_calc::Recalculated {
            cells: outcome.cells,
            ..Default::default()
        };
        Ok(Some((outcome, session)))
    }

    pub fn calculation_time_zone(&self) -> &str {
        &self.calculation_time_zone
    }

    /// Host environment, not a document edit: where the book is saved
    /// (`CELL("filename")`, `INFO("directory")`) and the top-left cell its
    /// window shows (`INFO("origin")`), from the next recalculation.
    pub fn set_document(&mut self, document: jade_xlsx_calc::Document) {
        self.document = document;
    }

    pub fn document(&self) -> &jade_xlsx_calc::Document {
        &self.document
    }

    /// The document as formulas see it during a calculation.
    fn calculation_document(&self) -> jade_xlsx_calc::Document {
        jade_xlsx_calc::Document {
            manual: self.workbook.calculation_mode == jade_xlsx_reader::CalculationMode::Manual,
            ..self.document.clone()
        }
    }

    /// Host environment configuration, not a document edit or an Undo step.
    /// Recalculate explicitly to refresh caches before the next edit.
    pub fn set_calculation_time_zone(&mut self, time_zone: &str) -> Result<()> {
        jade_xlsx_calc::validate_time_zone(time_zone)?;
        if self.calculation_time_zone != time_zone {
            self.range_auth_generation = self.range_auth_generation.wrapping_add(1);
        }
        self.calculation_time_zone = time_zone.to_string();
        Ok(())
    }

    /// Persist calculation preferences without adding a document-edit Undo step.
    pub fn set_calculation_properties(
        &mut self,
        mode: jade_xlsx_reader::CalculationMode,
        calculate_on_save: bool,
    ) -> Result<()> {
        if self.workbook.calculation_mode == mode
            && self.workbook.calculate_on_save == calculate_on_save
        {
            return Ok(());
        }
        let written =
            jade_xlsx_writer::set_calculation_properties(&self.source, mode, calculate_on_save)?;
        let model = jade_xlsx_reader::read_xlsx(&written)?;
        self.source = written;
        self.range_auth_generation = self.range_auth_generation.wrapping_add(1);
        self.workbook = model;
        self.recalculate_after_edit();
        Ok(())
    }

    /// Iterative calculation and precision as displayed, Excel's File ▸
    /// Options ▸ Formulas settings that change what formulas give: saved in
    /// the file, recalculated when calculation is automatic, and, like the
    /// calculation mode, not an Undo step.
    pub fn set_calculation_options(
        &mut self,
        iteration: jade_xlsx_reader::Iteration,
        full_precision: bool,
    ) -> Result<()> {
        if self.workbook.iteration == iteration && self.workbook.full_precision == full_precision {
            return Ok(());
        }
        let written =
            jade_xlsx_writer::set_calculation_options(&self.source, iteration, full_precision)?;
        let model = jade_xlsx_reader::read_xlsx(&written)?;
        self.source = written;
        self.range_auth_generation = self.range_auth_generation.wrapping_add(1);
        self.workbook = model;
        self.recalculate_after_edit();
        Ok(())
    }

    fn recalculate_after_edit(&mut self) {
        if self.workbook.calculation_mode.calculates_on_edit() {
            // Automatic except for Data Tables: everything but the data
            // tables, which wait for Calculate Now.
            self.data_tables_wait =
                self.workbook.calculation_mode == jade_xlsx_reader::CalculationMode::AutoNoTable;
            // The model stays, for the next edit to evaluate in.
            let _ = self.recalculate_with_dependencies(false, true);
            self.data_tables_wait = false;
        }
    }

    /// File-save semantics, including calcOnSave. Snapshot export remains read-only.
    pub fn save_bytes(&mut self) -> Result<Vec<u8>> {
        self.prepare_for_save()?;
        self.export_bytes()
    }

    /// [`Self::save_bytes`] with the tabs of `selected` (sheet indexes: the
    /// active sheet and any grouped with it) saved as selected and every
    /// other tab not, as Excel saves grouped sheets. Leaves the undo
    /// history alone: a group is not an edit.
    pub fn save_bytes_selecting(&mut self, selected: &[usize]) -> Result<Vec<u8>> {
        self.save_bytes_viewing(selected, &[])
    }

    /// [`Self::save_bytes_selecting`], each sheet in `zooms` (its index and
    /// percent) also saved at that zoom, as Excel saves the zoom a sheet
    /// was last shown at. Neither is an undo step.
    pub fn save_bytes_viewing(
        &mut self,
        selected: &[usize],
        zooms: &[(usize, u32)],
    ) -> Result<Vec<u8>> {
        let bytes = self.save_bytes()?;
        let changes: Vec<(String, Option<bool>, Option<u32>)> = self
            .workbook
            .sheets
            .iter()
            .enumerate()
            .filter_map(|(index, sheet)| {
                let selecting = selected.contains(&index);
                let tab = (sheet.tab_selected != selecting).then_some(selecting);
                let zoom = zooms
                    .iter()
                    .find(|(at, _)| *at == index)
                    .map(|&(_, percent)| percent)
                    .filter(|&percent| sheet.zoom_percent.unwrap_or(100) != percent);
                (tab.is_some() || zoom.is_some()).then(|| (sheet.part_name.clone(), tab, zoom))
            })
            .collect();
        if changes.is_empty() {
            return Ok(bytes);
        }
        let mut package = jade_opc::OpcPackage::open_preserving(&bytes)?;
        for (part, tab, zoom) in changes {
            let Some(xml) = package.part_str(&part)? else {
                continue;
            };
            let mut patched = xml.clone();
            // The zoom first: it gives a sheet with no view one, which its
            // tab is then marked on.
            if let Some(percent) = zoom {
                patched = jade_xlsx_writer::sheet_view::set_zoom(&patched, percent)?;
            }
            if let Some(on) = tab {
                patched = jade_xlsx_writer::sheet_view::set_tab_selected(&patched, on)?;
            }
            if patched != xml {
                package.replace(&part, patched.into_bytes());
            }
        }
        Ok(package.write()?)
    }

    pub fn prepare_for_save(&mut self) -> Result<()> {
        if self.workbook.calculate_on_save {
            self.recalculate()?;
        }
        Ok(())
    }

    fn restored_snapshot(&mut self, snapshot: &HistorySnapshot) -> Result<Self> {
        let known = match self.displaced.take() {
            Some((print, workbook)) if print == jade_opc::package_fingerprint(&snapshot.bytes)? => {
                Some(workbook)
            }
            _ => None,
        };
        let mut restored = match known {
            Some(workbook) => {
                debug_assert_eq!(
                    Some(&workbook),
                    jade_xlsx_reader::read_xlsx(&snapshot.bytes).ok().as_ref(),
                    "the model kept for a package reads as the package does"
                );
                Self::with_model(
                    workbook,
                    &snapshot.bytes,
                    HashSet::new(),
                    &self.calculation_time_zone,
                )
            }
            None => Self::open_in_time_zone(&snapshot.bytes, &self.calculation_time_zone)?,
        };
        restored.document = self.document.clone();
        restored.filter_row_state = snapshot.filter_row_state.clone();
        restored.source_time_zone = snapshot.time_zone.clone();
        restored.set_calculation_properties(
            self.workbook.calculation_mode,
            self.workbook.calculate_on_save,
        )?;
        restored.set_calculation_options(self.workbook.iteration, self.workbook.full_precision)?;
        if snapshot.time_zone != self.calculation_time_zone
            && self.workbook.calculation_mode.calculates_on_edit()
        {
            restored.recalculate()?;
        }
        Ok(restored)
    }

    /// Whether [`HeadlessWorkbook::undo`] has a write to take back.
    pub fn can_undo(&self) -> bool {
        !self.history.is_empty()
    }

    /// Whether [`HeadlessWorkbook::redo`] has an undone write to reapply.
    pub fn can_redo(&self) -> bool {
        !self.future.is_empty()
    }

    /// Takes back the last write — the recalculation that followed it
    /// included. A changed host time zone refreshes the restored caches before
    /// applying the snapshot; otherwise the original bytes are restored exactly.
    /// Returns `false`, changing nothing, when there is nothing to undo.
    pub fn undo(&mut self) -> Result<bool> {
        if self.undo_typing()? {
            return Ok(true);
        }
        let Some(previous) = self.history.last().cloned() else {
            return Ok(false);
        };
        let restored = self.restored_snapshot(&previous)?;
        self.history.pop();
        self.adopt(restored.workbook);
        let current = HistorySnapshot {
            bytes: std::mem::replace(&mut self.source, restored.source),
            time_zone: std::mem::replace(&mut self.source_time_zone, restored.source_time_zone),
            filter_row_state: std::mem::replace(
                &mut self.filter_row_state,
                restored.filter_row_state,
            ),
            typed: None,
        };
        self.future.push(std::sync::Arc::new(current));
        self.sheet_states = restored.sheet_states;
        self.prune_range_grants();
        self.automatic_height_base = restored.automatic_height_base;
        self.range_auth_generation = self.range_auth_generation.wrapping_add(1);
        self.carry_calc_session()?;
        Ok(true)
    }

    /// Takes back the last write in place when it was typing the model took
    /// in place (see [`Self::swap_typing`]). `false`, changing nothing,
    /// otherwise.
    fn undo_typing(&mut self) -> Result<bool> {
        let Some(previous) = self.history.last().cloned() else {
            return Ok(false);
        };
        let Some(current) = self.swap_typing(&previous)? else {
            return Ok(false);
        };
        self.history.pop();
        self.future.push(std::sync::Arc::new(current));
        Ok(true)
    }

    /// Reapplies in place typing that [`Self::undo_typing`] took back.
    fn redo_typing(&mut self) -> Result<bool> {
        let Some(next) = self.future.last().cloned() else {
            return Ok(false);
        };
        let Some(current) = self.swap_typing(&next)? else {
            return Ok(false);
        };
        self.future.pop();
        self.history.push(std::sync::Arc::new(current));
        Ok(true)
    }

    /// Goes to `target`, one typing write away, in the time zone and
    /// calculation settings still in force: the bytes swapped and the cells
    /// that differ put in the model, rather than the package read again.
    /// Gives the snapshot that leads back; `None`, changing nothing, when
    /// more than that sets the two apart.
    fn swap_typing(&mut self, target: &HistorySnapshot) -> Result<Option<HistorySnapshot>> {
        let Some(reversal) = target.typed.as_ref().filter(|reversal| {
            target.time_zone == self.calculation_time_zone
                && reversal.calculation
                    == (
                        self.workbook.calculation_mode,
                        self.workbook.calculate_on_save,
                    )
        }) else {
            return Ok(None);
        };
        let left_print = jade_opc::package_fingerprint(&self.source)?;
        if left_print != reversal.after {
            return Ok(None);
        }
        // Validate both packages before changing the source or the model.
        let target_print = jade_opc::package_fingerprint(&target.bytes)?;
        let left = std::mem::replace(&mut self.source, target.bytes.clone());
        // Typing changed values only: what each sheet protects is as it was.
        self.carry_sheet_states(&left_print, &target_print);
        let inverse = reversal.inverse(&self.workbook, target_print.clone());
        reversal.apply(&mut self.workbook);
        // The engine's model follows, unless a formula was typed over: it is
        // then still in step with the package left, should that come back.
        let holds_formula = |typed: &TypedCell| {
            typed
                .cell
                .as_ref()
                .is_some_and(|cell| cell.formula.is_some())
        };
        if let Some((print, session)) = &mut self.calc_session {
            if *print == left_print
                && !reversal.cells.iter().any(holds_formula)
                && !inverse.cells.iter().any(holds_formula)
            {
                session.put_back(
                    reversal.cells.iter().map(|typed| {
                        let cell = typed.cell.as_ref();
                        let value = cell.map_or(CellValue::Empty, |cell| cell.value.clone());
                        (typed.sheet, typed.at, value)
                    }),
                    reversal.formulas.iter().map(|(sheet, at, _)| (*sheet, *at)),
                );
                print.clone_from(&target_print);
            }
        }
        // The view lays out again only the rows of the cells put back.
        let mut cells: Vec<(usize, CellRef)> = reversal
            .cells
            .iter()
            .map(|typed| (typed.sheet, typed.at))
            .collect();
        cells.extend(reversal.formulas.iter().map(|(sheet, at, _)| (*sheet, *at)));
        self.typed_changes = Some(TypedChanges {
            before: left_print,
            after: target_print,
            cells,
        });
        debug_assert_eq!(
            Some(&self.workbook),
            jade_xlsx_reader::read_xlsx(&self.source).ok().as_ref(),
            "typing taken back or reapplied in place reads as the package it gives"
        );
        let current = HistorySnapshot {
            bytes: left,
            time_zone: std::mem::replace(&mut self.source_time_zone, target.time_zone.clone()),
            filter_row_state: std::mem::replace(
                &mut self.filter_row_state,
                target.filter_row_state.clone(),
            ),
            typed: Some(inverse),
        };
        self.prune_range_grants();
        self.automatic_height_base = None;
        self.range_auth_generation = self.range_auth_generation.wrapping_add(1);
        Ok(Some(current))
    }

    /// Reapplies the last undone write. Returns `false` when there is none.
    pub fn redo(&mut self) -> Result<bool> {
        if self.redo_typing()? {
            return Ok(true);
        }
        let Some(next) = self.future.last().cloned() else {
            return Ok(false);
        };
        let restored = self.restored_snapshot(&next)?;
        self.future.pop();
        self.adopt(restored.workbook);
        let current = HistorySnapshot {
            bytes: std::mem::replace(&mut self.source, restored.source),
            time_zone: std::mem::replace(&mut self.source_time_zone, restored.source_time_zone),
            filter_row_state: std::mem::replace(
                &mut self.filter_row_state,
                restored.filter_row_state,
            ),
            typed: None,
        };
        self.history.push(std::sync::Arc::new(current));
        self.sheet_states = restored.sheet_states;
        self.prune_range_grants();
        self.automatic_height_base = restored.automatic_height_base;
        self.range_auth_generation = self.range_auth_generation.wrapping_add(1);
        self.carry_calc_session()?;
        Ok(true)
    }

    /// Runs an edit with the parts it writes packed at the fastest level: they
    /// stay in memory, and are written again by the next edit. Exporting
    /// packs them properly.
    pub(crate) fn packing_quickly<T>(
        &mut self,
        edit: impl FnOnce(&mut Self) -> Result<T>,
    ) -> Result<T> {
        let (result, written) = jade_opc::with_fast_compression(|| edit(self));
        self.fast_entries
            .extend(jade_opc::entry_fingerprints(&self.source, &written)?);
        result
    }

    /// Records the bytes a write is about to replace. A new write forks
    /// history, so the redo branch is dropped.
    fn remember(&mut self, before: Vec<u8>) {
        self.range_auth_generation = self.range_auth_generation.wrapping_add(1);
        self.refresh_sheet_states();
        if self.automatic_height_base.is_none() {
            self.automatic_height_base = Some(before.clone());
        }
        self.history.push(std::sync::Arc::new(HistorySnapshot {
            bytes: before,
            time_zone: self.source_time_zone.clone(),
            filter_row_state: self.filter_row_state.clone(),
            typed: None,
        }));
        self.future.clear();
        if self.history.len() > UNDO_LIMIT {
            self.history.remove(0);
        }
    }

    /// The stored snapshot, including everything written into it. History
    /// restores these exact bytes; use export_bytes for synchronized caches.
    pub fn bytes(&self) -> &[u8] {
        &self.source
    }

    /// Export with current chart caches without mutating the undo snapshot.
    pub fn export_bytes(&self) -> Result<Vec<u8>> {
        let bytes = if !self
            .workbook
            .sheets
            .iter()
            .any(|sheet| sheet.shapes.iter().any(|shape| shape.chart.is_some()))
        {
            self.source.clone()
        } else {
            jade_xlsx_writer::refresh_chart_caches(&self.source)?.0
        };
        if self.fast_entries.is_empty() {
            return Ok(bytes);
        }
        // What typing packed quickly leaves packed as well as anything else.
        Ok(jade_opc::recompress(&bytes, |name, crc, size| {
            self.fast_entries.contains(&(name.to_string(), crc, size))
        })?)
    }

    /// Puts a value in a cell.
    ///
    /// The write lands in the source bytes immediately and the model is reread
    /// from them, so a `get` after a `set` reports what was written rather than
    /// what was there — which is the behaviour a caller assumes and the one a
    /// buffered edit list would quietly break.
    pub fn set(&mut self, sheet: &str, reference: &str, value: CellInput) -> Result<()> {
        self.set_cells(sheet, &[(reference.to_string(), value)])
    }

    /// Puts values in several cells, patching the part once.
    pub fn set_cells(&mut self, sheet: &str, values: &[(String, CellInput)]) -> Result<()> {
        let values = values
            .iter()
            .map(|(reference, value)| (sheet.to_string(), reference.clone(), value.clone()))
            .collect::<Vec<_>>();
        self.set_workbook_cells(&values)
    }

    /// Puts values in several cells, each with a `cellXfs` style index to
    /// wear — `None` keeps the style the cell has. This is what a paste or a
    /// fill that carries formatting goes through.
    pub fn set_cells_styled(
        &mut self,
        sheet: &str,
        values: &[(String, CellInput, Option<u32>)],
    ) -> Result<()> {
        let values = values
            .iter()
            .map(|(reference, value, style)| {
                (sheet.to_string(), reference.clone(), value.clone(), *style)
            })
            .collect::<Vec<_>>();
        self.set_workbook_cells_styled(&values)
    }

    /// Puts values in several sheets as one atomic workbook update.
    ///
    /// Every selector and reference is validated before `self` changes. The
    /// writer patches a temporary package, so a failure in any sheet leaves all
    /// sheets and the export bytes untouched.
    pub fn set_workbook_cells(&mut self, values: &[(String, String, CellInput)]) -> Result<()> {
        let values = values
            .iter()
            .map(|(sheet, reference, value)| {
                (sheet.clone(), reference.clone(), value.clone(), None)
            })
            .collect::<Vec<_>>();
        self.set_workbook_cells_styled(&values)
    }

    /// [`Self::set_workbook_cells`] with a style index per cell.
    pub fn set_workbook_cells_styled(
        &mut self,
        values: &[(String, String, CellInput, Option<u32>)],
    ) -> Result<()> {
        let mut edits = Vec::with_capacity(values.len());
        for (sheet, reference, value, style_index) in values {
            let index = self.sheet_index(sheet)?;
            let parsed = CellRef::parse(reference)
                .map_err(|_| HeadlessError::BadReference(reference.clone()))?;
            edits.push((
                index,
                CellEdit {
                    reference: parsed,
                    value: match value {
                        CellInput::Number(number) => NewValue::Number(*number),
                        CellInput::Text(text) => NewValue::Text(text.clone()),
                        CellInput::Bool(flag) => NewValue::Bool(*flag),
                        CellInput::Error(error) => NewValue::Error(error.clone()),
                        // Stored as Excel stores it: `_xlfn.` before the
                        // newer functions, `_xlpm.` on LET/LAMBDA names.
                        CellInput::Formula(formula) => {
                            NewValue::Formula(jade_xlsx_calc::formula_text::to_file_formula(
                                formula.strip_prefix('=').unwrap_or(formula),
                            ))
                        }
                        CellInput::Blank => NewValue::Blank,
                    },
                    style_index: *style_index,
                },
            ));
        }
        // What a person types, fills or clears: a protected sheet's locked
        // cells refuse it.
        for (index, edit) in &edits {
            self.guard_cells(*index, [edit.reference])?;
        }
        self.write_edits(edits)
    }

    /// Refuses `what` on a protected sheet unless its protection allows it,
    /// as Excel does.
    fn guard(
        &self,
        index: usize,
        what: &'static str,
        allowed: impl Fn(&jade_xlsx_reader::SheetProtection) -> bool,
    ) -> Result<()> {
        let sheet = &self.workbook.sheets[index];
        match &sheet.protection {
            Some(protection) if !allowed(protection) => Err(HeadlessError::Protected {
                sheet: sheet.name.clone(),
                what,
            }),
            _ => Ok(()),
        }
    }

    /// Refuses changing a cell of a protected sheet unless its format
    /// unlocks it: cells are locked by default, empty ones included.
    fn guard_cells(&self, index: usize, cells: impl IntoIterator<Item = CellRef>) -> Result<()> {
        let sheet = &self.workbook.sheets[index];
        if sheet.protection.is_none() {
            return Ok(());
        }
        let formats = &self.workbook.styles.cell_formats;
        for at in cells {
            let style = effective_style(sheet, at) as usize;
            if !formats.get(style).is_some_and(|format| format.unlocked)
                && !self.cell_in_editable_range(index, at)
            {
                return Err(HeadlessError::Protected {
                    sheet: sheet.name.clone(),
                    what: "the cell is locked",
                });
            }
        }
        Ok(())
    }

    /// One atomic write of edits across sheets: one undo step, then a
    /// best-effort recalculation.
    fn write_edits(&mut self, edits: Vec<(usize, CellEdit)>) -> Result<()> {
        self.write_edits_with_styles(edits, None)
    }

    /// [`Self::write_edits`] with a new styles part to land alongside, so
    /// the `xf` indices the edits name exist in the file they go into.
    fn write_edits_with_styles(
        &mut self,
        edits: Vec<(usize, CellEdit)>,
        styles: Option<(String, String)>,
    ) -> Result<()> {
        self.write_edits_with_parts(edits, styles, Vec::new())
    }

    /// A CSE array is one value-editing unit. Count only explicit writes in
    /// the batch, so a tiny edit cannot expand a huge declared file range.
    /// Formatting-only edits may change individual cells.
    fn guard_legacy_array_edits(&self, edits: &[(usize, CellEdit)]) -> Result<()> {
        let writes: HashSet<_> = edits
            .iter()
            .filter(|(_, edit)| !matches!(edit.value, NewValue::Unchanged))
            .map(|(index, edit)| (*index, edit.reference))
            .collect();
        for (index, sheet) in self.workbook.sheets.iter().enumerate() {
            for array in sheet
                .array_formulas
                .iter()
                .filter(|array| array.kind == jade_xlsx_reader::ArrayFormulaKind::Legacy)
            {
                let range = array.range;
                let count = writes
                    .iter()
                    .filter(|(at, cell)| {
                        *at == index
                            && (range.start.column..=range.end.column).contains(&cell.column)
                            && (range.start.row..=range.end.row).contains(&cell.row)
                    })
                    .count() as u64;
                let area = (u64::from(range.end.column) - u64::from(range.start.column) + 1)
                    * (u64::from(range.end.row) - u64::from(range.start.row) + 1);
                if count != 0 && count != area {
                    return Err(HeadlessError::PartialLegacyArray {
                        sheet: sheet.name.clone(),
                        range: format_range(range),
                    });
                }
            }
        }
        Ok(())
    }

    /// Edits that write into an array formula's spill block it, as typing
    /// over a spilled cell does in Excel: the rest of the spill is cleared and
    /// the anchor's range shrinks to the anchor, so the next recalculation
    /// reads `#SPILL!` there until the cell is cleared again. Rewriting the
    /// anchor itself clears its spill too. Returns the edits with those
    /// blanks added, and the ranges to shrink after writing them.
    fn block_spills(
        &self,
        mut edits: Vec<(usize, CellEdit)>,
    ) -> (
        Vec<(usize, CellEdit)>,
        Vec<jade_xlsx_writer::spills::SheetSpills>,
    ) {
        use jade_xlsx_writer::spills::{ArrayRange, SheetSpills};
        let mut blocked: BTreeMap<usize, SheetSpills> = BTreeMap::new();
        let value_writes: HashSet<(usize, CellRef)> = edits
            .iter()
            .filter(|(_, edit)| !matches!(edit.value, NewValue::Unchanged))
            .map(|(index, edit)| (*index, edit.reference))
            .collect();
        let edit_positions: std::collections::HashMap<_, _> = edits
            .iter()
            .enumerate()
            .map(|(position, (index, edit))| ((*index, edit.reference), position))
            .collect();
        let mut blanks = Vec::new();
        for (index, sheet) in self.workbook.sheets.iter().enumerate() {
            for array in &sheet.array_formulas {
                let rewrites_anchor = value_writes.contains(&(index, array.anchor));
                let into_spill = value_writes
                    .iter()
                    .any(|(at, cell)| *at == index && array.outputs_to(*cell));
                if !rewrites_anchor && !into_spill {
                    continue;
                }
                for row in array.range.start.row..=array.range.end.row {
                    for column in array.range.start.column..=array.range.end.column {
                        let cell = CellRef::new(column, row);
                        if array.outputs_to(cell)
                            && !value_writes.contains(&(index, cell))
                            && self.cached_value(index, cell) != CellValue::Empty
                        {
                            if let Some(position) = edit_positions.get(&(index, cell)) {
                                let edit = &mut edits[*position].1;
                                // A formatting-only edit at this output must also
                                // clear its stale value when another cell blocks
                                // the spill; keep its requested style intact.
                                edit.value = NewValue::Blank;
                            } else {
                                blanks.push((
                                    index,
                                    CellEdit {
                                        reference: cell,
                                        value: NewValue::Blank,
                                        style_index: None,
                                    },
                                ));
                            }
                        }
                    }
                }
                if !rewrites_anchor {
                    let part_name = sheet.part_name.clone();
                    blocked
                        .entry(index)
                        .or_insert_with(|| SheetSpills {
                            part_name,
                            values: Vec::new(),
                            ranges: Vec::new(),
                        })
                        .ranges
                        .push(ArrayRange {
                            anchor: array.anchor,
                            range: CellRange {
                                start: array.anchor,
                                end: array.anchor,
                            },
                        });
                }
            }
        }
        edits.extend(blanks);
        (edits, blocked.into_values().collect())
    }

    /// [`Self::write_edits_with_styles`] with further parts replaced
    /// wholesale in the same write — a sheet part whose merge list changed
    /// alongside the cells the merge cleared. The cell edits patch the
    /// replaced text.
    fn write_edits_with_parts(
        &mut self,
        edits: Vec<(usize, CellEdit)>,
        styles: Option<(String, String)>,
        extra_parts: Vec<(String, String)>,
    ) -> Result<()> {
        self.write_edits_with_base(edits, styles, extra_parts, None)
    }

    /// Use a prepared package for edits that also introduce relationships.
    /// History still records this editor's original package exactly once.
    fn write_edits_with_base(
        &mut self,
        edits: Vec<(usize, CellEdit)>,
        styles: Option<(String, String)>,
        extra_parts: Vec<(String, String)>,
        base: Option<&[u8]>,
    ) -> Result<()> {
        self.guard_legacy_array_edits(&edits)?;
        let (edits, blocked) = self.block_spills(edits);
        for (index, edit) in &edits {
            if !matches!(edit.value, NewValue::Unchanged) {
                jade_xlsx_writer::guard_pivot_values(
                    &self.workbook,
                    &self.workbook.sheets[*index].part_name,
                    CellRange {
                        start: edit.reference,
                        end: edit.reference,
                    },
                )?;
            }
        }
        let mut references = HashSet::with_capacity(edits.len());
        for (index, edit) in &edits {
            if !references.insert((*index, edit.reference)) {
                return Err(HeadlessError::DuplicateReference(format_reference(
                    edit.reference,
                )));
            }
        }
        // A table's header cells are its column names: typing into one
        // renames the column, as in Excel, and the name has to stay unique
        // and non-empty for Excel to open the file without repairing it.

        let mut grouped: BTreeMap<usize, Vec<CellEdit>> = BTreeMap::new();
        for (index, edit) in edits {
            grouped.entry(index).or_default().push(edit);
        }

        let mut sheets = grouped
            .into_iter()
            .map(|(index, cells)| SheetEdits {
                part_name: self.workbook.sheets[index].part_name.clone(),
                cells,
            })
            .collect::<Vec<_>>();
        let mut parts = extra_parts;
        let header_parts = jade_xlsx_writer::table::follow_table_headers(
            base.unwrap_or(&self.source),
            &self.workbook,
            &mut sheets,
        )?;
        let headers_changed = !header_parts.is_empty();
        parts.extend(header_parts);
        // Plain values typed over cells without formulas change nothing the
        // model derives from elsewhere: it takes them in place rather than
        // reading the whole package again.
        // Charts read their caches from cells, so a chart's model is reread
        // rather than taken in place.
        let charts = self
            .workbook
            .sheets
            .iter()
            .any(|sheet| sheet.shapes.iter().any(|shape| shape.chart.is_some()));
        let typed = !sheets.is_empty()
            && styles.is_none()
            && parts.is_empty()
            && base.is_none()
            && blocked.is_empty()
            && !headers_changed
            // Tables follow their cells, and pivot caches are refreshed from
            // them.
            && self.workbook.pivots.is_empty()
            && self.workbook.sheets.iter().all(|sheet| sheet.tables.is_empty())
            // Data tables are worked out again by a whole recalculation.
            && self
                .workbook
                .sheets
                .iter()
                .all(|sheet| sheet.data_tables.is_empty())
            && sheets.iter().all(|edits| {
                self.workbook
                    .sheets
                    .iter()
                    .find(|sheet| sheet.part_name == edits.part_name)
                    .is_some_and(|sheet| {
                        sheet.array_formulas.is_empty()
                            && edits.cells.iter().all(|edit| {
                                plain_value(&edit.value).is_some()
                                    && sheet
                                        .cell_at(edit.reference)
                                        .is_none_or(|cell| cell.formula.is_none())
                            })
                    })
            });
        let plain = typed && !charts;
        // Typed into a sheet that recalculates as it goes: the values and
        // the caches they change are written together.
        if typed
            && self.workbook.calculation_mode.calculates_on_edit()
            && self.write_typed_and_recalculated(&sheets, charts)?
        {
            return Ok(());
        }
        if !charts
            && parts.is_empty()
            && base.is_none()
            && blocked.is_empty()
            && self.write_formats(&sheets, styles.as_ref())?
        {
            return Ok(());
        }
        let mut written = jade_xlsx_writer::write_xlsx_with_parts(
            base.unwrap_or(&self.source),
            styles
                .as_ref()
                .map(|(name, xml)| (name.as_str(), xml.as_str())),
            &sheets,
            &parts,
        )?;
        if !blocked.is_empty() {
            written = jade_xlsx_writer::spills::write_spills(&written, &blocked, false)?;
        }
        if headers_changed {
            written = jade_xlsx_writer::tables::follow_column_names(
                base.unwrap_or(&self.source),
                &written,
            )?;
        }
        written = jade_xlsx_writer::tables::after_cell_entries(&self.workbook, &written, &sheets)?;
        written = jade_xlsx_writer::tables::follow_total_cells(&self.workbook, &written, &sheets)?;
        let entered = sheets
            .iter()
            .flat_map(|edits| {
                let index = self
                    .workbook
                    .sheets
                    .iter()
                    .position(|s| s.part_name == edits.part_name);
                edits
                    .cells
                    .iter()
                    .filter_map(move |edit| match (&edit.value, index) {
                        (NewValue::Formula(formula), Some(index)) => {
                            Some((index, edit.reference, formula.clone()))
                        }
                        _ => None,
                    })
            })
            .collect::<Vec<_>>();
        if !entered.is_empty() {
            let projected = jade_xlsx_reader::read_xlsx(&written)?;
            let mut marks = BTreeMap::<usize, Vec<jade_xlsx_writer::spills::ArrayRange>>::new();
            for (index, at) in
                jade_xlsx_calc::formulas_requiring_array_evaluation(&projected, &entered)?
            {
                marks
                    .entry(index)
                    .or_default()
                    .push(jade_xlsx_writer::spills::ArrayRange {
                        anchor: at,
                        range: CellRange { start: at, end: at },
                    });
            }
            if !marks.is_empty() {
                let marks = marks
                    .into_iter()
                    .map(|(index, ranges)| jade_xlsx_writer::spills::SheetSpills {
                        part_name: projected.sheets[index].part_name.clone(),
                        values: Vec::new(),
                        ranges,
                    })
                    .collect::<Vec<_>>();
                written = jade_xlsx_writer::spills::write_spills(&written, &marks, false)?;
            }
        }
        if plain {
            let mut workbook = std::mem::take(&mut self.workbook);
            for edits in &sheets {
                if let Some(sheet) = workbook
                    .sheets
                    .iter_mut()
                    .find(|sheet| sheet.part_name == edits.part_name)
                {
                    for edit in &edits.cells {
                        if let Some(value) = plain_value(&edit.value) {
                            put_value(sheet, edit.reference, value, edit.style_index);
                        }
                    }
                }
            }
            // Formulas reading the cells now hold stale caches, so the
            // writer asked for a full calculation on load.
            workbook.full_calculation_on_load = true;
            debug_assert_eq!(
                Some(&workbook),
                jade_xlsx_reader::read_xlsx(&written).ok().as_ref(),
                "values taken in place read as the written package does"
            );
            self.workbook = workbook;
        } else {
            self.adopt_written(&written)?;
        }
        let before = std::mem::replace(&mut self.source, written);
        // One undo step per write; the recalculation below folds into it.
        self.remember(before);

        // Best effort: an edit whose dependents use unsupported functions
        // still lands, and the file's own
        // `fullCalcOnLoad` keeps other applications honest about it.
        self.recalculate_after_edit();
        Ok(())
    }

    /// Cells given another format and nothing else: the model takes the
    /// indices and the grown style table in place, and since no value moves,
    /// nothing is recalculated. `false`, with nothing written, when the edits
    /// do more than that or something in the workbook reads formats.
    fn write_formats(
        &mut self,
        sheets: &[SheetEdits],
        styles: Option<&(String, String)>,
    ) -> Result<bool> {
        let formats_only = !sheets.is_empty()
            && sheets.iter().all(|edits| {
                edits.cells.iter().all(|edit| {
                    matches!(edit.value, NewValue::Unchanged) && edit.style_index.is_some()
                })
            });
        // `CELL` reports formats, and a pending calculation is done by any edit.
        if !formats_only
            || self.workbook.full_calculation_on_load
            || self
                .workbook
                .sheets
                .iter()
                .flat_map(|sheet| &sheet.rows)
                .flat_map(|row| &row.cells)
                .filter_map(|cell| cell.formula.as_deref())
                .any(|formula| formula.to_ascii_uppercase().contains("CELL("))
        {
            return Ok(false);
        }
        let grown = match styles {
            Some((_, xml)) => {
                let grown = jade_xlsx_reader::read_changed_styles(xml, &self.workbook.styles)?;
                if !styles_only_grew(&self.workbook.styles, &grown) {
                    return Ok(false);
                }
                Some(grown)
            }
            None => None,
        };
        let mut targets = Vec::with_capacity(sheets.len());
        for edits in sheets {
            let Some(index) = self
                .workbook
                .sheets
                .iter()
                .position(|sheet| sheet.part_name == edits.part_name)
            else {
                return Ok(false);
            };
            targets.push((index, edits));
        }
        let (written, fast) = jade_opc::with_fast_compression(|| {
            jade_xlsx_writer::write_xlsx_with_parts(
                &self.source,
                styles.map(|(name, xml)| (name.as_str(), xml.as_str())),
                sheets,
                &[],
            )
        });
        let written = written?;
        let print = jade_opc::package_fingerprint(&self.source)?;
        let after = jade_opc::package_fingerprint(&written)?;
        self.fast_entries
            .extend(jade_opc::entry_fingerprints(&written, &fast)?);
        let mut reversal = TypedReversal {
            after: after.clone(),
            cells: Vec::new(),
            formulas: Vec::new(),
            full_calculation_on_load: self.workbook.full_calculation_on_load,
            calculation: (
                self.workbook.calculation_mode,
                self.workbook.calculate_on_save,
            ),
            styles: None,
        };
        let mut cells = Vec::new();
        for (index, edits) in targets {
            let sheet = &mut self.workbook.sheets[index];
            for edit in &edits.cells {
                reversal
                    .cells
                    .push(TypedCell::of(sheet, index, edit.reference));
                cells.push((index, edit.reference));
                put_style(sheet, edit.reference, edit.style_index);
            }
        }
        if let Some(grown) = grown {
            reversal.styles = Some(std::mem::replace(&mut self.workbook.styles, grown));
        }
        debug_assert_eq!(
            Some(&self.workbook),
            jade_xlsx_reader::read_xlsx(&written).ok().as_ref(),
            "formats taken in place read as the written package does"
        );
        // No formula reads formats here, unless values are as displayed.
        if let Some((kept, _)) = &mut self.calc_session {
            if *kept == print && self.workbook.full_precision {
                kept.clone_from(&after);
            }
        }
        self.typed_changes = Some(TypedChanges {
            before: print,
            after,
            cells,
        });
        let before = std::mem::replace(&mut self.source, written);
        self.remember(before);
        if let Some(snapshot) = self.history.last_mut().and_then(std::sync::Arc::get_mut) {
            snapshot.typed = Some(reversal);
        }
        Ok(true)
    }

    /// Plain typed values (see [`Self::write_edits_with_base`]) and the
    /// recalculation they set off as one write: the values go into the
    /// model, the model is recalculated, and the edited sheets are patched
    /// with both and packed once, rather than packed after the edit and
    /// again after its recalculation. `false` when the recalculation spills
    /// or fails, the model holding the values and nothing written, for the
    /// usual two writes to follow.
    fn write_typed_and_recalculated(
        &mut self,
        sheets: &[SheetEdits],
        charts: bool,
    ) -> Result<bool> {
        if self
            .workbook
            .sheets
            .iter()
            .any(|sheet| !sheet.array_formulas.is_empty())
        {
            return Ok(false);
        }
        // What the values overwrite, for taking them back in place.
        let mut reversal = TypedReversal {
            after: Vec::new(),
            cells: Vec::new(),
            formulas: Vec::new(),
            full_calculation_on_load: self.workbook.full_calculation_on_load,
            calculation: (
                self.workbook.calculation_mode,
                self.workbook.calculate_on_save,
            ),
            styles: None,
        };
        for edits in sheets {
            if let Some(index) = self
                .workbook
                .sheets
                .iter()
                .position(|sheet| sheet.part_name == edits.part_name)
            {
                let sheet = &self.workbook.sheets[index];
                reversal.cells.extend(
                    edits
                        .cells
                        .iter()
                        .filter(|edit| plain_value(&edit.value).is_some())
                        .map(|edit| TypedCell::of(sheet, index, edit.reference)),
                );
            }
        }
        for edits in sheets {
            if let Some(sheet) = self
                .workbook
                .sheets
                .iter_mut()
                .find(|sheet| sheet.part_name == edits.part_name)
            {
                for edit in &edits.cells {
                    if let Some(value) = plain_value(&edit.value) {
                        put_value(sheet, edit.reference, value, edit.style_index);
                    }
                }
            }
        }
        self.workbook.full_calculation_on_load = true;
        let manual = self.manual_filter_rows();
        // The model kept from the last typing write, when nothing has written
        // the package since: only the values just typed go into it.
        let package = jade_opc::package_fingerprint(&self.source)?;
        // A workbook without a formula has nothing for typed values to
        // change but themselves: no model to build and evaluate.
        let calculates = self
            .workbook
            .sheets
            .iter()
            .flat_map(|sheet| &sheet.rows)
            .flat_map(|row| &row.cells)
            .any(|cell| cell.formula.is_some());
        let mut kept = None;
        if let Some((print, mut session)) = self.calc_session.take().filter(|_| calculates) {
            if print == package {
                let typed: Vec<(usize, CellRef, CellValue)> = sheets
                    .iter()
                    .filter_map(|edits| {
                        let index = self
                            .workbook
                            .sheets
                            .iter()
                            .position(|sheet| sheet.part_name == edits.part_name)?;
                        Some(edits.cells.iter().filter_map(move |edit| {
                            plain_value(&edit.value).map(|value| (index, edit.reference, value))
                        }))
                    })
                    .flatten()
                    .collect();
                let document = self.calculation_document();
                if let Ok(Some(outcome)) = jade_xlsx_calc::with_document(document, || {
                    jade_xlsx_calc::reevaluate(
                        &mut session,
                        &self.workbook,
                        &self.calculation_time_zone,
                        &manual,
                        &typed,
                        charts,
                    )
                }) {
                    kept = Some((outcome, session));
                }
            }
        }
        let (outcome, session) = match kept {
            Some((outcome, session)) => {
                debug_assert!(
                    self.answers_as_a_fresh_model(&outcome, &manual),
                    "the kept model answers as a model built afresh"
                );
                (
                    jade_xlsx_calc::Recalculated {
                        cells: outcome.cells,
                        ..Default::default()
                    },
                    Some(session),
                )
            }
            None if !calculates => (
                jade_xlsx_calc::Recalculated {
                    cells: Vec::new(),
                    skipped: Vec::new(),
                    spills: Vec::new(),
                    dependencies: None,
                },
                None,
            ),
            None => match jade_xlsx_calc::with_document(self.calculation_document(), || {
                jade_xlsx_calc::evaluate_keeping(
                    &self.workbook,
                    &self.calculation_time_zone,
                    &manual,
                )
            }) {
                Ok(evaluated) => evaluated,
                Err(_) => return Ok(false),
            },
        };
        if !outcome.spills.is_empty() {
            return Ok(false);
        }
        let typed_cells: Vec<(usize, CellRef)> = sheets
            .iter()
            .filter_map(|edits| {
                let index = self
                    .workbook
                    .sheets
                    .iter()
                    .position(|sheet| sheet.part_name == edits.part_name)?;
                Some(edits.cells.iter().map(move |edit| (index, edit.reference)))
            })
            .flatten()
            .collect();
        let mut grouped: BTreeMap<usize, Vec<CachedValueEdit>> = BTreeMap::new();
        let mut updates = Vec::new();
        // Every formula the engine answered, for the charts reading them.
        let mut verified = jade_xlsx_writer::VerifiedChartCells::new();
        for cell in &outcome.cells {
            let value = match &cell.value {
                CellValue::Number(number) => CachedValue::Number(*number),
                CellValue::Text(text) => CachedValue::Text(text.clone()),
                CellValue::Bool(flag) => CachedValue::Bool(*flag),
                CellValue::Error(error) => CachedValue::Error(error.clone()),
                CellValue::Empty => continue,
            };
            if charts {
                verified
                    .entry(self.workbook.sheets[cell.sheet].part_name.clone())
                    .or_default()
                    .insert(cell.reference);
            }
            if self.cached_value(cell.sheet, cell.reference) == cell.value {
                continue;
            }
            updates.push((cell.sheet, cell.reference, cell.value.clone()));
            grouped
                .entry(cell.sheet)
                .or_default()
                .push(CachedValueEdit {
                    reference: cell.reference,
                    value,
                });
        }
        let complete = outcome.skipped.is_empty();
        let changed_formulas: Vec<(usize, CellRef)> = updates
            .iter()
            .map(|(index, reference, _)| (*index, *reference))
            .collect();
        let in_place = !charts
            && updates.iter().all(|(index, reference, _)| {
                self.workbook.sheets[*index]
                    .cell_at(*reference)
                    .is_some_and(|found| found.formula.is_some())
            });
        let cached: Vec<SheetCachedValues> = grouped
            .into_iter()
            .map(|(index, cells)| SheetCachedValues {
                part_name: self.workbook.sheets[index].part_name.clone(),
                cells,
            })
            .collect();
        // Packed quickly: typing writes the edited sheets on every entry, and
        // an export packs them properly.
        let edited: Vec<String> = sheets.iter().map(|edits| edits.part_name.clone()).collect();
        let known: Vec<String> = jade_opc::entry_fingerprints(&self.source, &edited)?
            .into_iter()
            .filter(|entry| self.ordered_sheets.contains(entry))
            .map(|(name, _, _)| name)
            .collect();
        let ordered = |part: &str| known.iter().any(|name| name == part);
        let (written, fast) = jade_opc::with_fast_compression(|| {
            jade_xlsx_writer::write_edits_with_cached_values(
                &self.source,
                sheets,
                &cached,
                complete,
                &verified,
                &ordered,
            )
        });
        let written = match written {
            Ok((written, in_order)) => {
                self.fast_entries
                    .extend(jade_opc::entry_fingerprints(&written, &fast)?);
                self.ordered_sheets
                    .extend(jade_opc::entry_fingerprints(&written, &in_order)?);
                written
            }
            Err(error) => {
                // The model already holds the values; take it back.
                self.workbook = jade_xlsx_reader::read_xlsx(&self.source)?;
                return Err(error.into());
            }
        };
        if in_place {
            for (index, reference, value) in updates {
                if let Some(cell) = self.workbook.sheets[index].cell_at_mut(reference) {
                    reversal.formulas.push((
                        index,
                        reference,
                        std::mem::replace(&mut cell.value, value),
                    ));
                }
            }
            if complete {
                self.workbook.full_calculation_on_load = false;
            }
            debug_assert_eq!(
                Some(&self.workbook),
                jade_xlsx_reader::read_xlsx(&written).ok().as_ref(),
                "typed values and their recalculation taken in place read as written"
            );
        } else {
            self.workbook = jade_xlsx_reader::read_xlsx(&written)?;
        }
        let after = jade_opc::package_fingerprint(&written)?;
        let mut cells: Vec<(usize, CellRef)> = typed_cells.clone();
        cells.extend(changed_formulas);
        self.typed_changes = Some(TypedChanges {
            before: package,
            after: after.clone(),
            cells,
        });
        // Typing changed values only: what each sheet protects is as it was.
        if let Some(changes) = &self.typed_changes {
            let (before, after) = (changes.before.clone(), changes.after.clone());
            self.carry_sheet_states(&before, &after);
        }
        reversal.after = after.clone();
        if let Some(session) = session {
            self.calc_session = Some((after, session));
        }
        let before = std::mem::replace(&mut self.source, written);
        self.remember(before);
        if in_place {
            if let Some(snapshot) = self.history.last_mut().and_then(std::sync::Arc::get_mut) {
                snapshot.typed = Some(reversal);
            }
        }
        self.source_time_zone = self.calculation_time_zone.clone();
        Ok(true)
    }

    /// Whether every formula holds its value still, after a write to the
    /// package `before` that left the cells and the hidden rows as they were:
    /// the model kept in step with that package says so, and stays in step.
    /// `false` when there is none, or a formula now gives something else.
    pub(crate) fn values_stand_since(
        &mut self,
        before: &[jade_opc::EntryFingerprint],
    ) -> Result<bool> {
        let Some((print, mut session)) = self.calc_session.take() else {
            return Ok(false);
        };
        if print != before
            || !self.workbook.calculation_mode.calculates_on_edit()
            || self.workbook.full_calculation_on_load
            || self
                .workbook
                .sheets
                .iter()
                .any(|sheet| sheet.shapes.iter().any(|shape| shape.chart.is_some()))
        {
            return Ok(false);
        }
        let manual = self.manual_filter_rows();
        let document = self.calculation_document();
        let outcome = jade_xlsx_calc::with_document(document, || {
            jade_xlsx_calc::reevaluate(
                &mut session,
                &self.workbook,
                &self.calculation_time_zone,
                &manual,
                &[],
                false,
            )
        });
        let Ok(Some(outcome)) = outcome else {
            return Ok(false);
        };
        let stands = |cell: &jade_xlsx_calc::ComputedCell| {
            self.cached_value(cell.sheet, cell.reference) == cell.value
        };
        if !outcome.cells.iter().all(stands) {
            return Ok(false);
        }
        debug_assert!(
            self.answers_as_a_fresh_model(&outcome, &manual),
            "the kept model answers as a model built afresh"
        );
        self.calc_session = Some((jade_opc::package_fingerprint(&self.source)?, session));
        Ok(true)
    }

    /// Whether the kept model's answer is what evaluating the workbook from
    /// its cells gives, the formulas it left alone holding their values. Where
    /// one gives something else every time, there is nothing to compare.
    fn answers_as_a_fresh_model(
        &self,
        outcome: &jade_xlsx_calc::Reevaluated,
        manual: &BTreeMap<String, HashSet<u32>>,
    ) -> bool {
        let changes_by_itself = |(_, _, formula): (_, _, &Option<String>)| {
            formula.as_deref().is_some_and(|formula| {
                let formula = formula.to_ascii_uppercase();
                formula.contains("RAND") || formula.contains("NOW(")
            })
        };
        let mut cells = self.workbook.sheets.iter().flat_map(holding_cells);
        if cells.any(changes_by_itself) {
            return true;
        }
        let Ok(fresh) = jade_xlsx_calc::evaluate_with_manual_filter_rows(
            &self.workbook,
            &self.calculation_time_zone,
            manual,
        ) else {
            return false;
        };
        if outcome.every {
            return outcome.cells == fresh.cells;
        }
        let mut again = outcome.cells.iter().peekable();
        let same = fresh.cells.iter().all(|cell| {
            let found = again
                .next_if(|found| (found.sheet, found.reference) == (cell.sheet, cell.reference));
            match found {
                Some(found) => found == cell,
                None => self.cached_value(cell.sheet, cell.reference) == cell.value,
            }
        });
        same && again.next().is_none()
    }

    /// The cells the last write changed when it was typing — the values typed
    /// and the formulas they recalculated, by sheet index — and nothing has
    /// written the workbook since; `None` otherwise. Taken once: a view lays
    /// out again only those cells' rows rather than the whole sheet.
    ///
    /// Each call also notes the package as the one the view now shows, so
    /// the changes come back only when that typing write is all that
    /// happened since the view last asked — not one write among several.
    pub fn take_typed_changes(&mut self) -> Option<Vec<(usize, CellRef)>> {
        let now = jade_opc::package_fingerprint(&self.source).ok();
        let shown = std::mem::replace(&mut self.laid_out, now.clone());
        let changes = self.typed_changes.take()?;
        (now.as_ref() == Some(&changes.after) && shown.as_ref() == Some(&changes.before))
            .then_some(changes.cells)
    }

    /// What tells the workbook as it is now from any other: a view laid out
    /// from one with the same shows this one.
    pub fn package_fingerprint(&self) -> Option<PackageFingerprint> {
        jade_opc::package_fingerprint(&self.source).ok()
    }

    /// The workbook the last write or Undo replaced, when it is still at hand,
    /// with its [`Self::package_fingerprint`]: a view of it can be brought up
    /// to date from what differs.
    pub fn replaced_workbook(&self) -> Option<(&PackageFingerprint, &Workbook)> {
        self.displaced
            .as_ref()
            .map(|(package, workbook)| (package, workbook))
    }

    /// Rows hidden by hand under each sheet's filter, which SUBTOTAL skips.
    fn manual_filter_rows(&self) -> BTreeMap<String, HashSet<u32>> {
        self.filter_row_state
            .iter()
            .map(|(sheet, state)| {
                (
                    sheet.clone(),
                    state.manual.difference(&state.filtered).copied().collect(),
                )
            })
            .collect()
    }

    /// Replaces whole parts — one undo step, no recalculation, since no
    /// cell changed.
    fn replace_parts(&mut self, parts: Vec<(String, String)>) -> Result<()> {
        self.packing_quickly(|book| {
            let written = jade_xlsx_writer::write_xlsx_with_parts(&book.source, None, &[], &parts)?;
            book.replace_source(written)
        })
    }

    /// Changes the sheet's page header and footer: each section given is
    /// set (`Some(None)` clears it), each left out is kept. One undo step.
    pub fn set_header_footer(
        &mut self,
        sheet: &str,
        change: &HeaderFooterChange,
    ) -> Result<HeaderFooterView> {
        if change.is_empty() {
            return Err(HeadlessError::EmptyHeaderFooterChange);
        }
        let index = self.sheet_index(sheet)?;
        let sheet_model = &self.workbook.sheets[index];
        let mut header_footer = sheet_model.header_footer.clone().unwrap_or(HeaderFooter {
            scale_with_doc: true,
            align_with_margins: true,
            ..HeaderFooter::default()
        });
        let apply = |slot: &mut Option<String>, value: &Option<Option<String>>| {
            if let Some(value) = value {
                *slot = value.clone().filter(|text| !text.is_empty());
            }
        };
        apply(&mut header_footer.odd_header, &change.odd_header);
        apply(&mut header_footer.odd_footer, &change.odd_footer);
        apply(&mut header_footer.even_header, &change.even_header);
        apply(&mut header_footer.even_footer, &change.even_footer);
        apply(&mut header_footer.first_header, &change.first_header);
        apply(&mut header_footer.first_footer, &change.first_footer);
        if let Some(flag) = change.different_odd_even {
            header_footer.different_odd_even = flag;
        }
        if let Some(flag) = change.different_first {
            header_footer.different_first = flag;
        }
        if let Some(flag) = change.scale_with_doc {
            header_footer.scale_with_doc = flag;
        }
        if let Some(flag) = change.align_with_margins {
            header_footer.align_with_margins = flag;
        }

        let package = jade_opc::OpcPackage::open(&self.source)?;
        let part_name = sheet_model.part_name.clone();
        let xml = package
            .part_str(&part_name)?
            .ok_or_else(|| jade_xlsx_writer::WriteError::MissingPart(part_name.clone()))?;
        let patched = jade_xlsx_writer::set_header_footer(&xml, &header_footer)?;
        self.replace_parts(vec![(part_name, patched)])?;
        Ok(self.workbook.sheets[index]
            .header_footer
            .as_ref()
            .map(header_footer_view)
            .unwrap_or_default())
    }

    /// View ▸ Freeze Panes: keeps `frozen.columns` on the left and
    /// `frozen.rows` at the top of the sheet's first view in place while the
    /// rest scrolls; `None` unfreezes. A view setting, so a protected sheet
    /// allows it as Excel does. One undo step.
    pub fn set_freeze_panes(&mut self, sheet: &str, frozen: Option<Frozen>) -> Result<()> {
        let index = self.sheet_index(sheet)?;
        let part_name = self.workbook.sheets[index].part_name.clone();
        let package = jade_opc::OpcPackage::open(&self.source)?;
        let xml = package
            .part_str(&part_name)?
            .ok_or_else(|| jade_xlsx_writer::WriteError::MissingPart(part_name.clone()))?;
        let patched = jade_xlsx_writer::freeze_panes::set_freeze_pane(&xml, frozen)?;
        if patched == xml {
            return Ok(());
        }
        self.replace_parts(vec![(part_name, patched)])
    }

    /// Formulas ▸ Show Formulas (⌃`): the sheet's cells show their formulas,
    /// or (`on` false) what they work out to again. One undo step; `false`
    /// when it is already so.
    pub fn set_show_formulas(&mut self, sheet: &str, on: bool) -> Result<bool> {
        let index = self.sheet_index(sheet)?;
        if self.workbook.sheets[index].show_formulas == on {
            return Ok(false);
        }
        let part_name = self.workbook.sheets[index].part_name.clone();
        let xml = jade_opc::read_part_str(&self.source, &part_name)?
            .ok_or_else(|| jade_xlsx_writer::WriteError::MissingPart(part_name.clone()))?;
        let patched = jade_xlsx_writer::sheet_view::set_show_formulas(&xml, on)?;
        if patched == xml {
            return Ok(false);
        }
        self.replace_parts(vec![(part_name, patched)])?;
        Ok(true)
    }

    /// Excel's "Show a zero in cells that have zero value" for `sheet`:
    /// off, cells worth zero show nothing. One undo step; `false` when it
    /// is already so.
    pub fn set_show_zeros(&mut self, sheet: &str, on: bool) -> Result<bool> {
        let index = self.sheet_index(sheet)?;
        if self.workbook.sheets[index].show_zeros == on {
            return Ok(false);
        }
        let part_name = self.workbook.sheets[index].part_name.clone();
        let xml = jade_opc::read_part_str(&self.source, &part_name)?
            .ok_or_else(|| jade_xlsx_writer::WriteError::MissingPart(part_name.clone()))?;
        let patched = jade_xlsx_writer::sheet_view::set_show_zeros(&xml, on)?;
        if patched == xml {
            return Ok(false);
        }
        self.replace_parts(vec![(part_name, patched)])?;
        Ok(true)
    }

    /// View ▸ Gridlines for `sheet`: the lines between cells shown, or
    /// (`on` false) hidden. One undo step; `false` when it is already so.
    pub fn set_show_grid_lines(&mut self, sheet: &str, on: bool) -> Result<bool> {
        let index = self.sheet_index(sheet)?;
        if self.workbook.sheets[index].show_grid_lines == on {
            return Ok(false);
        }
        self.patch_sheet_part(index, |xml| {
            jade_xlsx_writer::sheet_view::set_show_grid_lines(xml, on)
        })
    }

    /// View ▸ Headings for `sheet`: the row numbers and column letters
    /// shown, or (`on` false) hidden. One undo step; `false` when it is
    /// already so.
    pub fn set_show_headers(&mut self, sheet: &str, on: bool) -> Result<bool> {
        let index = self.sheet_index(sheet)?;
        if self.workbook.sheets[index].show_headers == on {
            return Ok(false);
        }
        self.patch_sheet_part(index, |xml| {
            jade_xlsx_writer::sheet_view::set_show_headers(xml, on)
        })
    }

    /// The sheet part at `index` rewritten by `patch` as one undo step;
    /// `false` when it comes back unchanged.
    fn patch_sheet_part(
        &mut self,
        index: usize,
        patch: impl FnOnce(&str) -> jade_xlsx_writer::Result<String>,
    ) -> Result<bool> {
        let part_name = self.workbook.sheets[index].part_name.clone();
        let xml = jade_opc::read_part_str(&self.source, &part_name)?
            .ok_or_else(|| jade_xlsx_writer::WriteError::MissingPart(part_name.clone()))?;
        let patched = patch(&xml)?;
        if patched == xml {
            return Ok(false);
        }
        self.replace_parts(vec![(part_name, patched)])?;
        Ok(true)
    }

    /// View ▸ Page Break Preview for `sheet`, saved with it so the file
    /// opens in that view, or the normal view again. `false` when it is
    /// already so.
    pub fn set_page_break_preview(&mut self, sheet: &str, on: bool) -> Result<bool> {
        let index = self.sheet_index(sheet)?;
        if self.workbook.sheets[index].page_break_preview == on {
            return Ok(false);
        }
        let part_name = self.workbook.sheets[index].part_name.clone();
        let xml = jade_opc::read_part_str(&self.source, &part_name)?
            .ok_or_else(|| jade_xlsx_writer::WriteError::MissingPart(part_name.clone()))?;
        let patched = jade_xlsx_writer::sheet_view::set_page_break_preview(&xml, on)?;
        if patched == xml {
            return Ok(false);
        }
        self.replace_parts(vec![(part_name, patched)])?;
        Ok(true)
    }

    /// Ignore Error on the error button: `check` turned off for `range`,
    /// so its cells lose their green triangle. One undo step; `false` when
    /// the check is already off there.
    pub fn ignore_error(
        &mut self,
        sheet: &str,
        range: CellRange,
        check: ErrorCheck,
    ) -> Result<bool> {
        let index = self.sheet_index(sheet)?;
        let already = self.workbook.sheets[index]
            .ignored_errors
            .iter()
            .any(|entry| {
                let on = match check {
                    ErrorCheck::NumberStoredAsText => entry.number_stored_as_text,
                    ErrorCheck::EvalError => entry.eval_error,
                };
                on && entry
                    .ranges
                    .iter()
                    .any(|covered| covered.contains(range.start) && covered.contains(range.end))
            });
        if already {
            return Ok(false);
        }
        let part_name = self.workbook.sheets[index].part_name.clone();
        let xml = jade_opc::read_part_str(&self.source, &part_name)?
            .ok_or_else(|| jade_xlsx_writer::WriteError::MissingPart(part_name.clone()))?;
        let patched = jade_xlsx_writer::ignored_errors::ignore_error(&xml, range, check)?;
        self.replace_parts(vec![(part_name, patched)])?;
        Ok(true)
    }

    /// Page Layout ▸ Breaks: the sheet's manual page breaks on `axis`
    /// replaced by `breaks`, each the zero-based row (or column) it sits
    /// above (or left of); the breaks pagination placed stay. One undo step;
    /// `false` when they are already so.
    pub fn set_manual_breaks(
        &mut self,
        sheet: &str,
        axis: Axis,
        breaks: &std::collections::BTreeSet<u32>,
    ) -> Result<bool> {
        let index = self.sheet_index(sheet)?;
        self.guard(
            index,
            "page setup of a protected sheet cannot change",
            |_| false,
        )?;
        let part_name = self.workbook.sheets[index].part_name.clone();
        let package = jade_opc::OpcPackage::open(&self.source)?;
        let xml = package
            .part_str(&part_name)?
            .ok_or_else(|| jade_xlsx_writer::WriteError::MissingPart(part_name.clone()))?;
        let patched = jade_xlsx_writer::page_breaks::set_manual_breaks(&xml, axis, breaks)?;
        if patched == xml {
            return Ok(false);
        }
        self.replace_parts(vec![(part_name, patched)])?;
        Ok(true)
    }

    /// Data ▸ Group, Ungroup, Hide Detail and Show Detail on the rows or
    /// columns `first..=last` of `sheet`, written as Excel writes an outline.
    /// One undo step; `false` when it changes nothing. A protected sheet's
    /// outline cannot be changed, as in Excel.
    pub fn outline(
        &mut self,
        sheet: &str,
        axis: Axis,
        first: u32,
        last: u32,
        change: OutlineChange,
    ) -> Result<bool> {
        let index = self.sheet_index(sheet)?;
        self.guard(
            index,
            "the outline of a protected sheet cannot change",
            |_| false,
        )?;
        let model = &self.workbook.sheets[index];
        let marks = jade_xlsx_writer::outline::plan_outline(model, axis, first, last, change)?;
        self.write_outline_marks(index, vec![(axis, marks)])
    }

    /// Data ▸ Group ▸ Auto Outline: rows grouped under the formulas that
    /// sum the rows right above them, and columns under those summing the
    /// columns left of them, replacing the sheet's outline. One undo step;
    /// `false` when the outline is already so.
    pub fn auto_outline(&mut self, sheet: &str) -> Result<bool> {
        let index = self.sheet_index(sheet)?;
        self.guard(
            index,
            "the outline of a protected sheet cannot change",
            |_| false,
        )?;
        let (rows, columns) =
            jade_xlsx_writer::outline::plan_auto_outline(&self.workbook.sheets[index])?;
        self.write_outline_marks(index, vec![(Axis::Rows, rows), (Axis::Columns, columns)])
    }

    /// Data ▸ Ungroup ▸ Clear Outline on rows or columns: every level taken
    /// off, hidden ones left hidden. One undo step; `false` when there is
    /// none.
    pub fn clear_outline(&mut self, sheet: &str, axis: Axis) -> Result<bool> {
        let index = self.sheet_index(sheet)?;
        self.guard(
            index,
            "the outline of a protected sheet cannot change",
            |_| false,
        )?;
        let marks =
            jade_xlsx_writer::outline::plan_clear_outline(&self.workbook.sheets[index], axis)?;
        self.write_outline_marks(index, vec![(axis, marks)])
    }

    /// Writes outline marks on the sheet's rows and columns as one write.
    fn write_outline_marks(
        &mut self,
        index: usize,
        marks: Vec<(Axis, BTreeMap<u32, jade_xlsx_writer::outline::OutlineMark>)>,
    ) -> Result<bool> {
        if marks.iter().all(|(_, marks)| marks.is_empty()) {
            return Ok(false);
        }
        let model = &self.workbook.sheets[index];
        let part_name = model.part_name.clone();
        let mut package = jade_opc::OpcPackage::open(&self.source)?;
        let mut xml = package
            .part_str(&part_name)?
            .ok_or_else(|| jade_xlsx_writer::WriteError::MissingPart(part_name.clone()))?;
        for (axis, marks) in marks.iter().filter(|(_, marks)| !marks.is_empty()) {
            let deepest = jade_xlsx_writer::outline::deepest_level(model, *axis, marks);
            xml = jade_xlsx_writer::outline::write_outline(
                &xml,
                *axis,
                marks,
                deepest,
                model.default_rows_hidden,
                model
                    .default_column_width_chars
                    .map_or(DEFAULT_COLUMN_WIDTH, f64::from),
            )?;
        }
        package.replace(&part_name, xml.into_bytes());
        self.packing_quickly(|book| {
            let written = package.write()?;
            // Hidden detail changes what SUBTOTAL and AGGREGATE see.
            book.commit_axis_sizes(written)
        })?;
        Ok(true)
    }

    /// Puts a note (a legacy comment) on a cell, replacing the one it has.
    /// The comments and VML parts are created when the sheet has none. One
    /// undo step.
    pub fn set_note(
        &mut self,
        sheet: &str,
        reference: &str,
        text: &str,
        author: &str,
    ) -> Result<CommentView> {
        let index = self.sheet_index(sheet)?;
        let at = CellRef::parse(reference)
            .map_err(|_| HeadlessError::BadReference(reference.to_string()))?;
        self.guard_note(index, at, true)?;
        let part_name = self.workbook.sheets[index].part_name.clone();
        let mut package = jade_opc::OpcPackage::open(&self.source)?;
        jade_xlsx_writer::set_note(&mut package, &part_name, at, author, text)?;
        self.replace_package(package)?;
        self.workbook.sheets[index]
            .comment_at(at)
            .map(|comment| CommentView {
                author: comment.author.clone(),
                text: comment.text.clone(),
            })
            .ok_or_else(|| HeadlessError::BadReference(reference.to_string()))
    }

    /// Whether the comment on `reference` is a threaded comment, one that
    /// takes replies, rather than a note.
    pub fn has_comment_thread(&self, sheet: &str, reference: &str) -> Result<bool> {
        let index = self.sheet_index(sheet)?;
        let at = CellRef::parse(reference)
            .map_err(|_| HeadlessError::BadReference(reference.to_string()))?;
        if self.workbook.sheets[index].comment_at(at).is_none() {
            return Ok(false);
        }
        let package = jade_opc::OpcPackage::open(&self.source)?;
        Ok(jade_xlsx_writer::threads::has_thread(
            &package,
            &self.workbook.sheets[index].part_name,
            at,
        )?)
    }

    /// A reply by `author` to the threaded comment on a cell, dated `when`
    /// (`YYYY-MM-DDTHH:MM:SS`): it joins the thread, and the cell's comment
    /// reads it last. One undo step; `false`, changing nothing, when the
    /// cell has no threaded comment.
    pub fn reply_to_comment(
        &mut self,
        sheet: &str,
        reference: &str,
        author: &str,
        text: &str,
        when: &str,
    ) -> Result<bool> {
        let index = self.sheet_index(sheet)?;
        let at = CellRef::parse(reference)
            .map_err(|_| HeadlessError::BadReference(reference.to_string()))?;
        self.guard_note(index, at, true)?;
        let part_name = self.workbook.sheets[index].part_name.clone();
        let mut package = jade_opc::OpcPackage::open(&self.source)?;
        let when = format!("{}.00", when.trim_end_matches(".00"));
        if !jade_xlsx_writer::threads::reply_to_thread(
            &mut package,
            &part_name,
            at,
            author,
            text,
            &when,
        )? {
            return Ok(false);
        }
        self.replace_package(package)?;
        Ok(true)
    }

    /// Removes the note on a cell. `false`, changing nothing, when the cell
    /// has none.
    pub fn delete_note(&mut self, sheet: &str, reference: &str) -> Result<bool> {
        let index = self.sheet_index(sheet)?;
        let at = CellRef::parse(reference)
            .map_err(|_| HeadlessError::BadReference(reference.to_string()))?;
        self.guard_note(index, at, false)?;
        let part_name = self.workbook.sheets[index].part_name.clone();
        let mut package = jade_opc::OpcPackage::open(&self.source)?;
        if !jade_xlsx_writer::delete_note(&mut package, &part_name, at)? {
            return Ok(false);
        }
        self.replace_package(package)?;
        Ok(true)
    }

    /// Makes an edited package the workbook — one undo step, no
    /// recalculation, since no cell changed.
    fn replace_package(&mut self, package: jade_opc::OpcPackage) -> Result<()> {
        self.packing_quickly(|book| {
            let written = package.write()?;
            book.replace_source(written)
        })
    }

    fn replace_source(&mut self, written: Vec<u8>) -> Result<()> {
        self.adopt_written(&written)?;
        let before = std::mem::replace(&mut self.source, written);
        self.remember(before);
        self.carry_calc_session()
    }

    /// Puts `text` in the shape called `shape` (its name, `TextBox 1`, or
    /// its id) — one paragraph per line, in the font the shape's text had.
    /// One undo step.
    pub fn set_shape_text(&mut self, sheet: &str, shape: &str, text: &str) -> Result<ShapeView> {
        let index = self.sheet_index(sheet)?;
        let sheet_model = &self.workbook.sheets[index];
        let found = sheet_model
            .shape_named(shape)
            .ok_or_else(|| HeadlessError::NoSuchShape(shape.to_string()))?;
        if found.text.is_none() {
            return Err(HeadlessError::ShapeHasNoText(shape.to_string()));
        }
        let id = found.id;
        let (drawing_part, xml, _) =
            self.guarded_drawing(index, id, true, "editing shapes is not allowed")?;
        let patched = jade_xlsx_writer::set_shape_text(&xml, id, text)?
            .ok_or_else(|| HeadlessError::ShapeHasNoText(shape.to_string()))?;
        self.replace_parts(vec![(drawing_part, patched)])?;
        self.workbook.sheets[index]
            .shapes
            .iter()
            .find(|shape| shape.id == id)
            .map(shape_view)
            .ok_or_else(|| HeadlessError::NoSuchShape(shape.to_string()))
    }

    /// Continues the run in `source` into the rest of `target`, the way
    /// dragging the fill handle does: numbers as a linear series, a lone
    /// date by the day, counting text by its number, anything else as a
    /// repeated pattern with formulas moved. `target` has to be `source`
    /// grown along one axis. One write, and so one undo step; a target equal
    /// to the source writes nothing.
    pub fn fill(&mut self, sheet: &str, source: &str, target: &str) -> Result<FillSummary> {
        let index = self.sheet_index(sheet)?;
        let source_range = parse_range(source)?;
        let target_range = parse_range(target)?;
        if fill::fill_axis(source_range, target_range).is_none() {
            return Err(HeadlessError::FillShape {
                run: source.to_string(),
                target: target.to_string(),
            });
        }
        ensure_dense_result_fits(
            target_range.end.column - target_range.start.column + 1,
            target_range.end.row - target_range.start.row + 1,
        )?;

        let sheet = &self.workbook.sheets[index];
        let sheet_name = sheet.name.clone();
        let values = fill::plan_fill_with_date_system(
            sheet,
            &self.workbook.styles,
            source_range,
            target_range,
            self.workbook.date_system,
        )
        .into_iter()
        .map(|write| (format_reference(write.at), write.value, write.style_index))
        .collect::<Vec<_>>();
        if !values.is_empty() {
            self.set_cells_styled(&sheet_name, &values)?;
        }
        Ok(FillSummary {
            sheet: sheet_name,
            source: format_range(source_range),
            target: format_range(target_range),
            cells: values
                .into_iter()
                .map(|(reference, ..)| reference)
                .collect(),
        })
    }

    /// Excel's format painter: gives the cells of `target` the formats of
    /// `source`, tiled when the target is larger, and — when the target is a
    /// single cell — stamps the source's whole shape from it. Values,
    /// formulas and caches stay as they are. One write, one undo step.
    pub fn copy_format(
        &mut self,
        sheet: &str,
        source: &str,
        target: &str,
    ) -> Result<FormatSummary> {
        let index = self.sheet_index(sheet)?;
        self.guard(index, "formatting cells is not allowed", |p| p.format_cells)?;
        let source_range = parse_range(source)?;
        let mut target_range = parse_range(target)?;
        if target_range.start == target_range.end {
            target_range.end = CellRef::new(
                target_range.start.column + (source_range.end.column - source_range.start.column),
                target_range.start.row + (source_range.end.row - source_range.start.row),
            );
        }
        ensure_dense_result_fits(
            target_range.end.column - target_range.start.column + 1,
            target_range.end.row - target_range.start.row + 1,
        )?;

        let sheet = &self.workbook.sheets[index];
        let sheet_name = sheet.name.clone();
        let source_rows = source_range.end.row - source_range.start.row + 1;
        let source_columns = source_range.end.column - source_range.start.column + 1;
        let mut edits = Vec::new();
        for row in target_range.start.row..=target_range.end.row {
            for column in target_range.start.column..=target_range.end.column {
                let from = CellRef::new(
                    source_range.start.column
                        + (column - target_range.start.column) % source_columns,
                    source_range.start.row + (row - target_range.start.row) % source_rows,
                );
                edits.push((
                    index,
                    CellEdit {
                        reference: CellRef::new(column, row),
                        value: NewValue::Unchanged,
                        style_index: Some(effective_style(sheet, from)),
                    },
                ));
            }
        }
        let cells = edits
            .iter()
            .map(|(_, edit)| format_reference(edit.reference))
            .collect();
        self.write_edits(edits)?;
        Ok(FormatSummary {
            sheet: sheet_name,
            source: format_range(source_range),
            target: format_range(target_range),
            cells,
        })
    }

    /// Excel's Clear ▸ Clear Formats on the cells of `range`: each cell there
    /// that wears a style goes back to the default one, its value, formula
    /// and cache kept. Row and column defaults stay as they are. Returns how
    /// many cells changed; none, and nothing is written. One undo step.
    pub fn clear_formats(&mut self, sheet: &str, range: &str) -> Result<usize> {
        let index = self.sheet_index(sheet)?;
        self.guard(index, "formatting cells is not allowed", |p| p.format_cells)?;
        let range = parse_range(range)?;
        let model = &self.workbook.sheets[index];
        let mut edits = Vec::new();
        for row in &model.rows {
            if row.index < range.start.row || row.index > range.end.row {
                continue;
            }
            for cell in &row.cells {
                let column = cell.reference.column;
                if column < range.start.column || column > range.end.column {
                    continue;
                }
                if effective_style(model, cell.reference) != 0 {
                    edits.push((
                        index,
                        CellEdit {
                            reference: cell.reference,
                            value: NewValue::Unchanged,
                            style_index: Some(0),
                        },
                    ));
                }
            }
        }
        let count = edits.len();
        if count > 0 {
            self.write_edits(edits)?;
        }
        Ok(count)
    }

    /// Base formatting at the merged-cell anchor, independent of conditional styles
    /// and the display theme. Unresolved colors/number formats remain unspecified.
    pub fn format_at(&self, sheet_name: &str, reference: &str) -> Result<FormatChange> {
        let sheet = &self.workbook.sheets[self.sheet_index(sheet_name)?];
        let reference = CellRef::parse(reference)
            .map_err(|_| HeadlessError::BadReference(reference.to_string()))?;
        let reference = sheet
            .merge_at(reference)
            .map_or(reference, |range| range.start);
        let styles = &self.workbook.styles;
        let format = styles.cell_format(Some(effective_style(sheet, reference)));
        let font = format.and_then(|format| styles.font(format));
        let alignment = format.map(|format| format.alignment).unwrap_or_default();
        let color = |color| {
            jade_xlsx_layout::color::rgba(color)
                .filter(|rgba| rgba[3] == 255)
                .map(|rgba| format!("{:02X}{:02X}{:02X}", rgba[0], rgba[1], rgba[2]))
        };
        let fill = format.and_then(|format| styles.fill(format));
        let border = format.and_then(|format| styles.border(format));
        let fill_color = match fill.and_then(|fill| fill.pattern.as_deref()) {
            // A gradient is neither no fill nor one colour.
            _ if fill.is_some_and(|fill| fill.gradient.is_some()) => None,
            None | Some("none") => Some(String::new()),
            Some("solid") => fill.and_then(|fill| fill.foreground).and_then(color),
            _ => None,
        };
        Ok(FormatChange {
            locked: Some(!format.is_some_and(|f| f.unlocked)),
            formula_hidden: Some(format.is_some_and(|f| f.formula_hidden)),
            bold: Some(font.is_some_and(|font| font.bold)),
            italic: Some(font.is_some_and(|font| font.italic)),
            underline: Some(font.is_some_and(|font| font.underline)),
            strike: Some(font.is_some_and(|font| font.strike)),
            font_name: font.and_then(|font| font.name.clone()),
            font_size: font.and_then(|font| font.size_points),
            font_color: font.and_then(|font| font.color).and_then(color),
            fill_color,
            number_format: match format {
                None => Some("General".into()),
                Some(format) if format.number_format_id.is_none() => Some("General".into()),
                Some(format) => styles.number_format_code(format).map(str::to_owned),
            },
            horizontal: Some(alignment.horizontal),
            vertical: Some(alignment.vertical),
            wrap_text: Some(alignment.wrap_text),
            shrink_to_fit: Some(alignment.shrink_to_fit),
            indent: Some(alignment.indent),
            text_rotation: Some(alignment.text_rotation),
            border_left: Some(border_line(border.and_then(|b| b.left.as_ref()))),
            border_right: Some(border_line(border.and_then(|b| b.right.as_ref()))),
            border_top: Some(border_line(border.and_then(|b| b.top.as_ref()))),
            border_bottom: Some(border_line(border.and_then(|b| b.bottom.as_ref()))),
            border_diagonal: Some(border_line(border.and_then(|b| b.diagonal.as_ref()))),
            diagonal_up: Some(border.is_some_and(|b| b.diagonal_up)),
            diagonal_down: Some(border.is_some_and(|b| b.diagonal_down)),
        })
    }

    /// Changes how the cells of `range` look — bold, a fill, a number
    /// format, alignment — keeping what each cell has that the change does
    /// not name. Each distinct look in the range becomes one `cellXfs`
    /// entry, reused when the file already has it, so pressing bold twice
    /// adds nothing the second time. Values and formulas stay. One write,
    /// one undo step.
    pub fn set_format(
        &mut self,
        sheet: &str,
        range: &str,
        change: &FormatChange,
    ) -> Result<SetFormatSummary> {
        self.packing_quickly(|book| book.set_format_packed(sheet, range, change))
    }

    fn set_format_packed(
        &mut self,
        sheet: &str,
        range: &str,
        change: &FormatChange,
    ) -> Result<SetFormatSummary> {
        let index = self.sheet_index(sheet)?;
        self.guard(index, "formatting cells is not allowed", |p| p.format_cells)?;
        let range = parse_format_range(range)?;
        if change.is_empty() {
            return Err(HeadlessError::EmptyFormatChange);
        }

        let full_columns = range.start.column == 0
            && range.end.column == jade_xlsx_reader::model::MAX_COLUMN_COUNT - 1;
        let full_rows =
            range.start.row == 0 && range.end.row == jade_xlsx_reader::model::MAX_ROW_COUNT - 1;
        if full_columns || full_rows {
            let before = self.workbook.styles.cell_formats.len();
            let result = jade_xlsx_writer::format_axes(
                &self.source,
                &self.workbook,
                &self.workbook.sheets[index].name,
                range,
                change,
            )?;
            let cells = result.cells.into_iter().map(format_reference).collect();
            self.adopt_written(&result.bytes)?;
            let before_bytes = std::mem::replace(&mut self.source, result.bytes);
            self.remember(before_bytes);
            self.carry_calc_session()?;
            return Ok(SetFormatSummary {
                sheet: self.workbook.sheets[index].name.clone(),
                range: format_range(range),
                cells,
                styles_added: self
                    .workbook
                    .styles
                    .cell_formats
                    .len()
                    .saturating_sub(before),
            });
        }
        ensure_dense_result_fits(
            range.end.column - range.start.column + 1,
            range.end.row - range.start.row + 1,
        )?;

        let (part_name, mut styles_xml) = jade_xlsx_writer::styles_part(&self.source)?;
        let sheet_model = &self.workbook.sheets[index];
        let sheet_name = sheet_model.name.clone();
        let before = self.workbook.styles.cell_formats.len();
        let mut derived: BTreeMap<u32, u32> = BTreeMap::new();
        let mut edits = Vec::new();
        for row in range.start.row..=range.end.row {
            for column in range.start.column..=range.end.column {
                let at = CellRef::new(column, row);
                let base = effective_style(sheet_model, at);
                let style_index = match derived.get(&base) {
                    Some(index) => *index,
                    None => {
                        let (next, index) =
                            jade_xlsx_writer::add_cell_format(&styles_xml, Some(base), change)?;
                        styles_xml = next;
                        derived.insert(base, index);
                        index
                    }
                };
                edits.push((
                    index,
                    CellEdit {
                        reference: at,
                        value: NewValue::Unchanged,
                        style_index: Some(style_index),
                    },
                ));
            }
        }
        let cells = edits
            .iter()
            .map(|(_, edit)| format_reference(edit.reference))
            .collect();
        self.write_edits_with_styles(edits, Some((part_name, styles_xml)))?;
        Ok(SetFormatSummary {
            sheet: sheet_name,
            range: format_range(range),
            cells,
            styles_added: self.workbook.styles.cell_formats.len() - before,
        })
    }

    /// Inserts `count` rows before row `before_row` (1-based, as Excel
    /// numbers them). Everything below moves down — cells, merges,
    /// validations — and every formula in the workbook that pointed below
    /// follows, as do the defined names. One undo step.
    pub fn insert_rows(
        &mut self,
        sheet: &str,
        before_row: u32,
        count: u32,
    ) -> Result<StructureSummary> {
        let at = before_row
            .checked_sub(1)
            .ok_or_else(|| HeadlessError::BadReference(before_row.to_string()))?;
        self.restructure(sheet, Axis::Rows, at, count, true)
    }

    /// Deletes `count` rows starting at row `first_row` (1-based). Ranges
    /// that covered them shrink; references into them become `#REF!`.
    pub fn delete_rows(
        &mut self,
        sheet: &str,
        first_row: u32,
        count: u32,
    ) -> Result<StructureSummary> {
        let at = first_row
            .checked_sub(1)
            .ok_or_else(|| HeadlessError::BadReference(first_row.to_string()))?;
        self.restructure(sheet, Axis::Rows, at, count, false)
    }

    /// Inserts `count` columns before column `before_column` (`C`).
    pub fn insert_columns(
        &mut self,
        sheet: &str,
        before_column: &str,
        count: u32,
    ) -> Result<StructureSummary> {
        let at = parse_column(before_column)?;
        self.restructure(sheet, Axis::Columns, at, count, true)
    }

    /// Deletes `count` columns starting at column `first_column` (`C`).
    pub fn delete_columns(
        &mut self,
        sheet: &str,
        first_column: &str,
        count: u32,
    ) -> Result<StructureSummary> {
        let at = parse_column(first_column)?;
        self.restructure(sheet, Axis::Columns, at, count, false)
    }

    fn restructure(
        &mut self,
        sheet: &str,
        axis: Axis,
        at: u32,
        count: u32,
        inserted: bool,
    ) -> Result<StructureSummary> {
        self.packing_quickly(|book| book.restructure_packed(sheet, axis, at, count, inserted))
    }

    fn restructure_packed(
        &mut self,
        sheet: &str,
        axis: Axis,
        at: u32,
        count: u32,
        inserted: bool,
    ) -> Result<StructureSummary> {
        let index = self.sheet_index(sheet)?;
        match (axis, inserted) {
            (Axis::Rows, true) => {
                self.guard(index, "inserting rows is not allowed", |p| p.insert_rows)?
            }
            (Axis::Rows, false) => {
                self.guard(index, "deleting rows is not allowed", |p| p.delete_rows)?
            }
            (Axis::Columns, true) => {
                self.guard(index, "inserting columns is not allowed", |p| {
                    p.insert_columns
                })?
            }
            (Axis::Columns, false) => {
                self.guard(index, "deleting columns is not allowed", |p| {
                    p.delete_columns
                })?
            }
        }
        let change = StructureChange {
            sheet: self.workbook.sheets[index].name.clone(),
            axis,
            at,
            count,
            inserted,
        };
        jade_xlsx_writer::shift::guard_legacy_array_structure(
            &self.workbook.sheets[index],
            &change,
        )
        .map_err(|error| match error {
            jade_xlsx_writer::WriteError::PartialLegacyArray { sheet, range } => {
                HeadlessError::PartialLegacyArray { sheet, range }
            }
            error => HeadlessError::Write(error),
        })?;
        let written = jade_xlsx_writer::restructure(&self.source, &self.workbook, &change)?;
        self.adopt_written(&written)?;
        let before = std::mem::replace(&mut self.source, written);
        self.remember(before);
        if axis == Axis::Rows {
            if let Some(state) = self.filter_row_state.get_mut(sheet) {
                state.manual = state
                    .manual
                    .iter()
                    .filter_map(|row| change.map_index(*row))
                    .collect();
                state.filtered = state
                    .filtered
                    .iter()
                    .filter_map(|row| change.map_index(*row))
                    .collect();
            }
        }
        self.persist_filter_row_state(sheet)?;
        self.restructured = Some(change.clone());
        self.recalculate_after_edit();
        self.restructured = None;
        Ok(StructureSummary {
            sheet: change.sheet,
            axis: match axis {
                Axis::Rows => "rows".to_string(),
                Axis::Columns => "columns".to_string(),
            },
            at: match axis {
                Axis::Rows => (at + 1).to_string(),
                Axis::Columns => column_label(at),
            },
            count,
            inserted,
        })
    }

    /// Recalculates every formula and refreshes the cached values in the file.
    ///
    /// Formulas the engine cannot evaluate keep their cached values and are
    /// reported in the summary. When nothing was skipped, the file's
    /// `fullCalcOnLoad` request is withdrawn — every cache is now current —
    /// and `formula_state` reads `cached` again.
    pub fn recalculate(&mut self) -> Result<RecalculationSummary> {
        self.recalculate_with_dependencies(false, false)
            .map(|(summary, _)| summary)
    }
    /// The workbook evaluated and kept for what-if questions — Goal Seek,
    /// data tables, Solver: trial values in a few cells, the formulas
    /// reading them evaluated again, nothing written.
    pub fn what_if(&self) -> Result<jade_xlsx_calc::WhatIf> {
        Ok(jade_xlsx_calc::what_if(
            &self.workbook,
            &self.calculation_time_zone,
            &self.manual_filter_rows(),
        )?)
    }

    /// `keep` keeps the evaluated model for typing to evaluate in next
    /// (see [`jade_xlsx_calc::evaluate_keeping`]).
    fn recalculate_with_dependencies(
        &mut self,
        trace: bool,
        keep: bool,
    ) -> Result<(
        RecalculationSummary,
        Option<jade_xlsx_calc::ValueDependencies>,
    )> {
        let manual = self.manual_filter_rows();
        let kept = if keep && !trace {
            self.evaluate_in_kept_model(&manual)?
        } else {
            None
        };
        let document = self.calculation_document();
        let (outcome, session) = jade_xlsx_calc::with_document(document, || {
            jade_xlsx_calc::Result::Ok(if let Some((outcome, session)) = kept {
                (outcome, Some(session))
            } else if trace {
                let outcome = jade_xlsx_calc::evaluate_with_value_dependencies(
                    &self.workbook,
                    &self.calculation_time_zone,
                    &manual,
                )?;
                (outcome, None)
            } else if keep {
                jade_xlsx_calc::evaluate_keeping(
                    &self.workbook,
                    &self.calculation_time_zone,
                    &manual,
                )?
            } else {
                let outcome = jade_xlsx_calc::evaluate_with_manual_filter_rows(
                    &self.workbook,
                    &self.calculation_time_zone,
                    &manual,
                )?;
                (outcome, None)
            })
        })?;

        let mut grouped: BTreeMap<usize, Vec<CachedValueEdit>> = BTreeMap::new();
        let mut verified = jade_xlsx_writer::VerifiedChartCells::new();
        let mut unchanged = 0usize;
        for cell in &outcome.cells {
            let value = match &cell.value {
                CellValue::Number(number) => CachedValue::Number(*number),
                CellValue::Text(text) => CachedValue::Text(text.clone()),
                CellValue::Bool(flag) => CachedValue::Bool(*flag),
                CellValue::Error(error) => CachedValue::Error(error.clone()),
                // An empty result has no `<v>` spelling; leave the cell as is.
                CellValue::Empty => continue,
            };
            verified
                .entry(self.workbook.sheets[cell.sheet].part_name.clone())
                .or_default()
                .insert(cell.reference);
            if self.cached_value(cell.sheet, cell.reference) == cell.value {
                unchanged += 1;
                continue;
            }
            grouped
                .entry(cell.sheet)
                .or_default()
                .push(CachedValueEdit {
                    reference: cell.reference,
                    value,
                });
        }

        let complete = outcome.skipped.is_empty();
        let request = !complete && !self.workbook.full_calculation_on_load;
        let refreshed = grouped.values().map(Vec::len).sum();
        let withdraw = complete && self.workbook.full_calculation_on_load;
        let charts = self
            .workbook
            .sheets
            .iter()
            .any(|sheet| sheet.shapes.iter().any(|shape| shape.chart.is_some()));
        if refreshed > 0 || withdraw || request || (charts && !verified.is_empty()) {
            // Only cached values change when no chart caches follow them and
            // no full calculation is asked for: the model takes them in
            // place rather than reading the whole package again.
            let in_place = !charts
                && !request
                && grouped.iter().all(|(index, cells)| {
                    cells.iter().all(|cell| {
                        self.workbook.sheets[*index]
                            .cell_at(cell.reference)
                            .is_some_and(|found| found.formula.is_some())
                    })
                });
            let updates: Vec<(usize, CellRef, CellValue)> = if in_place {
                grouped
                    .iter()
                    .flat_map(|(index, cells)| {
                        cells.iter().map(move |cell| {
                            (*index, cell.reference, cached_cell_value(&cell.value))
                        })
                    })
                    .collect()
            } else {
                Vec::new()
            };
            let sheets: Vec<SheetCachedValues> = grouped
                .into_iter()
                .map(|(index, cells)| SheetCachedValues {
                    part_name: self.workbook.sheets[index].part_name.clone(),
                    cells,
                })
                .collect();
            let mut written = jade_xlsx_writer::write_cached_values_verified(
                &self.source,
                &sheets,
                withdraw,
                &verified,
            )?;
            if request {
                written = jade_xlsx_writer::mark_for_recalculation(&written)?;
            }
            // New values in the cells there are leave a sheet in order.
            let refreshed: Vec<String> =
                sheets.iter().map(|sheet| sheet.part_name.clone()).collect();
            let in_order: Vec<String> = jade_opc::entry_fingerprints(&self.source, &refreshed)?
                .into_iter()
                .filter(|entry| self.ordered_sheets.contains(entry))
                .map(|(name, _, _)| name)
                .collect();
            self.ordered_sheets
                .extend(jade_opc::entry_fingerprints(&written, &in_order)?);
            let workbook = if in_place {
                let before = jade_opc::package_fingerprint(&self.source)?;
                let mut reversal = TypedReversal {
                    after: jade_opc::package_fingerprint(&written)?,
                    cells: Vec::new(),
                    formulas: Vec::with_capacity(updates.len()),
                    full_calculation_on_load: self.workbook.full_calculation_on_load,
                    calculation: (
                        self.workbook.calculation_mode,
                        self.workbook.calculate_on_save,
                    ),
                    styles: None,
                };
                let mut workbook = std::mem::take(&mut self.workbook);
                for (index, reference, value) in updates {
                    if let Some(cell) = workbook.sheets[index].cell_at_mut(reference) {
                        reversal.formulas.push((
                            index,
                            reference,
                            std::mem::replace(&mut cell.value, value),
                        ));
                    }
                }
                self.recalculated = Some((before, reversal));
                if withdraw {
                    workbook.full_calculation_on_load = false;
                }
                debug_assert_eq!(
                    Some(&workbook),
                    jade_xlsx_reader::read_xlsx(&written).ok().as_ref(),
                    "cached values taken in place read as the written package does"
                );
                workbook
            } else {
                jade_xlsx_reader::read_xlsx(&written)?
            };
            if self.automatic_height_base.is_none() {
                self.automatic_height_base = Some(self.source.clone());
            }
            self.workbook = workbook;
            self.source = written;
            self.range_auth_generation = self.range_auth_generation.wrapping_add(1);
        }

        self.write_spills(&outcome.spills, complete)?;
        self.write_data_tables(complete)?;

        self.source_time_zone = self.calculation_time_zone.clone();
        // Only cached values were written: the inputs the model was built
        // from are the package's now.
        if let Some(session) = session {
            self.calc_session = Some((jade_opc::package_fingerprint(&self.source)?, session));
        }
        Ok((
            RecalculationSummary {
                refreshed,
                unchanged,
                skipped: outcome
                    .skipped
                    .into_iter()
                    .map(|cell| SkippedFormula {
                        sheet: self.workbook.sheets[cell.sheet].name.clone(),
                        reference: format_reference(cell.reference),
                        reason: cell.reason,
                    })
                    .collect(),
            },
            outcome.dependencies,
        ))
    }

    /// Writes what each array formula spilled — the values beside its
    /// anchor, blanks where a spill no longer reaches, and the anchor's range
    /// marked as a dynamic array — when the file does not already say so.
    ///
    /// The values are the recalculation's own, so when it was `complete` the
    /// file does not go back to asking for a full calculation on load.
    fn write_spills(&mut self, spills: &[jade_xlsx_calc::Spill], complete: bool) -> Result<()> {
        use jade_xlsx_writer::spills::{ArrayRange, SheetSpills};
        let mut sheets: BTreeMap<usize, SheetSpills> = BTreeMap::new();
        let entry = |sheets: &mut BTreeMap<usize, SheetSpills>, index: usize| {
            let part_name = self.workbook.sheets[index].part_name.clone();
            sheets.entry(index).or_insert_with(|| SheetSpills {
                part_name,
                values: Vec::new(),
                ranges: Vec::new(),
            });
        };
        for spill in spills {
            entry(&mut sheets, spill.sheet);
            let edits = sheets.get_mut(&spill.sheet).expect("entered");
            for cell in &spill.cells {
                if self.cached_value(spill.sheet, cell.reference) != cell.value {
                    edits.values.push(CellEdit {
                        reference: cell.reference,
                        value: spilled_value(&cell.value),
                        style_index: None,
                    });
                }
            }
            let recorded = self.workbook.sheets[spill.sheet]
                .array_formulas
                .iter()
                .any(|array| array.anchor == spill.anchor && array.range == spill.range);
            if !recorded {
                edits.ranges.push(ArrayRange {
                    anchor: spill.anchor,
                    range: spill.range,
                });
            }
        }
        // A file's spills that shrank or stopped: what they no longer reach
        // is cleared, and the anchor's range follows.
        for (index, sheet) in self.workbook.sheets.iter().enumerate() {
            for array in &sheet.array_formulas {
                // Legacy outputs have fixed bounds, including when their
                // calculation is held. Never resize them or enumerate a huge
                // unsupported range merely because no dynamic spill returned.
                if array.kind == jade_xlsx_reader::ArrayFormulaKind::Legacy {
                    continue;
                }
                let now = spills
                    .iter()
                    .find(|spill| spill.sheet == index && spill.anchor == array.anchor)
                    .map_or(
                        CellRange {
                            start: array.anchor,
                            end: array.anchor,
                        },
                        |spill| spill.range,
                    );
                if now == array.range {
                    continue;
                }
                let part_name = sheet.part_name.clone();
                let edits = sheets.entry(index).or_insert_with(|| SheetSpills {
                    part_name,
                    values: Vec::new(),
                    ranges: Vec::new(),
                });
                for row in array.range.start.row..=array.range.end.row {
                    for column in array.range.start.column..=array.range.end.column {
                        let cell = CellRef::new(column, row);
                        let still = (now.start.row..=now.end.row).contains(&row)
                            && (now.start.column..=now.end.column).contains(&column);
                        if array.outputs_to(cell)
                            && !still
                            && self.cached_value(index, cell) != CellValue::Empty
                        {
                            edits.values.push(CellEdit {
                                reference: cell,
                                value: NewValue::Blank,
                                style_index: None,
                            });
                        }
                    }
                }
                if !edits
                    .ranges
                    .iter()
                    .any(|range| range.anchor == array.anchor)
                {
                    edits.ranges.push(ArrayRange {
                        anchor: array.anchor,
                        range: now,
                    });
                }
            }
        }
        let sheets: Vec<SheetSpills> = sheets
            .into_values()
            .filter(|sheet| !sheet.values.is_empty() || !sheet.ranges.is_empty())
            .collect();
        if sheets.is_empty() {
            return Ok(());
        }
        let written = jade_xlsx_writer::spills::write_spills(&self.source, &sheets, complete)?;
        self.workbook = jade_xlsx_reader::read_xlsx(&written)?;
        if self.automatic_height_base.is_none() {
            self.automatic_height_base = Some(self.source.clone());
        }
        self.source = written;
        self.range_auth_generation = self.range_auth_generation.wrapping_add(1);
        Ok(())
    }

    fn cached_value(&self, sheet: usize, reference: CellRef) -> CellValue {
        self.workbook.sheets[sheet]
            .cell_at(reference)
            .map(|cell| cell.value.clone())
            .unwrap_or(CellValue::Empty)
    }

    /// The parsed workbook, for a caller that needs more than this API offers.
    pub fn workbook(&self) -> &Workbook {
        &self.workbook
    }

    pub fn formula_state(&self, sheet_index: usize, reference: CellRef) -> Option<FormulaState> {
        let sheet = self.workbook.sheets.get(sheet_index)?;
        sheet.formula_source_at(reference)?;
        Some(formula_value_state(
            sheet
                .cell_at(reference)
                .map(|cell| &cell.value)
                .unwrap_or(&CellValue::Empty),
            self.calculation_is_stale(),
        ))
    }

    fn calculation_is_stale(&self) -> bool {
        self.workbook.full_calculation_on_load
            || self.source_time_zone != self.calculation_time_zone
    }

    pub fn calculation_status(&self) -> jade_xlsx_headless_api::CalculationStatus {
        let mut status = jade_xlsx_headless_api::CalculationStatus {
            calculation_mode: self.workbook.calculation_mode.as_str().to_string(),
            calculate_on_save: self.workbook.calculate_on_save,
            date_system: match self.workbook.date_system {
                jade_xlsx_reader::DateSystem::Nineteen00 => 1900,
                jade_xlsx_reader::DateSystem::Nineteen04 => 1904,
            },
            formula_count: 0,
            cached: 0,
            stale: 0,
            uncalculated: 0,
            requires_recalculation: false,
        };
        for cell in self
            .workbook
            .sheets
            .iter()
            .flat_map(|sheet| &sheet.rows)
            .flat_map(|row| &row.cells)
        {
            match formula_cache_state(cell, self.calculation_is_stale()) {
                Some(FormulaState::Cached) => status.cached += 1,
                Some(FormulaState::Stale) => status.stale += 1,
                Some(FormulaState::Uncalculated) => status.uncalculated += 1,
                None => continue,
            }
            status.formula_count += 1;
        }
        status.requires_recalculation = status.stale > 0 || status.uncalculated > 0;
        status
    }

    pub fn chart_status(&self) -> Vec<jade_xlsx_layout::chart::ChartStatus> {
        jade_xlsx_layout::chart::chart_status(&self.workbook)
    }

    pub fn auto_filters(&self, sheet: &str) -> Result<Vec<jade_xlsx_headless_api::AutoFilterView>> {
        use jade_xlsx_headless_api::{AutoFilterView, FilterColumnView, FilterCriterionView};
        fn criterion(node: &jade_xlsx_reader::auto_filter::FilterCriterion) -> FilterCriterionView {
            FilterCriterionView {
                kind: node.kind.clone(),
                attributes: node.attributes.clone(),
                children: node.children.iter().map(criterion).collect(),
            }
        }
        let sheet = self.sheet(sheet)?;
        let mut views = vec![];
        let mut add = |filter: &jade_xlsx_reader::auto_filter::AutoFilter,
                       owner: String,
                       target: jade_xlsx_headless_api::AutoFilterTarget,
                       inferred: Option<CellRange>| {
            let reference = filter.reference.or(inferred.filter(|_| {
                filter
                    .issues
                    .iter()
                    .all(|issue| issue == "missing filter range")
            }));
            views.push(AutoFilterView {
                target,
                owner,
                reference: reference.map(format_range),
                has_criteria: filter.has_criteria(),
                filter_mode: sheet.filter_mode,
                columns: filter
                    .columns
                    .iter()
                    .map(|column| FilterColumnView {
                        column_id: column.column_id,
                        hidden_button: column.hidden_button,
                        show_button: column.show_button,
                        criterion: column.criterion.as_ref().map(criterion),
                    })
                    .collect(),
                issues: filter
                    .issues
                    .iter()
                    .filter(|issue| {
                        !(reference.is_some() && issue.as_str() == "missing filter range")
                    })
                    .cloned()
                    .collect(),
            });
        };
        if let Some(filter) = &sheet.auto_filter {
            add(
                filter,
                "worksheet".into(),
                jade_xlsx_headless_api::AutoFilterTarget::Worksheet,
                None,
            );
        }
        for table in &sheet.tables {
            if let Some(filter) = &table.filter {
                let mut reference = table.reference;
                if let Some(total) = table.totals_row() {
                    reference.end.row = total.saturating_sub(1);
                }
                add(
                    filter,
                    table.name.clone(),
                    jade_xlsx_headless_api::AutoFilterTarget::Table {
                        name: table.name.clone(),
                    },
                    Some(reference),
                );
            }
        }
        if self.workbook.filtered_row_ranges(sheet).1 {
            if views.is_empty() {
                views.push(AutoFilterView {
                    target: jade_xlsx_headless_api::AutoFilterTarget::Worksheet,
                    owner: "worksheet".into(),
                    reference: None,
                    has_criteria: true,
                    filter_mode: sheet.filter_mode,
                    columns: vec![],
                    issues: vec![],
                });
            }
            for view in &mut views {
                view.issues.push("filtered row range is unavailable".into());
            }
        }
        if sheet
            .filter_row_state
            .as_ref()
            .is_some_and(|state| state.invalid)
        {
            for view in &mut views {
                view.issues
                    .push("saved row visibility snapshot is invalid".into());
            }
        }
        Ok(views)
    }

    pub fn conditional_formatting_status(
        &self,
    ) -> jade_xlsx_headless_api::ConditionalFormattingStatus {
        let mut status = jade_xlsx_headless_api::ConditionalFormattingStatus {
            rule_count: 0,
            supported_rules: 0,
            unsupported: Vec::new(),
        };
        for (sheet_index, sheet) in self.workbook.sheets.iter().enumerate() {
            let conditional = jade_xlsx_layout::conditional_format::ConditionalStyles::new(
                sheet,
                &self.workbook.styles,
            );
            for format in &sheet.conditional_formats {
                for rule in &format.rules {
                    status.rule_count += 1;
                    if let Some(reason) = conditional.issue(rule) {
                        status.unsupported.push(
                            jade_xlsx_headless_api::ConditionalFormattingIssue {
                                sheet: sheet.name.clone(),
                                sheet_index,
                                ranges: format
                                    .ranges
                                    .iter()
                                    .map(|range| {
                                        if range.start == range.end {
                                            format_reference(range.start)
                                        } else {
                                            format_range(*range)
                                        }
                                    })
                                    .collect(),
                                rule_type: rule.rule_type.clone(),
                                priority: rule.priority,
                                reason,
                            },
                        );
                    } else {
                        status.supported_rules += 1;
                    }
                }
            }
        }
        status
    }

    pub fn summary(&self) -> WorkbookSummary {
        WorkbookSummary {
            sheets: self
                .workbook
                .sheets
                .iter()
                .enumerate()
                .map(|(index, sheet)| SheetSummary {
                    index,
                    name: sheet.name.clone(),
                    visibility: match sheet.visibility {
                        jade_xlsx_reader::SheetVisibility::Visible => SheetVisibility::Visible,
                        jade_xlsx_reader::SheetVisibility::Hidden => SheetVisibility::Hidden,
                        jade_xlsx_reader::SheetVisibility::VeryHidden => {
                            SheetVisibility::VeryHidden
                        }
                    },
                    used_columns: sheet.used_column_count(),
                    used_rows: sheet.used_row_count(),
                    used_range: used_range(sheet),
                    merges: sheet
                        .merges
                        .iter()
                        .map(|range| format_range(*range))
                        .collect(),
                    show_grid_lines: sheet.show_grid_lines,
                    freeze_pane: sheet.freeze_pane.as_ref().map(|pane| FreezePaneSummary {
                        frozen_columns: pane.frozen_columns,
                        frozen_rows: pane.frozen_rows,
                        top_left_cell: pane.top_left_cell.map(format_reference),
                    }),
                    tables: sheet
                        .tables
                        .iter()
                        .map(|table| TableSummary {
                            name: table.name.clone(),
                            display_name: table.display_name.clone(),
                            reference: format_range(table.reference),
                            header_row: table.header_row().map(|row| row + 1),
                            totals_row: table.totals_row().map(|row| row + 1),
                            columns: table.columns.clone(),
                            style: table.style_name.clone(),
                            auto_filter: table.auto_filter,
                        })
                        .collect(),
                    header_footer: sheet.header_footer.as_ref().map(header_footer_view),
                    page_breaks: (!sheet.row_breaks.is_empty() || !sheet.column_breaks.is_empty())
                        .then(|| PageBreaksView {
                            rows: sheet.row_breaks.iter().map(|brk| brk.before + 1).collect(),
                            columns: sheet
                                .column_breaks
                                .iter()
                                .map(|brk| column_label(brk.before))
                                .collect(),
                        }),
                    shapes: sheet.shapes.iter().map(shape_view).collect(),
                    notes: sheet
                        .comments
                        .iter()
                        .map(|comment| SheetNoteView {
                            reference: format_reference(comment.reference),
                            author: comment.author.clone(),
                            text: comment.text.clone(),
                        })
                        .collect(),
                })
                .collect(),
            defined_names: self
                .workbook
                .defined_names
                .iter()
                .map(|name| DefinedNameSummary {
                    name: name.name.clone(),
                    formula: formula_text::to_display_formula(&name.formula),
                    sheet_index: name.local_sheet_index,
                    sheet: name
                        .local_sheet_index
                        .and_then(|index| self.workbook.sheets.get(index))
                        .map(|sheet| sheet.name.clone()),
                    hidden: name.hidden,
                })
                .collect(),
            date_system: match self.workbook.date_system {
                DateSystem::Nineteen00 => 1900,
                DateSystem::Nineteen04 => 1904,
            },
            active_sheet_index: self.workbook.active_sheet_index,
            full_calculation_on_load: self.workbook.full_calculation_on_load,
        }
    }

    /// Resolves a sheet by name, or by index when the selector is a number.
    ///
    /// A workbook may legitimately have a sheet called `2`, so the name is
    /// tried first and the index is the fallback.
    pub fn sheet_index(&self, selector: &str) -> Result<usize> {
        if let Some(index) = self
            .workbook
            .sheets
            .iter()
            .position(|sheet| sheet.name == selector)
        {
            return Ok(index);
        }
        selector
            .parse::<usize>()
            .ok()
            .filter(|index| *index < self.workbook.sheets.len())
            .ok_or_else(|| HeadlessError::NoSuchSheet(selector.to_string()))
    }

    fn sheet(&self, selector: &str) -> Result<&Sheet> {
        Ok(&self.workbook.sheets[self.sheet_index(selector)?])
    }

    /// One cell.
    pub fn cell(&self, sheet: &str, reference: &str) -> Result<CellView> {
        let sheet = self.sheet(sheet)?;
        let reference = CellRef::parse(reference)
            .map_err(|_| HeadlessError::BadReference(reference.to_string()))?;
        Ok(self.view(sheet, reference))
    }

    /// A rectangle of cells, in row-major order, including the ones the file
    /// does not write.
    pub fn range(&self, sheet: &str, reference: &str) -> Result<RangeView> {
        let sheet = self.sheet(sheet)?;
        let range = CellRange::parse(reference)
            .map_err(|_| HeadlessError::BadReference(reference.to_string()))?;
        let (start, end) = normalise(range);

        ensure_dense_result_fits(end.column - start.column + 1, end.row - start.row + 1)?;

        let conditional = self.conditional_styles(sheet);
        let rows = (start.row..=end.row)
            .map(|row| {
                let source_row = find_row(sheet, row);
                (start.column..=end.column)
                    .map(|column| {
                        self.view_in_row(sheet, &conditional, source_row, CellRef::new(column, row))
                    })
                    .collect()
            })
            .collect();
        Ok(RangeView {
            sheet: sheet.name.clone(),
            reference: format_range(CellRange { start, end }),
            rows,
        })
    }

    /// The whole used range as display text, which is what reading a sheet
    /// usually means.
    pub fn sheet_text(&self, sheet: &str) -> Result<SheetText> {
        let sheet = self.sheet(sheet)?;
        let Some((start, end)) = used_bounds(sheet) else {
            return Ok(SheetText {
                sheet: sheet.name.clone(),
                reference: None,
                rows: Vec::new(),
            });
        };
        let columns = end.column - start.column + 1;
        let row_count = end.row - start.row + 1;
        ensure_dense_result_fits(columns, row_count)?;
        let conditional = self.conditional_styles(sheet);
        let rows = (start.row..=end.row)
            .map(|row| {
                let source_row = find_row(sheet, row);
                (start.column..=end.column)
                    .map(|column| {
                        self.display_in_row(
                            sheet,
                            &conditional,
                            source_row,
                            CellRef::new(column, row),
                        )
                    })
                    .collect()
            })
            .collect();
        Ok(SheetText {
            sheet: sheet.name.clone(),
            reference: Some(format_range(CellRange { start, end })),
            rows,
        })
    }

    /// Every cell whose display text or formula source contains `needle`.
    ///
    /// Searching the display text rather than the stored value is what makes a
    /// date findable by the date it shows. Formula source is searched as well
    /// so a headless caller can locate calculations by function or reference.
    pub fn find(&self, needle: &str, case_sensitive: bool) -> Vec<FindHit> {
        let target = if case_sensitive {
            needle.to_string()
        } else {
            needle.to_lowercase()
        };
        let mut hits = Vec::new();
        for (index, sheet) in self.workbook.sheets.iter().enumerate() {
            let conditional = self.conditional_styles(sheet);
            for row in &sheet.rows {
                for cell in &row.cells {
                    let display = self.display_of(sheet, &conditional, row, cell);
                    let display_haystack = if case_sensitive {
                        display.clone()
                    } else {
                        display.to_lowercase()
                    };
                    let formula_matches = cell.formula.as_ref().is_some_and(|formula| {
                        if case_sensitive {
                            formula.contains(&target)
                        } else {
                            formula.to_lowercase().contains(&target)
                        }
                    });
                    if !target.is_empty() && (display_haystack.contains(&target) || formula_matches)
                    {
                        hits.push(FindHit {
                            sheet: sheet.name.clone(),
                            sheet_index: index,
                            reference: format_reference(cell.reference),
                            display,
                            formula: cell
                                .formula
                                .as_deref()
                                .map(formula_text::to_display_formula),
                        });
                    }
                }
            }
        }
        hits
    }

    fn view(&self, sheet: &Sheet, reference: CellRef) -> CellView {
        let row = find_row(sheet, reference.row);
        let conditional = self.conditional_styles(sheet);
        self.view_in_row(sheet, &conditional, row, reference)
    }

    /// `conditional` must have been built for `sheet`.
    fn view_in_row(
        &self,
        sheet: &Sheet,
        conditional: &jade_xlsx_layout::conditional_format::ConditionalStyles<'_>,
        row: Option<&jade_xlsx_reader::Row>,
        reference: CellRef,
    ) -> CellView {
        let cell = row.and_then(|row| find_cell(row, reference.column));
        let style_index = sheet.effective_style_index_in_row(
            reference,
            cell.and_then(|cell| cell.style_index),
            row,
        );
        let format = self.workbook.styles.cell_format(style_index);
        let value = cell.map(|cell| &cell.value).unwrap_or(&CellValue::Empty);
        let formula = sheet
            .formula_source_at(reference)
            .map(|(_, source)| formula_text::to_display_formula(source));
        let conditional_style = conditional.for_cell(reference, value);
        let number_format = conditional_style.number_format_code.or_else(|| {
            format
                .and_then(|format| self.workbook.styles.number_format_code(format))
                .map(str::to_string)
        });

        CellView {
            reference: format_reference(reference),
            row: reference.row,
            column: reference.column,
            kind: match value {
                CellValue::Empty => CellKind::Empty,
                CellValue::Number(_) => CellKind::Number,
                CellValue::Text(_) => CellKind::Text,
                CellValue::Bool(_) => CellKind::Bool,
                CellValue::Error(_) => CellKind::Error,
            },
            number: match value {
                CellValue::Number(number) => Some(*number),
                CellValue::Bool(flag) => Some(if *flag { 1.0 } else { 0.0 }),
                _ => None,
            },
            text: match value {
                CellValue::Text(text) | CellValue::Error(text) => Some(text.clone()),
                _ => None,
            },
            display: number_format::format_value(
                value,
                number_format.as_deref(),
                self.workbook.date_system,
            )
            .text,
            // As Excel shows it, without the file's `_xlfn.` prefixes.
            formula_state: formula
                .as_ref()
                .map(|_| formula_value_state(value, self.calculation_is_stale())),
            formula,
            number_format,
            hyperlink: sheet.hyperlink_at(reference).map(|link| HyperlinkView {
                target: link.target.clone(),
                location: link.location.clone(),
                display: link.display.clone(),
                tooltip: link.tooltip.clone(),
            }),
            comment: sheet.comment_at(reference).map(|comment| CommentView {
                author: comment.author.clone(),
                text: comment.text.clone(),
            }),
            data_validation: sheet.data_validation_at(reference).map(|validation| {
                DataValidationView {
                    ranges: validation
                        .ranges
                        .iter()
                        .map(|range| {
                            if range.start == range.end {
                                format_reference(range.start)
                            } else {
                                format_range(*range)
                            }
                        })
                        .collect(),
                    validation_type: validation.validation_type.clone(),
                    operator: validation.operator.clone(),
                    allow_blank: validation.allow_blank,
                    show_input_message: validation.show_input_message,
                    show_error_message: validation.show_error_message,
                    error_style: validation.error_style.clone(),
                    suppress_dropdown: validation.suppress_dropdown,
                    ime_mode: validation.ime_mode.clone(),
                    prompt_title: validation.prompt_title.clone(),
                    prompt: validation.prompt.clone(),
                    error_title: validation.error_title.clone(),
                    error: validation.error.clone(),
                    formula1: validation.formula1.clone(),
                    formula2: validation.formula2.clone(),
                    literal_list: validation.literal_list.clone(),
                }
            }),
            table: sheet.table_at(reference).map(|table| TableCellView {
                name: table.name.clone(),
                column: table.column_name_at(reference).map(str::to_string),
                header: table.header_row() == Some(reference.row),
                totals: table.totals_row() == Some(reference.row),
            }),
            border: format
                .and_then(|format| self.workbook.styles.border(format))
                .map(border_view)
                .filter(|view| !view.is_empty()),
        }
    }

    /// The conditional-format state of one sheet. Building it walks the whole
    /// sheet, so per-cell helpers take it by reference and each top-level
    /// call builds one per sheet.
    fn conditional_styles<'a>(
        &'a self,
        sheet: &'a Sheet,
    ) -> jade_xlsx_layout::conditional_format::ConditionalStyles<'a> {
        jade_xlsx_layout::conditional_format::ConditionalStyles::new(sheet, &self.workbook.styles)
    }

    fn display_in_row(
        &self,
        sheet: &Sheet,
        conditional: &jade_xlsx_layout::conditional_format::ConditionalStyles<'_>,
        row: Option<&jade_xlsx_reader::Row>,
        reference: CellRef,
    ) -> String {
        let Some(row) = row else {
            return String::new();
        };
        find_cell(row, reference.column)
            .map(|cell| self.display_of(sheet, conditional, row, cell))
            .unwrap_or_default()
    }

    /// The text the shells would draw for this cell. `conditional` must have
    /// been built for `sheet`.
    fn display_of(
        &self,
        sheet: &Sheet,
        conditional: &jade_xlsx_layout::conditional_format::ConditionalStyles<'_>,
        row: &jade_xlsx_reader::Row,
        cell: &Cell,
    ) -> String {
        let format = self
            .workbook
            .styles
            .cell_format(sheet.effective_style_index_in_row(
                cell.reference,
                cell.style_index,
                Some(row),
            ));
        let conditional_style = conditional.for_cell(cell.reference, &cell.value);
        number_format::format_value(
            &cell.value,
            conditional_style.number_format_code.as_deref().or_else(|| {
                format.and_then(|format| self.workbook.styles.number_format_code(format))
            }),
            self.workbook.date_system,
        )
        .text
    }
}

/// An immutable internal clipboard from one open workbook, including the
/// style table needed after Undo changes the live table's indices.
#[derive(Clone)]
pub struct ClipboardSnapshot {
    origin: usize,
    bytes: std::sync::Arc<[u8]>,
    sheet: String,
    range: CellRange,
    cut: bool,
}

impl ClipboardSnapshot {
    pub fn source_sheet(&self) -> &str {
        &self.sheet
    }
    pub fn source_range(&self) -> CellRange {
        self.range
    }
    pub fn is_cut(&self) -> bool {
        self.cut
    }
}
impl HeadlessWorkbook {
    pub fn clipboard_is_current(&self, snapshot: &ClipboardSnapshot) -> bool {
        snapshot.origin == self.clipboard_origin
            && (!snapshot.cut || snapshot.bytes.as_ref() == self.source.as_slice())
    }
    pub fn copy_snapshot(&self, sheet: &str, range: &str, cut: bool) -> Result<ClipboardSnapshot> {
        let index = self.sheet_index(sheet)?;
        let range = parse_format_range(range)?;
        Ok(ClipboardSnapshot {
            origin: self.clipboard_origin,
            bytes: std::sync::Arc::from(self.source.as_slice()),
            sheet: self.workbook.sheets[index].name.clone(),
            range,
            cut,
        })
    }

    pub fn paste_snapshot(
        &mut self,
        clipboard: &ClipboardSnapshot,
        sheet: &str,
        anchor: &str,
        keep_dimensions: bool,
    ) -> Result<CellRange> {
        self.packing_quickly(|book| {
            book.paste_snapshot_packed(clipboard, sheet, anchor, keep_dimensions)
        })
    }

    fn paste_snapshot_packed(
        &mut self,
        clipboard: &ClipboardSnapshot,
        sheet: &str,
        anchor: &str,
        keep_dimensions: bool,
    ) -> Result<CellRange> {
        if clipboard.origin != self.clipboard_origin {
            return Err(jade_xlsx_writer::WriteError::Clipboard(
                "the clipboard belongs to another open workbook".into(),
            )
            .into());
        }
        let at = CellRef::parse(anchor).map_err(|_| HeadlessError::BadReference(anchor.into()))?;
        let index = self.sheet_index(sheet)?;
        let (columns, rows) = (
            clipboard.range.end.column - clipboard.range.start.column,
            clipboard.range.end.row - clipboard.range.start.row,
        );
        if columns + 1 != jade_xlsx_reader::model::MAX_COLUMN_COUNT
            && rows + 1 != jade_xlsx_reader::model::MAX_ROW_COUNT
        {
            ensure_dense_result_fits(columns + 1, rows + 1)?;
        }
        let end = CellRef::new(at.column + columns, at.row + rows);
        if end.column >= jade_xlsx_reader::model::MAX_COLUMN_COUNT
            || end.row >= jade_xlsx_reader::model::MAX_ROW_COUNT
        {
            return Err(jade_xlsx_writer::WriteError::CellOutOfBounds {
                column: end.column,
                row: end.row,
            }
            .into());
        }
        if clipboard.cut {
            self.guard_cell_range(self.sheet_index(&clipboard.sheet)?, clipboard.range)?;
        }
        self.guard_cell_range(index, CellRange { start: at, end })?;
        let request = jade_xlsx_writer::clipboard::PasteRequest {
            source_sheet: &clipboard.sheet,
            source: clipboard.range,
            target_sheet: &self.workbook.sheets[index].name,
            target: at,
            cut: clipboard.cut,
            keep_dimensions,
        };
        let (written, range) = jade_xlsx_writer::clipboard::paste_snapshot(
            &self.source,
            &self.workbook,
            &clipboard.bytes,
            &request,
        )?;
        self.adopt_written(&written)?;
        let before = std::mem::replace(&mut self.source, written);
        self.remember(before);
        self.recalculate_after_edit();
        Ok(range)
    }
}

fn ensure_dense_result_fits(columns: u32, rows: u32) -> Result<()> {
    let cells = u64::from(columns) * u64::from(rows);
    if cells > RANGE_CELL_LIMIT {
        return Err(HeadlessError::RangeTooLarge {
            cells,
            limit: RANGE_CELL_LIMIT,
        });
    }
    Ok(())
}

/// The model's value for a typed number, text or boolean, which the
/// writer stores as it is; `None` for anything else.
fn plain_value(value: &NewValue) -> Option<CellValue> {
    match value {
        NewValue::Number(number) if number.is_finite() => Some(CellValue::Number(*number)),
        NewValue::Text(text) if !text.is_empty() => Some(CellValue::Text(text.clone())),
        NewValue::Bool(flag) => Some(CellValue::Bool(*flag)),
        // The writer leaves the cell, with its style and nothing in it.
        NewValue::Blank => Some(CellValue::Empty),
        _ => None,
    }
}

/// Puts `value` in the model's cell at `at` as the writer puts it in the
/// part: the cell (and its row) made when missing, its style kept unless
/// `style` names one, and the runs and reading of the text it replaces gone.
fn put_value(sheet: &mut Sheet, at: CellRef, value: CellValue, style: Option<u32>) {
    let cell = cell_entry(sheet, at);
    cell.value = value;
    cell.style_index = style.or(cell.style_index);
    cell.formula = None;
    sheet.rich_text.remove(&at);
    sheet.phonetic_readings.remove(&at);
}

/// Gives a cell a format, content untouched; an absent cell becomes an empty
/// one, as the writer leaves it.
fn put_style(sheet: &mut Sheet, at: CellRef, style: Option<u32>) {
    cell_entry(sheet, at).style_index = style;
}

/// The cell at `at`, made empty, with its row, when the sheet has none.
fn cell_entry(sheet: &mut Sheet, at: CellRef) -> &mut Cell {
    let row = match sheet.rows.binary_search_by_key(&at.row, |row| row.index) {
        Ok(row) => row,
        Err(position) => {
            sheet.rows.insert(
                position,
                jade_xlsx_reader::Row {
                    index: at.row,
                    height_points: None,
                    custom_height: sheet.default_row_custom_height,
                    custom_format: false,
                    hidden: sheet.default_rows_hidden,
                    style_index: None,
                    cells: Vec::new(),
                },
            );
            position
        }
    };
    let cells = &mut sheet.rows[row].cells;
    let position = match cells.binary_search_by_key(&at.column, |cell| cell.reference.column) {
        Ok(found) => found,
        Err(position) => {
            cells.insert(
                position,
                Cell {
                    reference: at,
                    value: CellValue::Empty,
                    style_index: None,
                    formula: None,
                },
            );
            position
        }
    };
    &mut cells[position]
}

/// The model's value for a cached value the writer stores.
fn cached_cell_value(value: &CachedValue) -> CellValue {
    match value {
        CachedValue::Number(number) => CellValue::Number(*number),
        CachedValue::Text(text) => CellValue::Text(text.clone()),
        CachedValue::Bool(flag) => CellValue::Bool(*flag),
        CachedValue::Error(error) => CellValue::Error(error.clone()),
    }
}

fn find_row(sheet: &Sheet, row: u32) -> Option<&jade_xlsx_reader::Row> {
    sheet.row(row)
}

fn find_cell(row: &jade_xlsx_reader::Row, column: u32) -> Option<&Cell> {
    row.cell(column)
}

/// `A1`, the way a spreadsheet names a cell.
/// An edge as `set_format` takes it: no edge is a line of style `none`; the
/// automatic colour, and one that cannot be resolved without a display
/// theme, have no colour.
fn border_line(edge: Option<&jade_xlsx_reader::BorderEdge>) -> BorderLine {
    let Some(edge) = edge else {
        return BorderLine::none();
    };
    let Some(style) = BorderStyle::parse(&edge.style) else {
        return BorderLine::none();
    };
    let color = edge.color.and_then(|color| match color {
        jade_xlsx_reader::Color::Auto | jade_xlsx_reader::Color::Indexed(64) => None,
        color => jade_xlsx_layout::color::rgba(color)
            .filter(|rgba| rgba[3] == 255)
            .map(|rgba| format!("{:02X}{:02X}{:02X}", rgba[0], rgba[1], rgba[2])),
    });
    BorderLine {
        style,
        color: color.filter(|_| style != BorderStyle::None),
    }
}

/// The lines a cell's own border entry draws.
fn border_view(border: &jade_xlsx_reader::Border) -> CellBorderView {
    let edge = |edge: Option<&jade_xlsx_reader::BorderEdge>| {
        Some(border_line(edge)).filter(|line| !line.is_none())
    };
    CellBorderView {
        left: edge(border.left.as_ref()),
        right: edge(border.right.as_ref()),
        top: edge(border.top.as_ref()),
        bottom: edge(border.bottom.as_ref()),
        diagonal: edge(border.diagonal.as_ref()),
        diagonal_up: border.diagonal_up,
        diagonal_down: border.diagonal_down,
    }
}

pub fn format_reference(reference: CellRef) -> String {
    format!("{}{}", column_label(reference.column), reference.row + 1)
}

/// `A1:D10`.
pub fn format_range(range: CellRange) -> String {
    format!(
        "{}:{}",
        format_reference(range.start),
        format_reference(range.end)
    )
}

/// A range with its corners the right way round, so `D10:A1` behaves.
/// The style a cell wears — its own, or the row's or column's default —
/// as the index to give a cell that should look the same. A cell with no
/// style at all resolves to 0, the default, so copying it clears formatting
/// the way Excel does.
pub fn effective_style(sheet: &Sheet, reference: CellRef) -> u32 {
    let row = find_row(sheet, reference.row);
    let own = row
        .and_then(|row| find_cell(row, reference.column))
        .and_then(|cell| cell.style_index);
    sheet
        .effective_style_index_in_row(reference, own, row)
        .unwrap_or(0)
}

/// `C` as a 0-based column index.
fn parse_column(letters: &str) -> Result<u32> {
    let trimmed = letters.trim();
    if trimmed.is_empty() || !trimmed.chars().all(|c| c.is_ascii_alphabetic()) {
        return Err(HeadlessError::BadReference(letters.to_string()));
    }
    CellRef::parse(&format!("{trimmed}1"))
        .map(|cell| cell.column)
        .map_err(|_| HeadlessError::BadReference(letters.to_string()))
}

/// A range reference parsed and normalised to start at its top-left.
fn parse_range(reference: &str) -> Result<CellRange> {
    let range = CellRange::parse(reference)
        .map_err(|_| HeadlessError::BadReference(reference.to_string()))?;
    let (start, end) = normalise(range);
    Ok(CellRange { start, end })
}

/// Complete-axis A1 references are accepted only by formatting, whose sparse
/// writer can represent them without allocating a dense cell rectangle.
fn parse_format_range(reference: &str) -> Result<CellRange> {
    if let Some((first, last)) = reference.trim().split_once(':') {
        let first = first.trim_start_matches('$');
        let last = last.trim_start_matches('$');
        if !first.is_empty() && !last.is_empty() {
            if first.bytes().all(|c| c.is_ascii_digit()) && last.bytes().all(|c| c.is_ascii_digit())
            {
                return parse_range(&format!("A{first}:XFD{last}"));
            }
            if first.bytes().all(|c| c.is_ascii_alphabetic())
                && last.bytes().all(|c| c.is_ascii_alphabetic())
            {
                return parse_range(&format!("{first}1:{last}1048576"));
            }
        }
    }
    parse_range(reference)
}

fn normalise(range: CellRange) -> (CellRef, CellRef) {
    (
        CellRef::new(
            range.start.column.min(range.end.column),
            range.start.row.min(range.end.row),
        ),
        CellRef::new(
            range.start.column.max(range.end.column),
            range.start.row.max(range.end.row),
        ),
    )
}

fn used_range(sheet: &Sheet) -> Option<String> {
    used_bounds(sheet).map(|(start, end)| format_range(CellRange { start, end }))
}

fn used_bounds(sheet: &Sheet) -> Option<(CellRef, CellRef)> {
    let mut cells = sheet.rows.iter().flat_map(|row| &row.cells);
    let first = cells.next()?.reference;
    Some(cells.fold((first, first), |(start, end), cell| {
        (
            CellRef::new(
                start.column.min(cell.reference.column),
                start.row.min(cell.reference.row),
            ),
            CellRef::new(
                end.column.max(cell.reference.column),
                end.row.max(cell.reference.row),
            ),
        )
    }))
}

fn header_footer_view(header_footer: &HeaderFooter) -> HeaderFooterView {
    HeaderFooterView {
        odd_header: header_footer.odd_header.clone(),
        odd_footer: header_footer.odd_footer.clone(),
        even_header: header_footer.even_header.clone(),
        even_footer: header_footer.even_footer.clone(),
        first_header: header_footer.first_header.clone(),
        first_footer: header_footer.first_footer.clone(),
        different_odd_even: header_footer.different_odd_even,
        different_first: header_footer.different_first,
        scale_with_doc: header_footer.scale_with_doc,
        align_with_margins: header_footer.align_with_margins,
    }
}

fn shape_view(shape: &Shape) -> ShapeView {
    ShapeView {
        id: shape.id,
        name: shape.name.clone(),
        kind: match shape.kind {
            ShapeKind::TextBox => ShapeKindView::TextBox,
            ShapeKind::Shape => ShapeKindView::Shape,
            ShapeKind::Picture => ShapeKindView::Picture,
            ShapeKind::Chart => ShapeKindView::Chart,
            ShapeKind::GraphicFrame => ShapeKindView::GraphicFrame,
            ShapeKind::Group => ShapeKindView::Group,
            ShapeKind::Connector => ShapeKindView::Connector,
        },
        anchor: match shape.to {
            Some(to) if to != shape.from => format_range(CellRange {
                start: shape.from,
                end: to,
            }),
            _ => format_reference(shape.from),
        },
        text: shape.text.clone(),
    }
}

/// What an edit changed, for the calculation model to take: see
/// [`changed_values`].
struct ChangedValues {
    values: Vec<(usize, CellRef, CellValue)>,
    /// The formulas holding another cached value.
    formulas: Vec<(usize, CellRef)>,
}

/// The plain values that differ between `was` and `is`; `None` when a formula
/// or anything else they read does too. An evaluation that follows
/// (`evaluates`) takes hidden rows, furigana and formats as they are then, so
/// those may differ. `None` too when more than `most` values changed.
fn changed_values(
    was: &Workbook,
    is: &Workbook,
    evaluates: bool,
    most: usize,
) -> Option<ChangedValues> {
    let settings = |book: &Workbook| (book.date_system, book.calculation_mode, book.full_precision);
    let same = settings(was) == settings(is)
        && is.full_precision
        && (evaluates || !(was.full_calculation_on_load || is.full_calculation_on_load))
        && was.iteration == is.iteration
        && was.compatibility_version == is.compatibility_version
        && was.defined_names == is.defined_names
        && was.pivots == is.pivots
        && was.sheets.len() == is.sheets.len()
        && was.sheets.iter().zip(&is.sheets).all(|(was, is)| {
            was.name == is.name
                && was.tables == is.tables
                && was.array_formulas == is.array_formulas
                && was.data_tables == is.data_tables
                && was.merges == is.merges
                && (evaluates
                    || was.default_rows_hidden == is.default_rows_hidden
                        && was.filter_row_state == is.filter_row_state
                        && was.phonetic_readings == is.phonetic_readings
                        && hidden_rows(was).eq(hidden_rows(is)))
        });
    if !same {
        return None;
    }
    let mut changes = ChangedValues {
        values: Vec::new(),
        formulas: Vec::new(),
    };
    for (index, (was, is)) in was.sheets.iter().zip(&is.sheets).enumerate() {
        let plain = is.array_formulas.is_empty() && is.data_tables.is_empty();
        let place = |at: CellRef| (at.row, at.column);
        let (mut before, mut after) = (holding_cells(was).peekable(), holding_cells(is).peekable());
        let mut last = None;
        loop {
            let at = match (before.peek(), after.peek()) {
                (None, None) => break,
                (Some(one), None) | (None, Some(one)) => one.0,
                (Some(one), Some(other)) if place(one.0) <= place(other.0) => one.0,
                (Some(_), Some(other)) => other.0,
            };
            // Cells out of order in the file cannot be told apart this way.
            if last.is_some_and(|last| last >= place(at)) {
                return None;
            }
            last = Some(place(at));
            let left = before.next_if(|cell| cell.0 == at);
            let right = after.next_if(|cell| cell.0 == at);
            let value = right.map_or(&CellValue::Empty, |(_, value, _)| value);
            let differs = left.map_or(&CellValue::Empty, |(_, value, _)| value) != value;
            let reads = right.and_then(|(_, _, formula)| formula.as_deref());
            if left.and_then(|(_, _, formula)| formula.as_deref()) != reads {
                return None;
            }
            if !evaluates && reads.is_some_and(asks_for_looks) {
                return None;
            }
            if differs && reads.is_some() {
                changes.formulas.push((index, at));
            } else if differs {
                if !plain || changes.values.len() == most {
                    return None;
                }
                changes.values.push((index, at, value.clone()));
            }
        }
    }
    Some(changes)
}

/// Whether a formula asks how a cell looks, or where the book is.
fn asks_for_looks(formula: &str) -> bool {
    let mut parts = formula.as_bytes().windows(5);
    parts.any(|part| part.eq_ignore_ascii_case(b"CELL("))
}

fn hidden_rows(sheet: &Sheet) -> impl Iterator<Item = (u32, bool)> + '_ {
    let rows = sheet.rows.iter().map(|row| (row.index, row.hidden));
    rows.filter(|(_, hidden)| *hidden != sheet.default_rows_hidden)
}

/// The cells with something in them, and not only a format.
fn holding_cells(
    sheet: &Sheet,
) -> impl Iterator<Item = (CellRef, &CellValue, &Option<String>)> + '_ {
    let cells = sheet.rows.iter().flat_map(|row| &row.cells);
    cells
        .map(|cell| (cell.reference, &cell.value, &cell.formula))
        .filter(|(_, value, formula)| !value.is_empty() || formula.is_some())
}
