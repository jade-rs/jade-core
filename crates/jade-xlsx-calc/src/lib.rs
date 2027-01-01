//! Recalculating a workbook's formulas.
//!
//! The engine is [ironcalc](https://ironcalc.com), used the way the plan
//! says: jade's model is projected into an ironcalc model, evaluated, and the
//! results read back — never adopted as the model, because that would lose
//! the OOXML fidelity the reader exists to keep.
//!
//! ## What the projection refuses to guess
//!
//! The projection scopes the engine's shared date conversions to the workbook's
//! 1900 or 1904 epoch; ordinary numeric cells retain their stored values.
//!
//! - A formula the engine cannot make sense of — one that evaluates to
//!   `#NAME?` or `#ERROR!` where the file's cached value was something else —
//!   is **skipped**: the cell keeps its cached value, the skip is reported,
//!   and the cell is re-projected as that cached literal so its dependents
//!   still evaluate against what Excel last computed. A recomputed `#DIV/0!`
//!   or `#REF!` is a real result and comes through.
//! - With nothing cached — a formula just typed — there is nothing to keep:
//!   the cell takes the engine's answer, the `#NAME?` Excel shows for a
//!   misspelt function, and is still reported as skipped, so the file asks
//!   for a full calculation on load and an Excel that knows the function
//!   computes it. While the file asks for one, a cached artifact is not
//!   trusted as Excel's and the cell stays skipped.
//! - A skipped cell is projected as its value — an error included — so its
//!   dependents read what it shows, as in Excel. Only a cell whose own
//!   formula the engine fails is skipped; one that merely passes another
//!   cell's error along takes it.

pub mod conditional;
pub mod formula_text;
mod pivot;
mod shift;
pub mod validation;
mod what_if;

pub use shift::evaluate_shifted;
pub use what_if::{what_if, WhatIf};

use ironcalc_base::cell::CellValue as EngineValue;
use ironcalc_base::expressions::types::CellReferenceIndex;
use ironcalc_base::{FormulaReads, Model};
use jade_xlsx_reader::{CellRef, CellValue, DateSystem, Workbook};
use std::collections::{HashMap, HashSet};
use thiserror::Error;

#[derive(Debug, Error)]
pub enum CalcError {
    /// Retained for API compatibility; evaluation now supports both epochs.
    #[error("the workbook counts dates from 1904, which the engine does not")]
    Unsupported1904,
    #[error("engine: {0}")]
    Engine(String),
}

pub type Result<T> = std::result::Result<T, CalcError>;

/// One formula cell's freshly computed value.
#[derive(Debug, Clone, PartialEq)]
pub struct ComputedCell {
    /// Tab-order index into [`Workbook::sheets`].
    pub sheet: usize,
    pub reference: CellRef,
    pub value: CellValue,
}

/// A formula cell the engine could not evaluate, left at its cached value.
#[derive(Debug, Clone, PartialEq)]
pub struct SkippedCell {
    pub sheet: usize,
    pub reference: CellRef,
    /// The engine result that disqualified itself, e.g. `#NAME?`.
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Recalculated {
    /// Every formula cell the engine evaluated, cached-equal results included.
    pub cells: Vec<ComputedCell>,
    pub skipped: Vec<SkippedCell>,
    /// The array formulas that spilled beyond their anchor cell, in document
    /// order: plain cells in the file, but the formula's values.
    pub spills: Vec<Spill>,
    /// Present only when explicitly requested by a dependency-aware consumer.
    pub dependencies: Option<ValueDependencies>,
}

/// Observed value dependencies from one actual calculation. Rectangles include
/// empty cells and are never expanded into whole-axis coordinate lists.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ValueDependencies {
    /// (formula sheet index, formula cell) -> (read sheet index, read range).
    pub reads:
        std::collections::BTreeMap<(usize, CellRef), Vec<(usize, jade_xlsx_reader::CellRange)>>,
    pub incomplete: bool,
}
fn value_dependencies(model: &mut Model<'_>) -> ValueDependencies {
    let trace = model.take_value_reads();
    let mut result = ValueDependencies {
        incomplete: trace.incomplete,
        ..Default::default()
    };
    for (cell, reads) in trace.cells {
        if cell.row <= 0 || cell.column <= 0 {
            result.incomplete = true;
            continue;
        }
        let key = (
            cell.sheet as usize,
            CellRef::new((cell.column - 1) as u32, (cell.row - 1) as u32),
        );
        let entries = result.reads.entry(key).or_default();
        for area in reads {
            if area.first_row <= 0 || area.first_column <= 0 {
                result.incomplete = true;
                continue;
            }
            entries.push((
                area.sheet as usize,
                jade_xlsx_reader::CellRange {
                    start: CellRef::new(
                        (area.first_column - 1) as u32,
                        (area.first_row - 1) as u32,
                    ),
                    end: CellRef::new((area.last_column - 1) as u32, (area.last_row - 1) as u32),
                },
            ));
        }
        entries.sort_by_key(|(sheet, r)| (*sheet, r.start, r.end));
    }
    result
}

/// What one array formula spilled.
#[derive(Debug, Clone, PartialEq)]
pub struct Spill {
    pub sheet: usize,
    pub anchor: CellRef,
    /// The anchor and every cell the formula filled.
    pub range: jade_xlsx_reader::CellRange,
    /// The cells beside the anchor, row by row, with their values.
    pub cells: Vec<ComputedCell>,
}

/// Evaluates every formula in the workbook.
pub fn evaluate(workbook: &Workbook) -> Result<Recalculated> {
    evaluate_in_time_zone(workbook, "UTC")
}

/// Validate an IANA time-zone identifier against the calculation backend.
pub fn validate_time_zone(time_zone: &str) -> Result<()> {
    Model::new_empty("workbook", "en", time_zone, "en")
        .map(|_| ())
        .map_err(CalcError::Engine)
}

/// Evaluate with the host's time zone and one clock instant for the whole pass,
/// including any re-projections needed for unsupported formulas.
pub fn evaluate_in_time_zone(workbook: &Workbook, time_zone: &str) -> Result<Recalculated> {
    evaluate_with_manual_filter_rows(workbook, time_zone, &std::collections::BTreeMap::new())
}

/// Preserve known manual hides while evaluating a nondynamic filter snapshot.
pub fn evaluate_with_manual_filter_rows(
    workbook: &Workbook,
    time_zone: &str,
    manual: &std::collections::BTreeMap<String, HashSet<u32>>,
) -> Result<Recalculated> {
    evaluate_with_dependency_setting(workbook, time_zone, manual, false)
}
/// Evaluate normally and retain actual cell/range reads for refresh scheduling.
pub fn evaluate_with_value_dependencies(
    workbook: &Workbook,
    time_zone: &str,
    manual: &std::collections::BTreeMap<String, HashSet<u32>>,
) -> Result<Recalculated> {
    evaluate_with_dependency_setting(workbook, time_zone, manual, true)
}
fn evaluate_with_dependency_setting(
    workbook: &Workbook,
    time_zone: &str,
    manual: &std::collections::BTreeMap<String, HashSet<u32>>,
    trace: bool,
) -> Result<Recalculated> {
    let instant = ironcalc_base::get_milliseconds_since_epoch();
    with_workbook_scopes(workbook, manual, instant, || {
        evaluate_at_instant(workbook, time_zone, trace, false).map(|(outcome, _)| outcome)
    })
}

