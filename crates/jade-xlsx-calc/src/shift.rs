//! Evaluating after rows or columns were inserted or deleted in the model
//! kept from before: its cells move, and only the formulas that come to read
//! something else are parsed and evaluated.
use super::*;
use ironcalc_base::{Shift, Shifted};
use jade_xlsx_reader::{formula::StructureChange, Axis, Cell, Sheet};

/// Evaluates `workbook` in the model `session` kept of `was`, `change` being
/// all that sets the two apart. `None` when the kept model cannot answer —
/// the change moved a name or table, there are array formulas, or something
/// is not where the change would have put it — and is to be let go.
pub fn evaluate_shifted(
    session: &mut Session,
    was: &Workbook,
    workbook: &Workbook,
    change: &StructureChange,
    time_zone: &str,
    manual: &std::collections::BTreeMap<String, HashSet<u32>>,
) -> Result<Option<Reevaluated>> {
    use ironcalc_base::date_system::{with_date_system, DateSystem as EngineDateSystem};
    let waits = !session.values_put_back.is_empty() || !session.formulas_put_back.is_empty();
    if session.time_zone != time_zone || !session.settled || waits {
        return Ok(None);
    }
    let Some(sheet) = was.sheets.iter().position(|one| one.name == change.sheet) else {
        return Ok(None);
    };
    if !leaves_the_rest_alone(was, workbook) {
        return Ok(None);
    }
    let Some(projected) = moved_formulas(was, workbook, sheet, change) else {
        return Ok(None);
    };
    let (Ok(at), Ok(count)) = (i32::try_from(change.at), i32::try_from(change.count)) else {
        return Ok(None);
    };
    let shift = Shift {
        sheet: sheet as u32,
        rows: change.axis == Axis::Rows,
        at: at + 1,
        count,
        inserted: change.inserted,
    };
    session.reads = None;
    let Some(shifted) = session.model.shift_cells(&shift) else {
        return Ok(None);
    };
    // A value the engine holds as a formula, such as an error it does not
    // know, is not told apart here.
    if session.model.formula_count() != projected.len() {
        return Ok(None);
    }
    for (index, sheet) in workbook.sheets.iter().enumerate() {
        let merges = sheet.merges.iter();
        session.model.workbook.worksheets[index].merge_cells =
            merges.filter_map(|range| engine_range(*range)).collect();
    }
    session.projected = projected;

    let instant = ironcalc_base::get_milliseconds_since_epoch();
    let system = match workbook.date_system {
        DateSystem::Nineteen00 => EngineDateSystem::Excel1900,
        DateSystem::Nineteen04 => EngineDateSystem::Excel1904,
    };
    if !with_date_system(system, || respell(&mut session.model, workbook, &shifted)) {
        return Ok(None);
    }
    set_source_formulas(&mut session.model, workbook, &session.projected);
    debug_assert!(
        parsed_as_afresh(session, workbook),
        "the moved formulas read as those of a model built afresh"
    );

    let same_time = quarter_of(instant) == session.quarter;
    session.quarter = quarter_of(instant);
    // Nothing reads otherwise when the change parts no range: no formula has
    // to be evaluated then, nor what they read be gone through.
    let answered = same_time
        && !shifted.unconditional
        && shifted.evaluate.is_empty()
        && !session.model.met_circular_reference();
    if !answered && same_time {
        session.reads = session.model.formula_reads();
    }
    with_workbook_scopes(workbook, manual, instant, || {
        with_date_system(system, || {
            let affected = session.reads.as_ref().and_then(|reads| {
                let model = &mut session.model;
                model.evaluate_affected(reads, &[], &shifted.evaluate)
            });
            if !answered && affected.is_none() {
                session.model.evaluate();
            }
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

/// Whether what formulas read besides cells is the same, and none of it is
/// held by where it is in a sheet.
fn leaves_the_rest_alone(was: &Workbook, is: &Workbook) -> bool {
    let settings = |book: &Workbook| (book.date_system, book.calculation_mode, book.full_precision);
    settings(was) == settings(is)
        && is.full_precision
        && !is.iteration.enabled
        && was.iteration == is.iteration
        && was.compatibility_version == is.compatibility_version
        && same_names(was, is)
        && was.pivots.is_empty()
        && is.pivots.is_empty()
        && was.sheets.len() == is.sheets.len()
        && was.sheets.iter().zip(&is.sheets).all(|(was, is)| {
            let plain =
                |sheet: &Sheet| sheet.array_formulas.is_empty() && sheet.data_tables.is_empty();
            was.name == is.name && was.tables == is.tables && plain(was) && plain(is)
        })
}

/// Whether the names are the same, but for print areas, filters and the like
/// that no formula uses.
fn same_names(was: &Workbook, is: &Workbook) -> bool {
    if was.defined_names == is.defined_names {
        return true;
    }
    let kept_by_excel = |name: &str| name.starts_with("_xlnm.");
    let mut pairs = was.defined_names.iter().zip(&is.defined_names);
    let others_same = was.defined_names.len() == is.defined_names.len()
        && pairs.all(|(was, is)| was == is || was.name == is.name && kept_by_excel(&is.name));
    let uses = |formula: &str| {
        ["_xlnm", "print_", "_filterdatabase", "criteria", "extract"]
            .iter()
            .any(|name| mentions(formula, name))
    };
    let cells = is.sheets.iter().flat_map(|sheet| &sheet.rows);
    let mut formulas = cells
        .flat_map(|row| &row.cells)
        .filter_map(|cell| cell.formula.as_deref())
        .chain(is.defined_names.iter().map(|name| name.formula.as_str()));
    others_same && !formulas.any(uses)
}

/// The formula cells of `is`, in the order they are projected; `None` unless
/// it holds the cells of `was` where `change` puts them, and no others.
fn moved_formulas(
    was: &Workbook,
    is: &Workbook,
    sheet: usize,
    change: &StructureChange,
) -> Option<Vec<(usize, CellRef)>> {
    let holds = |cell: &&Cell| !cell.value.is_empty() || cell.formula.is_some();
    let mut formulas = Vec::new();
    for (index, (was, is)) in was.sheets.iter().zip(&is.sheets).enumerate() {
        let place = |at: CellRef| {
            if index != sheet {
                return Some(at);
            }
            Some(match change.axis {
                Axis::Rows => CellRef::new(at.column, change.map_index(at.row)?),
                Axis::Columns => CellRef::new(change.map_index(at.column)?, at.row),
            })
        };
        let cells = was.rows.iter().flat_map(|row| &row.cells).filter(holds);
        let mut before = cells.filter_map(|cell| Some((place(cell.reference)?, cell)));
        for cell in is.rows.iter().flat_map(|row| &row.cells).filter(holds) {
            let (at, held) = before.next()?;
            let same = match (&held.formula, &cell.formula) {
                (Some(_), Some(_)) => {
                    formulas.push((index, at));
                    true
                }
                (None, None) => held.value == cell.value,
                _ => false,
            };
            if at != cell.reference || !same {
                return None;
            }
        }
        if before.next().is_some() {
            return None;
        }
    }
    Some(formulas)
}

/// Whether `name` is in the formula, in whatever case.
fn mentions(formula: &str, name: &str) -> bool {
    let mut parts = formula.as_bytes().windows(name.len());
    parts.any(|part| part.eq_ignore_ascii_case(name.as_bytes()))
}

/// Sets the formulas that read otherwise now from their new text; `false`
/// when one cannot be.
fn respell(model: &mut Model<'_>, workbook: &Workbook, shifted: &Shifted) -> bool {
    let mut set: Vec<i32> = Vec::with_capacity(shifted.respelled.len());
    for (cell, same_as) in &shifted.respelled {
        let formula = if let Some(first) = same_as {
            let formula = set[*first];
            if model.share_formula(*cell, formula).is_err() {
                return false;
            }
            formula
        } else {
            let sheet = cell.sheet as usize;
            let at = CellRef::new(cell.column as u32 - 1, cell.row as u32 - 1);
            let held = workbook.sheets[sheet].cell_at(at);
            let Some(formula) = held.and_then(|cell| cell.formula.as_deref()) else {
                return false;
            };
            let Ok(formula) =
                model.respell_formula(*cell, engine_formula(workbook, sheet, at, formula))
            else {
                return false;
            };
            formula
        };
        set.push(formula);
    }
    true
}

/// Gives the model the texts of the formulas, where something asks for them.
fn set_source_formulas(model: &mut Model<'_>, workbook: &Workbook, formulas: &[(usize, CellRef)]) {
    let asks = |formula: &str| mentions(formula, "isformula") || mentions(formula, "formulatext");
    let text = |(sheet, at): &(usize, CellRef)| {
        let cell = workbook.sheets[*sheet].cell_at(*at)?;
        cell.formula.as_deref()
    };
    let mut names = workbook.defined_names.iter();
    if !names.any(|name| asks(&name.formula)) && !formulas.iter().filter_map(text).any(asks) {
        return;
    }
    for cell in formulas {
        let (sheet, at) = *cell;
        let source = text(cell).map(|formula| source_formula_text(workbook, sheet, at, formula));
        model.set_source_formula(
            sheet as u32,
            at.row as i32 + 1,
            at.column as i32 + 1,
            source,
        );
    }
}

/// Whether every formula parsed to what it does in a model of its own.
fn parsed_as_afresh(session: &Session, workbook: &Workbook) -> bool {
    let Ok((fresh, projected, _)) = project(workbook, &HashMap::new(), "UTC", false) else {
        return false;
    };
    let text = |model: &Model<'_>, (sheet, at): &(usize, CellRef)| {
        let cell = CellReferenceIndex {
            sheet: *sheet as u32,
            row: at.row as i32 + 1,
            column: at.column as i32 + 1,
        };
        model.shared_formula_text(cell).map(str::to_string)
    };
    projected == session.projected
        && projected
            .iter()
            .all(|cell| text(&fresh, cell) == text(&session.model, cell))
}
