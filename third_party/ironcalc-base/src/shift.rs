//! Moving the cells of a model past inserted or deleted rows and columns.
//!
//! The host has rewritten its formulas already; what is found here is which
//! of them read as something else now, and which could answer otherwise. The
//! rest keep both their parsed form and their value.
use crate::{
    affected::{Corner, Read, NAME_DEPTH},
    constants::{LAST_COLUMN, LAST_ROW},
    dependencies::ReadArea,
    expressions::{parser::Node, types::CellReferenceIndex},
    functions::Function,
    model::{CellState, Model, ParsedDefinedName},
    types::{Cell, SheetData, SheetRow},
};
use std::collections::HashMap;

/// Rows or columns inserted in a sheet, or deleted from it.
#[derive(Debug, Clone, Copy)]
pub struct Shift {
    pub sheet: u32,
    /// Rows, or else columns.
    pub rows: bool,
    /// The first one inserted or deleted.
    pub at: i32,
    pub count: i32,
    /// Inserted, or else deleted.
    pub inserted: bool,
}

/// What [`Model::shift_cells`] leaves to do, all by the new positions.
#[derive(Debug, Default)]
pub struct Shifted {
    /// The formulas to be set again from their new text, by
    /// [`Model::respell_formula`]. With a number, the one at that place of
    /// this list has the same parsed form.
    pub respelled: Vec<(CellReferenceIndex, Option<usize>)>,
    /// The formulas whose value may be another now, besides those reading
    /// them.
    pub evaluate: Vec<CellReferenceIndex>,
    /// Whether there are formulas that are evaluated every time.
    pub unconditional: bool,
}

impl Shift {
    fn limit(&self) -> i32 {
        if self.rows {
            LAST_ROW
        } else {
            LAST_COLUMN
        }
    }

    /// Where a row or column of the sheet goes: `None` when deleted or pushed
    /// off the sheet.
    fn place(&self, index: i32) -> Option<i32> {
        if index < self.at {
            Some(index)
        } else if self.inserted {
            index
                .checked_add(self.count)
                .filter(|index| *index <= self.limit())
        } else if index < self.at.checked_add(self.count)? {
            None
        } else {
            Some(index - self.count)
        }
    }

    fn cell(&self, at: CellReferenceIndex) -> Option<CellReferenceIndex> {
        if at.sheet != self.sheet {
            return Some(at);
        }
        let (row, column) = if self.rows {
            (self.place(at.row)?, at.column)
        } else {
            (at.row, self.place(at.column)?)
        };
        Some(CellReferenceIndex {
            sheet: at.sheet,
            row,
            column,
        })
    }

    fn span(&self, area: &ReadArea) -> (i32, i32) {
        if self.rows {
            (area.first_row, area.last_row)
        } else {
            (area.first_column, area.last_column)
        }
    }

    /// How far all of `area` moves; `None` when some of it is deleted,
    /// parted or pushed off the sheet.
    fn moves(&self, area: &ReadArea) -> Option<i32> {
        if area.sheet != self.sheet {
            return Some(0);
        }
        let (first, last) = self.span(area);
        let by = self.place(first)? - first;
        (self.place(last)? - last == by && (last < self.at || first >= self.at)).then_some(by)
    }

    /// The reference from `cell` to the corner, as it is stored once the
    /// corner and the cell have moved.
    fn corner(&self, corner: Corner, cell: CellReferenceIndex) -> Option<(i32, i32)> {
        let (row, column) = corner.at(cell);
        let target = self.cell(CellReferenceIndex {
            sheet: self.sheet,
            row,
            column,
        })?;
        let cell = self.cell(cell)?;
        let from = |(_, absolute): (i32, bool), base: i32| if absolute { 0 } else { base };
        Some((
            target.row - from(corner.row, cell.row),
            target.column - from(corner.column, cell.column),
        ))
    }
}

/// What a shared formula reads, for every cell that holds it.
struct Reading {
    reads: Vec<Read>,
    /// Whether its value may depend on where it or what it reads is.
    placed: bool,
}