/// A model kept after a complete evaluation — every formula parsed and
/// answered, nothing spilled — so that the next evaluation of the same
/// workbook with a few values typed can set them in it and evaluate again,
/// rather than build it from every cell once more.
pub struct Session {
    model: Model<'static>,
    projected: Vec<(usize, CellRef)>,
    time_zone: String,
    /// What the formulas read, once typing has asked for it.
    reads: Option<FormulaReads>,
    /// Whether the last evaluation settled every formula for good, so that
    /// the next one only has to look at what the typed values reach.
    settled: bool,
    /// The quarter of an hour of the last evaluation. Text such as "1/2"
    /// reads as a date of the current year, in any formula; every time zone
    /// starts its year on a quarter.
    quarter: i64,
    /// The values [`Session::put_back`] left for the next evaluation to set.
    values_put_back: Vec<(usize, CellRef, CellValue)>,
    /// The formulas whose cached values were replaced with them.
    formulas_put_back: Vec<(usize, CellRef)>,
}

impl Session {
    /// Notes that the workbook went back to holding `values`, and other
    /// cached values in `formulas`, as Undo, Redo and pastes have it. The
    /// next [`reevaluate`] sets the values along with those typed, and
    /// answers for the formulas whether or not anything reaches them. None of
    /// the cells may hold a formula before or after.
    pub fn put_back(
        &mut self,
        values: impl IntoIterator<Item = (usize, CellRef, CellValue)>,
        formulas: impl IntoIterator<Item = (usize, CellRef)>,
    ) {
        self.values_put_back.extend(values);
        self.formulas_put_back.extend(formulas);
    }

    /// How many values wait for the next evaluation to set them.
    pub fn waiting(&self) -> usize {
        self.values_put_back.len()
    }
}

fn quarter_of(instant: i64) -> i64 {
    instant.div_euclid(15 * 60 * 1000)
}

/// Whether no formula shows what the engine says for a function it does not
/// know. Whether one stands is judged against the workbook each time.
fn free_of_artifacts(cells: &[ComputedCell]) -> bool {
    !cells.iter().any(|cell| is_engine_artifact(&cell.value))
}

/// What [`reevaluate`] found.
#[derive(Debug, Clone, PartialEq)]
pub struct Reevaluated {
    /// The formula cells evaluated again, in sheet order. One left out holds
    /// the value it had.
    pub cells: Vec<ComputedCell>,
    /// Whether that is every formula.
    pub every: bool,
}

/// [`evaluate_with_manual_filter_rows`], keeping the model when the
/// evaluation was complete.
pub fn evaluate_keeping(
    workbook: &Workbook,
    time_zone: &str,
    manual: &std::collections::BTreeMap<String, HashSet<u32>>,
) -> Result<(Recalculated, Option<Session>)> {
    let instant = ironcalc_base::get_milliseconds_since_epoch();
    with_workbook_scopes(workbook, manual, instant, || {
        evaluate_at_instant(workbook, time_zone, false, true)
    })
}

/// Evaluates `workbook` again in the model `session` kept, with the plain
/// values in `typed` set in it first. `workbook` must be the one the
/// session evaluated with those values typed into it, and nothing else
/// changed. Only the formulas the values reach are evaluated where that is
/// known to give the same; `every` asks for the value of each formula all
/// the same. `None` when the answer cannot come from the kept model — another
/// time zone, or a formula now answered with an engine artifact or spilling
/// — and a full evaluation has to give it.
pub fn reevaluate(
    session: &mut Session,
    workbook: &Workbook,
    time_zone: &str,
    manual: &std::collections::BTreeMap<String, HashSet<u32>>,
    typed: &[(usize, CellRef, CellValue)],
    every: bool,
) -> Result<Option<Reevaluated>> {
    use ironcalc_base::date_system::{with_date_system, DateSystem as EngineDateSystem};
    if session.time_zone != time_zone {
        return Ok(None);
    }
    let mut values = std::mem::take(&mut session.values_put_back);
    let put_back = std::mem::take(&mut session.formulas_put_back);
    values.extend_from_slice(typed);
    let typed = values.as_slice();
    let instant = ironcalc_base::get_milliseconds_since_epoch();
    let system = match workbook.date_system {
        DateSystem::Nineteen00 => EngineDateSystem::Excel1900,
        DateSystem::Nineteen04 => EngineDateSystem::Excel1904,
    };
    // An error the engine has no value for is set as a formula giving it.
    let values_only = typed
        .iter()
        .all(|(_, _, value)| !matches!(value, CellValue::Error(_)));
    let same_time = quarter_of(instant) == session.quarter;
    session.quarter = quarter_of(instant);
    if !values_only {
        session.reads = None;
    } else if session.settled && session.reads.is_none() {
        session.reads = session.model.formula_reads();
    }
    let set = with_date_system(system, || set_typed(&mut session.model, typed));
    if !set {
        return Ok(None);
    }
    if values_only && same_time && session.settled {
        if let Some(reads) = &session.reads {
            let changed: Vec<CellReferenceIndex> = typed
                .iter()
                .map(|(sheet, at, _)| CellReferenceIndex {
                    sheet: *sheet as u32,
                    row: at.row as i32 + 1,
                    column: at.column as i32 + 1,
                })
                .collect();
            let model = &mut session.model;
            let evaluate =
                || with_date_system(system, || model.evaluate_affected(reads, &changed, &[]));
            // Hidden rows, formats and furigana matter only to formulas that
            // are evaluated every time.
            let affected = if reads.has_unconditional() {
                with_workbook_scopes(workbook, manual, instant, evaluate)
            } else {
                ironcalc_base::clock::with_milliseconds(instant, evaluate)
            };
            if let Some(affected) = affected {
                let mut found: Vec<(usize, CellRef)> = affected
                    .into_iter()
                    .map(|cell| {
                        let at = CellRef::new(cell.column as u32 - 1, cell.row as u32 - 1);
                        (cell.sheet as usize, at)
                    })
                    .collect();
                if !put_back.is_empty() {
                    // One typed over since holds a value, not an answer.
                    found.extend(put_back.into_iter().filter(|(sheet, at)| {
                        workbook.sheets[*sheet]
                            .cell_at(*at)
                            .is_some_and(|cell| cell.formula.is_some())
                    }));
                    found.sort_unstable_by_key(|(sheet, at)| (*sheet, at.row, at.column));
                    found.dedup();
                }
                let cells = found
                    .into_iter()
                    .map(|(sheet, reference)| {
                        Ok(ComputedCell {
                            sheet,
                            reference,
                            value: read_cell_value(
                                &session.model,
                                sheet as u32,
                                reference.row as i32 + 1,
                                reference.column as i32 + 1,
                            )?,
                        })
                    })
                    .collect::<Result<Vec<_>>>()?;
                if free_of_artifacts(&cells) {
                    if !every {
                        return Ok(Some(Reevaluated {
                            cells,
                            every: false,
                        }));
                    }
                    let round = read_back(&session.model, workbook, &session.projected)?;
                    return Ok(Some(Reevaluated {
                        cells: round.cells,
                        every: true,
                    }));
                }
            }
        }
    }
    with_workbook_scopes(workbook, manual, instant, || {
        with_date_system(system, || {
            session.model.evaluate();
            let round = read_back(&session.model, workbook, &session.projected)?;
            if !round.disqualified.is_empty() || !round.spills.is_empty() {
                return Ok(None);
            }
            session.settled = free_of_artifacts(&round.cells);
            Ok(Some(Reevaluated {
                cells: round.cells,
                every: true,
            }))
        })
    })
}

/// Puts the typed values in the model; `false` when it cannot.
fn set_typed(model: &mut Model<'_>, typed: &[(usize, CellRef, CellValue)]) -> bool {
    for (sheet, reference, value) in typed {
        if value.is_empty() {
            // `set_literal` leaves a cell without a value unset, which here
            // still holds the value cleared.
            let cell = ironcalc_base::expressions::types::Area {
                sheet: *sheet as u32,
                row: reference.row as i32 + 1,
                column: reference.column as i32 + 1,
                width: 1,
                height: 1,
            };
            if model.range_clear_contents(&cell).is_err() {
                return false;
            }
            continue;
        }
        set_literal(
            model,
            *sheet as u32,
            reference.row as i32 + 1,
            reference.column as i32 + 1,
            value,
        );
    }
    true
}

/// The time zone as the `'static` string a kept model holds: one copy per
/// zone ever used, so the few a session sees cost a few bytes for good.
fn static_zone(time_zone: &str) -> &'static str {
    static ZONES: std::sync::Mutex<Vec<&'static str>> = std::sync::Mutex::new(Vec::new());
    let mut zones = ZONES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(zone) = zones.iter().find(|zone| **zone == time_zone) {
        return zone;
    }
    let zone: &'static str = Box::leak(time_zone.to_string().into_boxed_str());
    zones.push(zone);
    zone
}

/// Runs `body` with the rows the workbook hides, one clock instant and the
/// furigana saved with text cells in force, as every evaluation needs.
fn with_workbook_scopes<T>(
    workbook: &Workbook,
    manual: &std::collections::BTreeMap<String, HashSet<u32>>,
    instant: i64,
    body: impl FnOnce() -> T,
) -> T {
    let visibility = workbook
        .sheets
        .iter()
        .map(|sheet| {
            let (filtered_ranges, unknown_filtered_range) = workbook.filtered_row_ranges(sheet);
            ironcalc_base::row_visibility::SheetVisibility {
                default_hidden: sheet.default_rows_hidden,
                overrides: sheet
                    .rows
                    .iter()
                    .filter(|row| {
                        row.hidden != sheet.default_rows_hidden
                            && row.index < jade_xlsx_reader::model::MAX_ROW_COUNT
                    })
                    .map(|row| (row.index as i32 + 1, row.hidden))
                    .collect(),
                filtered_ranges: filtered_ranges
                    .into_iter()
                    .map(|(start, end)| (start as i32 + 1, end as i32 + 1))
                    .collect(),
                unknown_filtered_range,
                manual_hidden_rows: manual
                    .get(&sheet.name)
                    .into_iter()
                    .flat_map(|rows| rows.iter())
                    .copied()
                    .chain(
                        sheet
                            .filter_row_state
                            .as_ref()
                            .filter(|state| !state.invalid)
                            .into_iter()
                            .flat_map(|state| state.manual.difference(&state.filtered).copied()),
                    )
                    .filter(|row| *row < jade_xlsx_reader::model::MAX_ROW_COUNT)
                    .map(|row| row as i32 + 1)
                    .collect(),
                uncertain_filtered_ranges: sheet
                    .filter_row_state
                    .as_ref()
                    .is_some_and(|state| state.invalid),
            }
        })
        .collect();
    let body = || match looks(workbook) {
        Some(looks) => ironcalc_base::host::with_looks(looks, body),
        None => body(),
    };
    ironcalc_base::row_visibility::with_visibility(visibility, || {
        ironcalc_base::clock::with_milliseconds(instant, || {
            // The furigana saved with text cells, for PHONETIC.
            let readings = workbook
                .sheets
                .iter()
                .enumerate()
                .flat_map(|(index, sheet)| {
                    sheet.phonetic_readings.iter().map(move |(at, reading)| {
                        (
                            (index as u32, at.row as i32 + 1, at.column as i32 + 1),
                            reading.clone(),
                        )
                    })
                })
                .collect();
            ironcalc_base::phonetic::with_readings(readings, body)
        })
    })
}

/// The book as the application has it open, for CELL and INFO.
pub use ironcalc_base::host::Document;

/// Runs `operation` — evaluations of the workbook — with `document` known
/// to CELL("filename") and INFO.
pub fn with_document<T>(document: Document, operation: impl FnOnce() -> T) -> T {
    ironcalc_base::host::with_document(document, operation)
}