impl Model<'_> {
    /// Moves every cell of the sheet past the rows or columns inserted or
    /// deleted, with the values they hold. The formulas in the answer have to
    /// be set before the model is evaluated, and their source texts too: the
    /// model holds none after this.
    ///
    /// `None` when it cannot be done here, and the model is of no more use:
    /// it has array formulas or conditional formats, or cells would be pushed
    /// off the sheet. Defined names, tables and pivots must be such as the
    /// change leaves alone.
    pub fn shift_cells(&mut self, shift: &Shift) -> Option<Shifted> {
        let mut shifted = Shifted::default();
        for sheet in 0..self.workbook.worksheets.len() {
            if !self.shift_formulas(sheet, shift, &mut shifted)? {
                return None;
            }
        }
        let sheet = self.workbook.worksheets.get_mut(shift.sheet as usize)?;
        let data = std::mem::take(&mut sheet.sheet_data);
        if shift.rows {
            let mut moved = SheetData::with_capacity_and_hasher(data.len(), Default::default());
            for (row, cells) in data {
                match shift.place(row) {
                    Some(row) => {
                        moved.insert(row, cells);
                    }
                    None if shift.inserted && !cells.is_empty() => return None,
                    None => {}
                }
            }
            sheet.sheet_data = moved;
        } else {
            sheet.sheet_data = data;
            for cells in sheet.sheet_data.values_mut() {
                if cells.keys().all(|column| *column < shift.at) {
                    continue;
                }
                let mut moved = SheetRow::with_capacity_and_hasher(cells.len(), Default::default());
                for (column, cell) in std::mem::take(cells) {
                    match shift.place(column) {
                        Some(column) => {
                            moved.insert(column, cell);
                        }
                        None if shift.inserted => return None,
                        None => {}
                    }
                }
                *cells = moved;
            }
        }
        let states = std::mem::take(&mut self.cells);
        self.cells = states
            .into_iter()
            .filter_map(|((sheet, row, column), state)| {
                let cell = shift.cell(CellReferenceIndex { sheet, row, column })?;
                Some(((cell.sheet, cell.row, cell.column), state))
            })
            .collect();
        self.support.clear();
        self.evaluated_arrays.clear();
        self.source_formulas.clear();
        self.source_formula_areas.clear();
        self.source_formula_exclusions.clear();
        Some(shifted)
    }

    /// Looks through the formulas of a sheet; `Some(false)` when there is
    /// something in it that cannot be moved.
    fn shift_formulas(&self, sheet: usize, shift: &Shift, shifted: &mut Shifted) -> Option<bool> {
        let worksheet = &self.workbook.worksheets[sheet];
        if !worksheet.conditional_formatting.is_empty() {
            return Some(false);
        }
        let mut readings: HashMap<i32, Option<Reading>> = HashMap::new();
        // By the formula and the references it comes to hold: the first cell
        // to be set to that.
        let mut same: HashMap<(i32, Vec<(i32, i32)>), usize> = HashMap::new();
        for (&row, columns) in &worksheet.sheet_data {
            for (&column, cell) in columns {
                if matches!(cell, Cell::ArrayFormula { .. } | Cell::SpillCell { .. }) {
                    return Some(false);
                }
                let Some(formula) = cell.get_formula() else {
                    continue;
                };
                let was = CellReferenceIndex {
                    sheet: sheet as u32,
                    row,
                    column,
                };
                let Some(is) = shift.cell(was) else {
                    continue;
                };
                let reading = readings.entry(formula).or_insert_with(|| {
                    let (node, _) = self.parsed_formulas[sheet].get(formula as usize)?;
                    let mut reads = Vec::new();
                    self.collect_reads(node, NAME_DEPTH, &mut reads)
                        .then(|| Reading {
                            reads,
                            placed: self.depends_on_place(node),
                        })
                });
                let Some(reading) = reading else {
                    // Evaluated every time, by what it reads or for lack of
                    // knowing.
                    shifted.unconditional = true;
                    shifted.respelled.push((is, None));
                    continue;
                };
                let by = (is.row - was.row) + (is.column - was.column);
                let moves_along = |read: &Read| {
                    let area = read.area(was);
                    let single =
                        (area.first_row, area.first_column) == (area.last_row, area.last_column);
                    // A range is met by the row or column of the cell in it.
                    shift
                        .moves(&area)
                        .is_some_and(|moved| single || moved == by)
                };
                if reading.placed || !reading.reads.iter().all(moves_along) {
                    shifted.evaluate.push(is);
                }
                match new_references(&reading.reads, shift, was) {
                    // How whole columns are written is not in what they parse
                    // to, so one of those formulas is always looked at.
                    Some((references, false)) if references.iter().all(|(was, is)| was == is) => {}
                    Some((references, _)) => {
                        let next = shifted.respelled.len();
                        let key = (formula, references.into_iter().map(|(_, is)| is).collect());
                        let first = *same.entry(key).or_insert(next);
                        let first = (first != next).then_some(first);
                        shifted.respelled.push((is, first));
                    }
                    None => shifted.respelled.push((is, None)),
                }
            }
        }
        Some(true)
    }

    /// Whether a formula of the functions [`Self::collect_reads`] knows can
    /// answer otherwise when it and all it reads move by the same distance.
    fn depends_on_place(&self, node: &Node) -> bool {
        match node {
            Node::FunctionKind { kind, args } => {
                matches!(kind, Function::Row | Function::Column)
                    || args.iter().any(|arg| self.depends_on_place(arg))
            }
            Node::ReferenceUnion(nodes) => nodes.iter().any(|node| self.depends_on_place(node)),
            Node::OpConcatenateKind { left, right }
            | Node::OpSumKind { left, right, .. }
            | Node::OpProductKind { left, right, .. }
            | Node::OpPowerKind { left, right }
            | Node::CompareKind { left, right, .. } => {
                self.depends_on_place(left) || self.depends_on_place(right)
            }
            Node::UnaryKind { right, .. } => self.depends_on_place(right),
            Node::ImplicitIntersection { child, .. } => self.depends_on_place(child),
            Node::DefinedNameKind((name, scope, _), _) => !matches!(
                self.get_parsed_defined_name(name, *scope),
                Ok(Some(
                    ParsedDefinedName::CellReference(_) | ParsedDefinedName::RangeReference(_)
                ))
            ),
            _ => false,
        }
    }

    /// Sets the formula of a cell that has one to `formula`, keeping the
    /// value it holds. Answers with what [`Self::share_formula`] takes.
    pub fn respell_formula(
        &mut self,
        cell: CellReferenceIndex,
        formula: String,
    ) -> Result<i32, String> {
        let CellReferenceIndex { sheet, row, column } = cell;
        let held = |model: &Self| {
            let cell = model.workbook.worksheet(sheet).ok()?.cell(row, column)?;
            match cell {
                Cell::CellFormula { f, v, .. } => Some((*f, v.clone())),
                _ => None,
            }
        };
        let (_, value) = held(self).ok_or("No plain formula in the cell")?;
        self.update_cell_with_intersected_formula_shared(sheet, row, column, formula)?;
        let (index, _) = held(self).ok_or("Not a plain formula")?;
        self.hold(cell, index, Some(value))?;
        Ok(index)
    }

    /// Gives a cell that has a formula the one
    /// [`Self::respell_formula`] answered with for another of its sheet.
    pub fn share_formula(&mut self, cell: CellReferenceIndex, formula: i32) -> Result<(), String> {
        self.hold(cell, formula, None)
    }

    fn hold(
        &mut self,
        cell: CellReferenceIndex,
        formula: i32,
        value: Option<crate::types::FormulaValue>,
    ) -> Result<(), String> {
        let sheet = self.workbook.worksheet_mut(cell.sheet)?;
        let held = sheet
            .sheet_data
            .get_mut(&cell.row)
            .and_then(|row| row.get_mut(&cell.column));
        let Some(Cell::CellFormula { f, v, .. }) = held else {
            return Err("No plain formula in the cell".to_string());
        };
        *f = formula;
        if let Some(value) = value {
            *v = value;
        }
        self.cells
            .insert((cell.sheet, cell.row, cell.column), CellState::Evaluated);
        Ok(())
    }

    /// Whether the last evaluation met a circular reference.
    pub fn met_circular_reference(&self) -> bool {
        self.circular
    }

    /// The parsed form of the formula in a cell, as text.
    pub fn shared_formula_text(&self, cell: CellReferenceIndex) -> Option<&str> {
        let sheet = self.workbook.worksheet(cell.sheet).ok()?;
        let formula = sheet.cell(cell.row, cell.column)?.get_formula()?;
        sheet
            .shared_formulas
            .get(formula as usize)
            .map(String::as_str)
    }

    /// How many cells hold a formula.
    pub fn formula_count(&self) -> usize {
        let sheets = self.workbook.worksheets.iter();
        let cells = sheets.flat_map(|sheet| sheet.sheet_data.values().flat_map(|row| row.values()));
        cells.filter(|cell| cell.get_formula().is_some()).count()
    }
}