/// The cells' formats and the columns' widths for CELL, which the engine's
/// model does not hold; `None` when no formula asks for them.
fn looks(workbook: &Workbook) -> Option<ironcalc_base::host::Looks> {
    use ironcalc_base::host::{characters_of_width, CellLook, Looks};
    use ironcalc_base::types::HorizontalAlignment as Engine;
    use jade_xlsx_reader::model::HorizontalAlignment;
    let asks = workbook.sheets.iter().any(|sheet| {
        sheet
            .rows
            .iter()
            .flat_map(|row| &row.cells)
            .filter_map(|cell| cell.formula.as_deref())
            .any(|formula| {
                let formula = formula.to_ascii_uppercase();
                formula.contains("CELL(") || formula.contains("FORMULATEXT")
            })
    });
    let protected_formulas = workbook
        .sheets
        .iter()
        .any(|sheet| sheet.protection.is_some())
        && workbook
            .styles
            .cell_formats
            .iter()
            .any(|format| format.formula_hidden);
    if !asks && !protected_formulas {
        return None;
    }
    let styles = &workbook.styles;
    let formats: Vec<CellLook> = styles
        .cell_formats
        .iter()
        .map(|format| CellLook {
            number_format: styles
                .number_format_code(format)
                .unwrap_or("General")
                .to_string(),
            horizontal: match format.alignment.horizontal {
                HorizontalAlignment::Left => Engine::Left,
                HorizontalAlignment::Center => Engine::Center,
                HorizontalAlignment::Right => Engine::Right,
                HorizontalAlignment::Fill => Engine::Fill,
                HorizontalAlignment::Justify => Engine::Justify,
                HorizontalAlignment::CenterContinuous => Engine::CenterContinuous,
                HorizontalAlignment::General => Engine::General,
                _ => Engine::Distributed,
            },
            locked: !format.unlocked,
            formula_hidden: format.formula_hidden,
        })
        .collect();
    /// First and last column, style, width, and whether the width is custom.
    type ColumnSpan = (i32, i32, Option<u32>, Option<f32>, bool);
    struct SheetLooks {
        protected: bool,
        cells: HashMap<(i32, i32), u32>,
        rows: HashMap<i32, u32>,
        columns: Vec<ColumnSpan>,
        default_width: f64,
    }
    let sheets: Vec<SheetLooks> = workbook
        .sheets
        .iter()
        .map(|sheet| SheetLooks {
            protected: sheet.protection.is_some(),
            cells: sheet
                .rows
                .iter()
                .flat_map(|row| &row.cells)
                .filter_map(|cell| {
                    Some((
                        (
                            cell.reference.row as i32 + 1,
                            cell.reference.column as i32 + 1,
                        ),
                        cell.style_index?,
                    ))
                })
                .collect(),
            rows: sheet
                .rows
                .iter()
                .filter(|row| row.custom_format)
                .filter_map(|row| Some((row.index as i32 + 1, row.style_index?)))
                .collect(),
            columns: sheet
                .columns
                .iter()
                .map(|span| {
                    (
                        span.first as i32 + 1,
                        span.last as i32 + 1,
                        span.style_index,
                        span.width_chars,
                        span.custom_width,
                    )
                })
                .collect(),
            // Excel's default: 8.43 characters, 9.140625 in the file.
            default_width: sheet.default_column_width_chars.unwrap_or(9.140625) as f64,
        })
        .collect();
    let sheets = std::rc::Rc::new(sheets);
    let widths = sheets.clone();
    Some(Looks {
        cell: Box::new(move |sheet, row, column| {
            let looks = sheets.get(sheet as usize)?;
            let index = looks
                .cells
                .get(&(row, column))
                .or_else(|| looks.rows.get(&row))
                .copied()
                .or_else(|| {
                    looks
                        .columns
                        .iter()
                        .find(|span| span.0 <= column && column <= span.1)
                        .and_then(|span| span.2)
                })
                .unwrap_or(0);
            formats.get(index as usize).cloned().map(|mut format| {
                format.formula_hidden &= looks.protected;
                format
            })
        }),
        column: Box::new(move |sheet, column| {
            let looks = widths.get(sheet as usize)?;
            let span = looks
                .columns
                .iter()
                .find(|span| span.0 <= column && column <= span.1);
            let width = span
                .and_then(|span| span.3)
                .map(f64::from)
                .unwrap_or(looks.default_width);
            let custom = span.is_some_and(|span| span.4 && span.3.is_some());
            Some((characters_of_width(width), !custom))
        }),
    })
}

/// Evaluates the workbook to a fixed point over the formulas the engine
/// answers with artifacts; with `keep`, also hands back the model when the
/// first round was complete.
fn evaluate_at_instant(
    workbook: &Workbook,
    time_zone: &str,
    trace: bool,
    keep: bool,
) -> Result<(Recalculated, Option<Session>)> {
    let (outcome, model, projected, complete) = settle(workbook, time_zone, trace)?;
    let session = (keep && complete && !trace).then(|| Session {
        model,
        projected,
        time_zone: time_zone.to_string(),
        reads: None,
        settled: free_of_artifacts(&outcome.cells),
        quarter: quarter_of(ironcalc_base::get_milliseconds_since_epoch()),
        values_put_back: Vec::new(),
        formulas_put_back: Vec::new(),
    });
    Ok((outcome, session))
}

/// What [`evaluate_at_instant`] settles on: the outcome, the model it was
/// read from, the cells projected as formulas there, and whether the
/// evaluation was complete — nothing skipped, nothing spilled.
type Settled = (Recalculated, Model<'static>, Vec<(usize, CellRef)>, bool);

fn settle(workbook: &Workbook, time_zone: &str, trace: bool) -> Result<Settled> {
    let zone = static_zone(time_zone);
    // Each skipped cell and what it holds: its cached value, or the engine's
    // answer when nothing is cached.
    let mut skipped: HashMap<(usize, CellRef), CellValue> = HashMap::new();
    let formula_count: usize = workbook
        .sheets
        .iter()
        .map(|sheet| {
            sheet
                .rows
                .iter()
                .flat_map(|row| &row.cells)
                .filter(|cell| cell.formula.is_some())
                .count()
        })
        .sum();

    // Fixed point over the skip set: a formula the engine answers with an
    // engine artifact is re-projected as its cached value and the model is
    // evaluated again. One cell per round, in document order — an artifact
    // often merely propagates from another one, and skipping the first lets
    // its dependents come back clean the next round instead of being written
    // off with it. `formula_count` bounds the rounds.
    let mut reasons: Vec<SkippedCell> = Vec::new();
    for _ in 0..=formula_count {
        let (mut model, projected, unparsed) = project(workbook, &skipped, zone, trace)?;
        let round = read_back(&model, workbook, &projected)?;

        let Some(first) = round.disqualified.first().cloned() else {
            let mut cells = round.cells;
            // A skipped cell with nothing cached shows the engine's answer.
            for cell in &reasons {
                let value = &skipped[&(cell.sheet, cell.reference)];
                if cached_value(workbook, cell.sheet, cell.reference) != *value {
                    cells.push(ComputedCell {
                        sheet: cell.sheet,
                        reference: cell.reference,
                        value: value.clone(),
                    });
                }
            }
            let complete = reasons.is_empty() && unparsed.is_empty() && round.spills.is_empty();
            reasons.extend(unparsed);
            let outcome = Recalculated {
                cells,
                skipped: reasons,
                spills: round.spills,
                dependencies: trace.then(|| value_dependencies(&mut model)),
            };
            return Ok((outcome, model, projected, complete));
        };
        let holds = match cached_value(workbook, first.sheet, first.reference) {
            CellValue::Empty => CellValue::Error(first.reason.clone()),
            cached => cached,
        };
        skipped.insert((first.sheet, first.reference), holds);
        reasons.push(first);
    }
    Err(CalcError::Engine(
        "the skip set failed to converge".to_string(),
    ))
}

/// The engine model, which formula cells were projected as formulas, and the
/// formulas the engine's parser refused (projected as their cached values).
type Projection<'a> = (Model<'a>, Vec<(usize, CellRef)>, Vec<SkippedCell>);

fn project<'a>(
    workbook: &Workbook,
    skipped: &HashMap<(usize, CellRef), CellValue>,
    time_zone: &'a str,
    trace: bool,
) -> Result<Projection<'a>> {
    use ironcalc_base::date_system::{with_date_system, DateSystem as EngineDateSystem};
    let system = match workbook.date_system {
        DateSystem::Nineteen00 => EngineDateSystem::Excel1900,
        DateSystem::Nineteen04 => EngineDateSystem::Excel1904,
    };
    with_date_system(system, || {
        project_with_epoch(workbook, skipped, time_zone, trace)
    })
}

/// Formulas the engine parsed in an earlier model of the same workbook:
/// each cell's formula text and the shared form it parsed to. A model is
/// built afresh for every recalculation, and parsing every formula again is
/// most of its cost; a formula whose shared form the new model already holds
/// — every row of a filled-down column after the first — needs no parse.
struct ParsedFormulas {
    /// What the parses depend on besides the text and the cell: the sheets,
    /// tables and names. Another set of them empties the cache.
    context: u64,
    cells: HashMap<(u32, i32, i32), ParsedFormula>,
}

struct ParsedFormula {
    text: String,
    shared: String,
    dynamic: bool,
    intersect: bool,
}

thread_local! {
    static PARSED: std::cell::RefCell<ParsedFormulas> = std::cell::RefCell::new(ParsedFormulas {
        context: 0,
        cells: HashMap::new(),
    });
}

/// Cells remembered before the cache is let go, so that it stays tens of
/// megabytes at most.
const PARSED_FORMULA_LIMIT: usize = 1 << 20;

/// What a formula parses against in [`project_structure`].
fn parse_context(workbook: &Workbook) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    for sheet in &workbook.sheets {
        sheet.name.hash(&mut hasher);
        for table in &sheet.tables {
            table.name.hash(&mut hasher);
            table.display_name.hash(&mut hasher);
            (table.reference.start, table.reference.end).hash(&mut hasher);
            table.columns.hash(&mut hasher);
            (table.header_row_count, table.totals_row_count).hash(&mut hasher);
        }
    }
    for name in &workbook.defined_names {
        (&name.name, name.local_sheet_index, &name.formula).hash(&mut hasher);
    }
    hasher.finish()
}

/// Sets `formula` in the cell, from the shared form an earlier model parsed
/// it to when this model holds that already, else by parsing it.
fn set_formula(
    model: &mut Model<'_>,
    cache: &mut ParsedFormulas,
    (sheet, row, column): (u32, i32, i32),
    formula: String,
    intersect: bool,
) -> std::result::Result<(), String> {
    if let Some(parsed) = cache.cells.get(&(sheet, row, column)) {
        if parsed.text == formula
            && parsed.intersect == intersect
            && model.update_cell_with_shared_formula(
                sheet,
                row,
                column,
                &parsed.shared,
                parsed.dynamic,
            )?
        {
            return Ok(());
        }
    }
    let (shared, dynamic) = if intersect {
        model.update_cell_with_intersected_formula_shared(sheet, row, column, formula.clone())?
    } else {
        model.update_cell_with_formula_shared(sheet, row, column, formula.clone())?
    };
    if cache.cells.len() >= PARSED_FORMULA_LIMIT {
        cache.cells.clear();
    }
    cache.cells.insert(
        (sheet, row, column),
        ParsedFormula {
            text: formula,
            shared,
            dynamic,
            intersect,
        },
    );
    Ok(())
}

/// The formula of a cell as the engine is given it. A reference into a deleted
/// sheet reads `#REF!B4` in the file; Excel evaluates it as `#REF!`.
fn engine_formula(workbook: &Workbook, sheet: usize, at: CellRef, formula: &str) -> String {
    let formula = table_formula(workbook, sheet, Some(at), formula);
    format!("={}", jade_xlsx_reader::collapse_ref_errors(&formula))
}

/// Display identity is separate from the executable formula. Dynamic and
/// unresolved array anchors must not inherit legacy CSE braces.
fn source_formula_text(workbook: &Workbook, sheet: usize, at: CellRef, formula: &str) -> String {
    let display = format!(
        "={}",
        formula_text::to_display_formula(formula.strip_prefix('=').unwrap_or(formula))
    );
    if workbook.sheets.get(sheet).is_some_and(|sheet| {
        sheet.array_formulas.iter().any(|array| {
            array.anchor == at && array.kind == jade_xlsx_reader::ArrayFormulaKind::Legacy
        })
    }) {
        format!("{{{display}}}")
    } else {
        display
    }
}

fn fixed_array_size(
    array: &jade_xlsx_reader::ArrayFormula,
) -> std::result::Result<(i32, i32), String> {
    let width = array
        .range
        .end
        .column
        .checked_sub(array.anchor.column)
        .and_then(|v| v.checked_add(1));
    let height = array
        .range
        .end
        .row
        .checked_sub(array.anchor.row)
        .and_then(|v| v.checked_add(1));
    let (Some(width), Some(height)) = (width, height) else {
        return Err("Invalid CSE range".into());
    };
    if array.range.start != array.anchor || u64::from(width) * u64::from(height) > (1 << 20) {
        return Err("CSE range exceeds the eager calculation budget".into());
    }
    Ok((width as i32, height as i32))
}

/// Newly entered AE formulas whose meaning changes under ordinary persisted
/// formula evaluation. Scalar-result aggregates can need this too; an actual
/// multi-cell spill is not the only reason to save an array declaration.
pub fn formulas_requiring_array_evaluation(
    workbook: &Workbook,
    formulas: &[(usize, CellRef, String)],
) -> Result<Vec<(usize, CellRef)>> {
    if formulas.is_empty() {
        return Ok(Vec::new());
    }
    let mut model = project_structure(workbook, "UTC")?;
    let mut arrays = Vec::new();
    for (sheet, at, formula) in formulas {
        if workbook.sheets.get(*sheet).is_none()
            || at.row >= jade_xlsx_reader::model::MAX_ROW_COUNT
            || at.column >= jade_xlsx_reader::model::MAX_COLUMN_COUNT
        {
            return Err(CalcError::Engine("Invalid formula entry position".into()));
        }
        let text = format!(
            "={}",
            jade_xlsx_reader::collapse_ref_errors(&table_formula(
                workbook,
                *sheet,
                Some(*at),
                formula.strip_prefix('=').unwrap_or(formula)
            ))
        );
        if model
            .formula_requires_array_evaluation(
                *sheet as u32,
                at.row as i32 + 1,
                at.column as i32 + 1,
                &text,
            )
            .map_err(CalcError::Engine)?
        {
            arrays.push((*sheet, *at));
        }
    }
    Ok(arrays)
}