/// Each corner of the references written in a formula as it is stored and as
/// it is to be, and whether whole rows or columns are among them; `None` when
/// a corner goes.
#[allow(clippy::type_complexity)]
fn new_references(
    reads: &[Read],
    shift: &Shift,
    cell: CellReferenceIndex,
) -> Option<(Vec<((i32, i32), (i32, i32))>, bool)> {
    let mut references = Vec::with_capacity(reads.len() * 2);
    let mut any_whole = false;
    for read in reads {
        let Read::Area(reference) = read else {
            continue;
        };
        let area = read.area(cell);
        let whole = shift.span(&area) == (1, shift.limit());
        any_whole |= whole;
        for corner in [reference.first, reference.last] {
            let was = (corner.row.0, corner.column.0);
            let is = if whole {
                // Whole columns stay whole, and whole rows; the other way
                // they go with the cell.
                let moved = shift.cell(cell)?;
                let from = |absolute: bool, by: i32| if absolute { 0 } else { by };
                (
                    was.0 - from(corner.row.1, moved.row - cell.row),
                    was.1 - from(corner.column.1, moved.column - cell.column),
                )
            } else if area.sheet == shift.sheet {
                shift.corner(corner, cell)?
            } else {
                let moved = shift.cell(cell)?;
                let (row, column) = corner.at(cell);
                (
                    row - if corner.row.1 { 0 } else { moved.row },
                    column - if corner.column.1 { 0 } else { moved.column },
                )
            };
            references.push((was, is));
        }
    }
    Some((references, any_whole))
}