/// CSE formulas evaluate in their declared area rather than being re-inferred
/// as dynamic arrays. Keep unbounded declarations out of eager allocation.
fn set_projected_formula(
    model: &mut Model<'_>,
    workbook: &Workbook,
    sheet: usize,
    at: CellRef,
    formula: String,
) -> std::result::Result<(), String> {
    let position = (sheet as u32, at.row as i32 + 1, at.column as i32 + 1);
    let fixed = workbook.sheets[sheet].array_formulas.iter().find(|array| {
        array.anchor == at && array.kind == jade_xlsx_reader::ArrayFormulaKind::Legacy
    });
    if let Some(array) = fixed {
        let (width, height) = fixed_array_size(array)?;
        model.set_user_array_formula(position.0, position.1, position.2, width, height, &formula)
    } else {
        let intersect = !workbook.sheets[sheet]
            .array_formulas
            .iter()
            .any(|array| array.anchor == at);
        PARSED.with(|parsed| {
            set_formula(
                model,
                &mut parsed.borrow_mut(),
                position,
                formula,
                intersect,
            )
        })
    }
}

fn project_with_epoch<'a>(
    workbook: &Workbook,
    skipped: &HashMap<(usize, CellRef), CellValue>,
    time_zone: &'a str,
    trace: bool,
) -> Result<Projection<'a>> {
    let mut model = project_structure(workbook, time_zone)?;
    configure_calculation(&mut model, workbook);
    let context = parse_context(workbook);
    PARSED.with(|parsed| {
        let mut parsed = parsed.borrow_mut();
        if parsed.context != context {
            parsed.context = context;
            parsed.cells.clear();
        }
    });
    let mut projected = Vec::new();
    let mut unparsed: Vec<SkippedCell> = Vec::new();
    for (index, sheet) in workbook.sheets.iter().enumerate() {
        let engine_sheet = index as u32;
        for row in &sheet.rows {
            let engine_row = row.index as i32 + 1;
            // What an array formula spills is not put in the model, and a row
            // of nothing else must not be there either.
            if sheet.array_formulas.is_empty() {
                let valued = row.cells.iter().filter(|cell| !cell.value.is_empty());
                let _ = model.reserve_row(engine_sheet, engine_row, valued.count());
            }
            for cell in &row.cells {
                let engine_column = cell.reference.column as i32 + 1;
                // An array formula's output, stored beside its anchor: the
                // engine spills it again, and a literal there would block
                // the spill (`#SPILL!`).
                if cell.formula.is_none()
                    && sheet.array_formulas.iter().any(|array| {
                        array.outputs_to(cell.reference)
                            && !skipped.contains_key(&(index, array.anchor))
                            && !unparsed
                                .iter()
                                .any(|cell| cell.sheet == index && cell.reference == array.anchor)
                            && (array.kind != jade_xlsx_reader::ArrayFormulaKind::Legacy
                                || fixed_array_size(array).is_ok())
                    })
                {
                    continue;
                }
                let held = skipped.get(&(index, cell.reference));
                if let (Some(formula), None) = (&cell.formula, held) {
                    let text = engine_formula(workbook, index, cell.reference, formula);
                    let set =
                        set_projected_formula(&mut model, workbook, index, cell.reference, text);
                    if set.is_ok() {
                        model.set_source_formula(
                            engine_sheet,
                            engine_row,
                            engine_column,
                            Some(source_formula_text(
                                workbook,
                                index,
                                cell.reference,
                                formula,
                            )),
                        );
                        if workbook.iteration.enabled {
                            // Iterative calculation goes on from the value
                            // the formula was saved with.
                            seed_formula_value(
                                &mut model,
                                (engine_sheet, engine_row, engine_column),
                                &cell.value,
                            );
                        }
                        projected.push((index, cell.reference));
                        continue;
                    }
                    // The formula did not parse: fall through to the cached
                    // value and report the skip.
                    unparsed.push(SkippedCell {
                        sheet: index,
                        reference: cell.reference,
                        reason: set
                            .err()
                            .unwrap_or_else(|| "the engine could not parse the formula".into()),
                    });
                }
                let value = held.unwrap_or(&cell.value);
                put_literal(&mut model, engine_sheet, engine_row, engine_column, value);
                if let Some(formula) = &cell.formula {
                    model.set_source_formula(
                        engine_sheet,
                        engine_row,
                        engine_column,
                        Some(source_formula_text(
                            workbook,
                            index,
                            cell.reference,
                            formula,
                        )),
                    );
                }
            }
        }
    }
    for (index, sheet) in workbook.sheets.iter().enumerate() {
        for array in sheet.array_formulas.iter().filter(|array| {
            array.kind == jade_xlsx_reader::ArrayFormulaKind::Legacy
                && array.range.start == array.anchor
        }) {
            model.register_source_array_formula(
                index as u32,
                array.anchor.row as i32 + 1,
                array.anchor.column as i32 + 1,
                array.range.end.row as i32 + 1,
                array.range.end.column as i32 + 1,
            );
        }
    }
    if trace {
        model.trace_value_reads(1_000_000);
    }
    model.evaluate();
    Ok((model, projected, unparsed))
}

/// An engine model with the workbook's sheets, tables and names, and no
/// cells yet.
fn project_structure<'a>(workbook: &Workbook, time_zone: &'a str) -> Result<Model<'a>> {
    let mut model =
        Model::new_empty("workbook", "en", time_zone, "en").map_err(CalcError::Engine)?;
    model.set_text_compatibility_version(workbook.compatibility_version.unwrap_or(1));

    for (index, sheet) in workbook.sheets.iter().enumerate() {
        if index == 0 {
            if sheet.name != "Sheet1" {
                model
                    .rename_sheet_by_index(0, &sheet.name)
                    .map_err(CalcError::Engine)?;
            }
        } else {
            model.add_sheet(&sheet.name).map_err(CalcError::Engine)?;
        }
        model.workbook.worksheets[index].merge_cells = sheet
            .merges
            .iter()
            .filter_map(|range| engine_range(*range))
            .collect();
    }

    model.set_pivot_regions(pivot::regions(workbook));

    // Tables before formulas, so structured references (`Table1[Amount]`)
    // parse.
    for sheet in &workbook.sheets {
        for table in &sheet.tables {
            if let Some(table) = engine_table(&sheet.name, table) {
                model.add_table(table);
            }
        }
    }

    // Names before formulas, so a projected formula that uses one parses.
    // A name the engine rejects is left out; formulas using it disqualify
    // themselves through the `#NAME?` path.
    for name in &workbook.defined_names {
        let scope = name
            .local_sheet_index
            .and_then(|index| u32::try_from(index).ok());
        let formula = jade_xlsx_reader::collapse_ref_errors(&name.formula);
        let _ = model.new_defined_name(&name.name, scope, &formula);
    }
    Ok(model)
}

fn engine_range(range: jade_xlsx_reader::CellRange) -> Option<String> {
    use ironcalc_base::expressions::utils::number_to_column;
    let corner = |reference: CellRef| {
        Some(format!(
            "{}{}",
            number_to_column(reference.column as i32 + 1)?,
            reference.row + 1
        ))
    };
    Some(format!("{}:{}", corner(range.start)?, corner(range.end)?))
}

/// A table as the engine holds it: its range in A1 form and its columns.
fn engine_table(
    sheet: &str,
    table: &jade_xlsx_reader::Table,
) -> Option<ironcalc_base::types::Table> {
    Some(ironcalc_base::types::Table {
        name: table.name.clone(),
        display_name: table.display_name.clone(),
        sheet_name: sheet.to_string(),
        reference: engine_range(table.reference)?,
        totals_row_count: table.totals_row_count,
        header_row_count: table.header_row_count,
        header_row_dxf_id: None,
        data_dxf_id: None,
        totals_row_dxf_id: None,
        columns: table
            .columns
            .iter()
            .enumerate()
            .map(|(index, name)| ironcalc_base::types::TableColumn {
                id: index as u32 + 1,
                name: name.clone(),
                ..Default::default()
            })
            .collect(),
        style_info: Default::default(),
        has_filters: table.auto_filter,
    })
}

/// The workbook's calculation options in the engine: iterative calculation
/// and precision as displayed.
fn configure_calculation(model: &mut Model<'_>, workbook: &Workbook) {
    let iteration = workbook.iteration;
    model.set_iterative_calculation(
        iteration
            .enabled
            .then_some((iteration.count, iteration.delta)),
    );
    if workbook.full_precision {
        return;
    }
    // Each formula cell's number format; General, which shows the number
    // in full, is left out.
    let styles = &workbook.styles;
    let mut formats: HashMap<(u32, i32, i32), String> = HashMap::new();
    for (index, sheet) in workbook.sheets.iter().enumerate() {
        for row in &sheet.rows {
            for cell in row.cells.iter().filter(|cell| cell.formula.is_some()) {
                let style = cell
                    .style_index
                    .or(row.style_index.filter(|_| row.custom_format))
                    .and_then(|style| styles.cell_formats.get(style as usize));
                let Some(code) = style.and_then(|format| styles.number_format_code(format)) else {
                    continue;
                };
                if code.eq_ignore_ascii_case("General") {
                    continue;
                }
                formats.insert(
                    (
                        index as u32,
                        row.index as i32 + 1,
                        cell.reference.column as i32 + 1,
                    ),
                    code.to_string(),
                );
            }
        }
    }
    model.set_precision_as_displayed(Some(Box::new(move |sheet, row, column| {
        formats.get(&(sheet, row, column)).cloned()
    })));
}

/// The saved value of the formula at `(sheet, row, column)` as the value
/// the engine holds for it before it is calculated.
fn seed_formula_value(
    model: &mut Model<'_>,
    (sheet, row, column): (u32, i32, i32),
    value: &CellValue,
) {
    use ironcalc_base::types::FormulaValue;
    let value = match value {
        CellValue::Number(number) => FormulaValue::Number(*number),
        CellValue::Text(text) => FormulaValue::Text(text.clone()),
        CellValue::Bool(flag) => FormulaValue::Boolean(*flag),
        CellValue::Error(_) | CellValue::Empty => return,
    };
    let _ = model.set_formula_cached_value(sheet, row, column, value);
}

fn set_literal(model: &mut Model<'_>, sheet: u32, row: i32, column: i32, value: &CellValue) {
    model.set_source_formula(sheet, row, column, None);
    put_literal(model, sheet, row, column, value);
}

/// [`set_literal`] in a cell that has held no formula.
fn put_literal(model: &mut Model<'_>, sheet: u32, row: i32, column: i32, value: &CellValue) {
    // Projection failures here are deliberate no-ops: an unset cell reads as
    // empty, the conservative meaning for a value the engine cannot hold.
    let _ = match value {
        CellValue::Number(number) => model.update_cell_with_number(sheet, row, column, *number),
        CellValue::Text(text) => model.update_cell_with_text(sheet, row, column, text),
        CellValue::Bool(flag) => model.update_cell_with_bool(sheet, row, column, *flag),
        // Keep literal errors distinct from formulas for ISFORMULA and
        // FORMULATEXT. Unknown errors retain the conservative fallback.
        CellValue::Error(error) => {
            if matches!(
                error.as_str(),
                "#NULL!"
                    | "#DIV/0!"
                    | "#VALUE!"
                    | "#REF!"
                    | "#NAME?"
                    | "#NUM!"
                    | "#N/A"
                    | "#SPILL!"
                    | "#CALC!"
                    | "#ERROR!"
                    | "#CIRC!"
            ) {
                model.set_user_input(sheet, row, column, error.clone())
            } else {
                model.update_cell_with_formula(sheet, row, column, format!("={error}"))
            }
        }
        CellValue::Empty => Ok(()),
    };
}

struct Round {
    cells: Vec<ComputedCell>,
    disqualified: Vec<SkippedCell>,
    spills: Vec<Spill>,
}

fn read_back(
    model: &Model<'_>,
    workbook: &Workbook,
    projected: &[(usize, CellRef)],
) -> Result<Round> {
    let mut cells = Vec::new();
    let mut disqualified = Vec::new();
    let mut spills = Vec::new();
    for (sheet_index, reference) in projected {
        spills.extend(spill_of(model, *sheet_index, *reference)?);
        let value = read_cell_value(
            model,
            *sheet_index as u32,
            reference.row as i32 + 1,
            reference.column as i32 + 1,
        )?;
        // An artifact the cell's own formula produced overwrites nothing
        // Excel computed only when the cache holds the same answer and the
        // file is not waiting on a full calculation that would replace it.
        if is_engine_artifact(&value)
            && !genuine_name_error(model, workbook, *sheet_index, *reference)
            && artifact_starts_here(model, *sheet_index, *reference)
            && (cached_value(workbook, *sheet_index, *reference) != value
                || workbook.full_calculation_on_load)
        {
            disqualified.push(SkippedCell {
                sheet: *sheet_index,
                reference: *reference,
                reason: match &value {
                    CellValue::Error(text) => text.clone(),
                    _ => "engine artifact".to_string(),
                },
            });
            continue;
        }
        cells.push(ComputedCell {
            sheet: *sheet_index,
            reference: *reference,
            value,
        });
    }
    Ok(Round {
        cells,
        disqualified,
        spills,
    })
}

/// What an array formula at `anchor` spilled beside it, if it spilled.
fn spill_of(model: &Model<'_>, sheet: usize, anchor: CellRef) -> Result<Option<Spill>> {
    use ironcalc_base::types::Cell;
    let Ok(worksheet) = model.workbook.worksheet(sheet as u32) else {
        return Ok(None);
    };
    let (row, column) = (anchor.row as i32 + 1, anchor.column as i32 + 1);
    let Some(Cell::ArrayFormula {
        r: (width, height), ..
    }) = worksheet.cell(row, column)
    else {
        return Ok(None);
    };
    if *width <= 1 && *height <= 1 {
        return Ok(None);
    }
    let mut values = Vec::new();
    for down in 0..*height {
        for across in 0..*width {
            if (down, across) == (0, 0) {
                continue;
            }
            let value = read_cell_value(model, sheet as u32, row + down, column + across)?;
            values.push(ComputedCell {
                sheet,
                reference: CellRef::new(anchor.column + across as u32, anchor.row + down as u32),
                value,
            });
        }
    }
    Ok(Some(Spill {
        sheet,
        anchor,
        range: jade_xlsx_reader::CellRange {
            start: anchor,
            end: CellRef::new(
                anchor.column + (*width as u32).saturating_sub(1),
                anchor.row + (*height as u32).saturating_sub(1),
            ),
        },
        cells: values,
    }))
}

fn cached_value(workbook: &Workbook, sheet: usize, reference: CellRef) -> CellValue {
    workbook.sheets[sheet]
        .cell_at(reference)
        .map(|cell| cell.value.clone())
        .unwrap_or(CellValue::Empty)
}

/// Whether an engine artifact in this cell comes from its own formula, not
/// from a cell it reads. One that only passes another cell's along is that
/// cell's to answer for: skipped there, this one evaluates clean next round;
/// shown there — a misspelt function just typed — Excel shows it here too.
/// An error the engine did not trace to a cell counts as this one's.
fn artifact_starts_here(model: &Model<'_>, sheet: usize, reference: CellRef) -> bool {
    use ironcalc_base::types::{Cell, FormulaValue};
    let Ok(worksheet) = model.workbook.worksheet(sheet as u32) else {
        return true;
    };
    let origin = match worksheet.cell(reference.row as i32 + 1, reference.column as i32 + 1) {
        Some(Cell::CellFormula {
            v: FormulaValue::Error { o, .. },
            ..
        })
        | Some(Cell::ArrayFormula {
            v: FormulaValue::Error { o, .. },
            ..
        }) => o,
        _ => return true,
    };
    let Some((origin_sheet, address)) = origin.rsplit_once('!') else {
        return true;
    };
    origin_sheet == worksheet.name
        && CellRef::parse(address).is_ok_and(|origin| origin == reference)
}

/// A removed/unknown name is a real #NAME?, while a known definition the
/// backend could not register must retain its cache like an unknown function.
/// Empty messages are explicit error literals, including error-valued names.
fn genuine_name_error(
    model: &Model<'_>,
    workbook: &Workbook,
    sheet: usize,
    reference: CellRef,
) -> bool {
    use ironcalc_base::{
        expressions::token::Error,
        types::{Cell, FormulaValue},
    };
    let Ok(worksheet) = model.workbook.worksheet(sheet as u32) else {
        return false;
    };
    let message = match worksheet.cell(reference.row as i32 + 1, reference.column as i32 + 1) {
        Some(Cell::CellFormula {
            v: FormulaValue::Error {
                ei: Error::NAME, m, ..
            },
            ..
        })
        | Some(Cell::ArrayFormula {
            v: FormulaValue::Error {
                ei: Error::NAME, m, ..
            },
            ..
        }) => m,
        _ => return false,
    };
    if message.is_empty() {
        return true;
    }
    let Some(name) = message
        .strip_prefix("Variable name \"")
        .and_then(|m| m.strip_suffix("\" not found."))
    else {
        return false;
    };
    !workbook.defined_names.iter().any(|n| {
        n.name.to_lowercase() == name.to_lowercase()
            && (n.local_sheet_index.is_none() || n.local_sheet_index == Some(sheet))
    })
}

/// `#NAME?` and `#ERROR!` are what the engine says for a function or syntax
/// it does not know — results Excel would not have produced from a file whose
/// cached value differs, so they must never overwrite one.
fn is_engine_artifact(value: &CellValue) -> bool {
    matches!(value, CellValue::Error(text) if text == "#NAME?" || text == "#ERROR!")
}

fn read_cell_value(model: &Model<'_>, sheet: u32, row: i32, column: i32) -> Result<CellValue> {
    // The engine's value API returns both strings and errors as String.
    // Inspect the stored type so literal error-looking text stays text.
    let value = model
        .get_cell_value_by_index(sheet, row, column)
        .map_err(CalcError::Engine)?;
    let error = model
        .get_cell_type(sheet, row, column)
        .map_err(CalcError::Engine)?
        == ironcalc_base::types::CellType::ErrorValue;
    Ok(to_cell_value(value, error))
}

fn to_cell_value(value: EngineValue, error: bool) -> CellValue {
    match value {
        EngineValue::None => CellValue::Empty,
        // Excel's sheet values and XLSX caches show zero for subnormals.
        // Keep the original engine value for formulas that depend on it.
        EngineValue::Number(number) => {
            CellValue::Number(if number.is_subnormal() { 0.0 } else { number })
        }
        EngineValue::Boolean(flag) => CellValue::Bool(flag),
        EngineValue::String(text) => {
            if error && is_excel_error(&text) {
                CellValue::Error(text)
            } else {
                CellValue::Text(text)
            }
        }
    }
}

fn is_excel_error(text: &str) -> bool {
    matches!(
        text,
        "#DIV/0!"
            | "#N/A"
            | "#NAME?"
            | "#NULL!"
            | "#NUM!"
            | "#REF!"
            | "#VALUE!"
            | "#ERROR!"
            | "#CALC!"
            | "#SPILL!"
            | "#CIRC!"
    )
}

/// Static structured references are projected to their current A1 ranges for
/// the backend. Saved formula text stays unchanged; @ keeps a relative row.
pub(crate) fn table_formula(
    workbook: &Workbook,
    sheet: usize,
    at: Option<CellRef>,
    formula: &str,
) -> String {
    let context = workbook
        .sheets
        .get(sheet)
        .and_then(|s| at.and_then(|at| s.table_at(at)));
    jade_xlsx_reader::rewrite_table_references(formula, |name, selector| {
        let name = name.or_else(|| context.map(|t| t.name.as_str()))?;
        let (source, table) = workbook.sheets.iter().find_map(|s| {
            s.tables
                .iter()
                .find(|t| {
                    t.name.to_lowercase() == name.to_lowercase()
                        || t.display_name.to_lowercase() == name.to_lowercase()
                })
                .map(|t| (s, t))
        })?;
        Some(jade_xlsx_reader::table_reference::to_a1(
            table,
            &source.name,
            selector,
            at,
        ))
    })
}

/// Today's date in `time_zone` (an IANA name; UTC when the engine does not
/// know it) as a 1900-system serial, as `TODAY()` there gives it.
pub fn today(time_zone: &str) -> Option<f64> {
    let mut model = ironcalc_base::Model::new_empty("today", "en", time_zone, "en")
        .or_else(|_| ironcalc_base::Model::new_empty("today", "en", "UTC", "en"))
        .ok()?;
    model.set_user_input(0, 1, 1, "=TODAY()".to_string()).ok()?;
    model.evaluate();
    match model.get_cell_value_by_index(0, 1, 1).ok()? {
        ironcalc_base::cell::CellValue::Number(serial) => Some(serial),
        _ => None,
    }
}
