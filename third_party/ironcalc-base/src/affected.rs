//! Evaluating only the formulas an edit of plain values reaches.
//!
//! What a formula reads is taken from its text, not from an evaluation: every
//! reference in it counts, whether or not the branch holding it was taken, so
//! the answer holds for any values. That works for the functions that read
//! nothing but their arguments ([`reads_only_its_arguments`]). A formula with
//! anything else in it — `INDIRECT`, `TODAY`, a lambda, a function that asks
//! for formats or hidden rows — is evaluated every time.
use crate::{
    dependencies::ReadArea,
    expressions::{parser::Node, types::CellReferenceIndex},
    functions::Function,
    model::{CellState, Model, ParsedDefinedName},
    types::{BuildIndexHasher, Cell},
};
use std::collections::HashMap;

/// Rows of a sheet that share one list of the ranges crossing them.
const BLOCK: i32 = 64;
/// A range over more blocks than this is looked through for every cell.
const BLOCKS_PER_RANGE: i32 = 4;
/// Defined names followed through the names they are made of.
pub(crate) const NAME_DEPTH: usize = 8;

/// A corner of a reference, relative to the formula's cell unless absolute.
#[derive(Clone, Copy)]
pub(crate) struct Corner {
    pub(crate) row: (i32, bool),
    pub(crate) column: (i32, bool),
}

impl Corner {
    pub(crate) fn at(self, cell: CellReferenceIndex) -> (i32, i32) {
        let resolve = |(value, absolute): (i32, bool), base: i32| {
            if absolute {
                value
            } else {
                value.saturating_add(base)
            }
        };
        (
            resolve(self.row, cell.row),
            resolve(self.column, cell.column),
        )
    }
}

#[derive(Clone, Copy)]
pub(crate) struct Reference {
    sheet: u32,
    pub(crate) first: Corner,
    pub(crate) last: Corner,
}

impl Reference {
    fn of(node: &Node) -> Option<Self> {
        match node {
            Node::ReferenceKind {
                sheet_index,
                absolute_row,
                absolute_column,
                row,
                column,
                ..
            } => {
                let corner = Corner {
                    row: (*row, *absolute_row),
                    column: (*column, *absolute_column),
                };
                Some(Self {
                    sheet: *sheet_index,
                    first: corner,
                    last: corner,
                })
            }
            Node::RangeKind {
                sheet_index,
                absolute_row1,
                absolute_column1,
                row1,
                column1,
                absolute_row2,
                absolute_column2,
                row2,
                column2,
                ..
            } => Some(Self {
                sheet: *sheet_index,
                first: Corner {
                    row: (*row1, *absolute_row1),
                    column: (*column1, *absolute_column1),
                },
                last: Corner {
                    row: (*row2, *absolute_row2),
                    column: (*column2, *absolute_column2),
                },
            }),
            _ => None,
        }
    }

    fn area(self, cell: CellReferenceIndex) -> ReadArea {
        let (first, last) = (self.first.at(cell), self.last.at(cell));
        ReadArea {
            sheet: self.sheet,
            first_row: first.0.min(last.0),
            first_column: first.1.min(last.1),
            last_row: first.0.max(last.0),
            last_column: first.1.max(last.1),
        }
    }
}

#[derive(Clone, Copy)]
pub(crate) enum Read {
    Area(Reference),
    /// The value range of `SUMIF` and `AVERAGEIF`: from its first cell, as
    /// large as the criteria range.
    SizedAs(Reference, Reference),
    Fixed(ReadArea),
}

impl Read {
    pub(crate) fn area(self, cell: CellReferenceIndex) -> ReadArea {
        match self {
            Read::Area(reference) => reference.area(cell),
            Read::Fixed(area) => area,
            Read::SizedAs(values, criteria) => {
                let (values, criteria) = (values.area(cell), criteria.area(cell));
                ReadArea {
                    last_row: values
                        .last_row
                        .max(values.first_row + criteria.last_row - criteria.first_row),
                    last_column: values
                        .last_column
                        .max(values.first_column + criteria.last_column - criteria.first_column),
                    ..values
                }
            }
        }
    }
}

/// Whether the function's result depends on the values of its arguments
/// alone, reading no cell outside the references written there. `SUMIF` and
/// `AVERAGEIF` read past theirs and are looked at on their own.
///
/// Left out although common: `LOOKUP` and `OFFSET` reach past the written
/// range, `SUBTOTAL` and `AGGREGATE` ask which rows are hidden, `TEXTJOIN`
/// counts the empty cells of a whole column up to the last used row.
fn reads_only_its_arguments(function: &Function) -> bool {
    use Function::*;
    matches!(
        function,
        And | False
            | If
            | Iferror
            | Ifna
            | Ifs
            | Not
            | Or
            | Switch
            | True
            | Xor
            | Abs
            | Acos
            | Asin
            | Atan
            | Atan2
            | Choose
            | Column
            | Columns
            | Cos
            | Log
            | Log10
            | Ln
            | Max
            | Min
            | Pi
            | Power
            | Product
            | Round
            | Rounddown
            | Roundup
            | Sin
            | Sqrt
            | Sum
            | Sumif
            | Sumifs
            | Tan
            | Exp
            | Fact
            | Sign
            | Radians
            | Degrees
            | Int
            | Even
            | Odd
            | Ceiling
            | CeilingMath
            | Floor
            | FloorMath
            | Mod
            | Quotient
            | Mround
            | Trunc
            | Sumsq
            | Sumproduct
            | Isblank
            | Iserr
            | Iserror
            | Iseven
            | Islogical
            | Isna
            | Isnontext
            | Isnumber
            | Isodd
            | Istext
            | Na
            | N
            | Hlookup
            | Index
            | Match
            | Row
            | Rows
            | Vlookup
            | Xlookup
            | Xmatch
            | Concat
            | Concatenate
            | Exact
            | Find
            | Left
            | Len
            | Lower
            | Mid
            | Rept
            | Right
            | Search
            | Substitute
            | T
            | Text
            | Trim
            | Char
            | Clean
            | Code
            | Asc
            | Fixed
            | Proper
            | Replace
            | Upper
            | Value
            | Average
            | Averagea
            | Averageif
            | Averageifs
            | Count
            | Counta
            | Countblank
            | Countif
            | Countifs
            | Maxifs
            | Minifs
            | Large
            | Median
            | RankEq
            | RankCompat
            | Small
            | Stdev
            | StDevP
            | StDevS
            | VarP
            | VarS
            | Date
            | Day
            | Edate
            | Eomonth
            | Month
            | Time
            | Hour
            | Minute
            | Second
            | Year
            | Days
            | Weekday
            | Weeknum
            | Fv
            | Ipmt
            | Nper
            | Npv
            | Pmt
            | Ppmt
            | Pv
    )
}

/// What the formulas of a model read, for [`Model::evaluate_affected`]. Made
/// from the formulas as they are: any change of one needs another.
pub struct FormulaReads {
    /// In evaluation order.
    formulas: Vec<CellReferenceIndex>,
    /// The formulas evaluated every time.
    always: Vec<u32>,
    cells: HashMap<(u32, i32, i32), Vec<u32>, BuildIndexHasher>,
    blocks: HashMap<(u32, i32), Vec<(ReadArea, u32)>, BuildIndexHasher>,
    tall: Vec<(ReadArea, u32)>,
}

impl FormulaReads {
    /// Whether some formula has to be evaluated whatever changed.
    pub fn has_unconditional(&self) -> bool {
        !self.always.is_empty()
    }

    fn insert(&mut self, area: ReadArea, formula: u32) {
        if (area.first_row, area.first_column) == (area.last_row, area.last_column) {
            self.cells
                .entry((area.sheet, area.first_row, area.first_column))
                .or_default()
                .push(formula);
            return;
        }
        let blocks = area.first_row.div_euclid(BLOCK)..=area.last_row.div_euclid(BLOCK);
        if blocks.end() - blocks.start() >= BLOCKS_PER_RANGE {
            self.tall.push((area, formula));
            return;
        }
        for block in blocks {
            self.blocks
                .entry((area.sheet, block))
                .or_default()
                .push((area, formula));
        }
    }

    /// The formulas to evaluate again after the values of `changed` changed
    /// and for `formulas` to be answered again,
    /// in evaluation order; `None` when finding them or evaluating them comes
    /// near the work of evaluating everything.
    fn affected(
        &self,
        changed: &[CellReferenceIndex],
        formulas: &[CellReferenceIndex],
    ) -> Option<Vec<u32>> {
        let limit = self.formulas.len() / 2;
        let mut budget = self.formulas.len() * 4 + 1000;
        let mut reached = vec![false; self.formulas.len()];
        let mut found: Vec<u32> = Vec::new();
        let place = |cell: &CellReferenceIndex| (cell.sheet, cell.row, cell.column);
        let asked = formulas.iter().filter_map(|cell| {
            let found = self.formulas.binary_search_by_key(&place(cell), place);
            found.ok().map(|formula| formula as u32)
        });
        for formula in self.always.iter().copied().chain(asked) {
            if !std::mem::replace(&mut reached[formula as usize], true) {
                found.push(formula);
            }
        }
        let mut next = 0;
        let mut seeds = changed.iter().copied();
        loop {
            let cell = match seeds.next() {
                Some(cell) => cell,
                None => match found.get(next) {
                    Some(&formula) => {
                        next += 1;
                        self.formulas[formula as usize]
                    }
                    None => break,
                },
            };
            if found.len() > limit {
                return None;
            }
            let readers = self
                .cells
                .get(&(cell.sheet, cell.row, cell.column))
                .map_or(&[][..], Vec::as_slice);
            let block = self
                .blocks
                .get(&(cell.sheet, cell.row.div_euclid(BLOCK)))
                .map_or(&[][..], Vec::as_slice);
            budget = budget.checked_sub(readers.len() + block.len() + self.tall.len())?;
            let ranges = block.iter().chain(&self.tall);
            let crossing = ranges
                .filter(|(area, _)| {
                    area.sheet == cell.sheet
                        && (area.first_row..=area.last_row).contains(&cell.row)
                        && (area.first_column..=area.last_column).contains(&cell.column)
                })
                .map(|(_, formula)| formula);
            for &formula in readers.iter().chain(crossing) {
                if !std::mem::replace(&mut reached[formula as usize], true) {
                    found.push(formula);
                }
            }
        }
        found.sort_unstable();
        Some(found)
    }
}

impl Model<'_> {
    /// What each formula reads, for [`Self::evaluate_affected`]. `None` when
    /// the last evaluation met a circular reference, or the model has array
    /// formulas, iterative calculation, precision as displayed or conditional
    /// formats: there a value can depend on more than what its formula reads.
    pub fn formula_reads(&self) -> Option<FormulaReads> {
        if self.circular
            || self.calculation.iteration.is_some()
            || self.calculation.displayed.is_some()
            || self.read_trace.is_some()
        {
            return None;
        }
        let mut reads = FormulaReads {
            formulas: Vec::new(),
            always: Vec::new(),
            cells: HashMap::default(),
            blocks: HashMap::default(),
            tall: Vec::new(),
        };
        for (sheet, worksheet) in self.workbook.worksheets.iter().enumerate() {
            if !worksheet.conditional_formatting.is_empty() {
                return None;
            }
            let mut shared: HashMap<i32, Option<Vec<Read>>> = HashMap::new();
            let mut formulas = Vec::new();
            for (&row, columns) in &worksheet.sheet_data {
                for (&column, cell) in columns {
                    match cell {
                        Cell::ArrayFormula { .. } | Cell::SpillCell { .. } => return None,
                        _ => {}
                    }
                    if let Some(formula) = cell.get_formula() {
                        formulas.push((row, column, formula));
                    }
                }
            }
            formulas.sort_unstable();
            for (row, column, formula) in formulas {
                let cell = CellReferenceIndex {
                    sheet: sheet as u32,
                    row,
                    column,
                };
                let id = reads.formulas.len() as u32;
                reads.formulas.push(cell);
                let read = shared.entry(formula).or_insert_with(|| {
                    let (node, _) = self.parsed_formulas[sheet].get(formula as usize)?;
                    let mut read = Vec::new();
                    self.collect_reads(node, NAME_DEPTH, &mut read)
                        .then_some(read)
                });
                match read {
                    Some(read) => {
                        for read in read {
                            reads.insert(read.area(cell), id);
                        }
                    }
                    None => reads.always.push(id),
                }
            }
        }
        Some(reads)
    }

    /// Adds every reference in `node` to `reads`; `false` when it may read
    /// anything else.
    pub(crate) fn collect_reads(&self, node: &Node, names: usize, reads: &mut Vec<Read>) -> bool {
        match node {
            Node::BooleanKind(_)
            | Node::NumberKind(_)
            | Node::StringKind(_)
            | Node::ErrorKind(_)
            | Node::EmptyArgKind
            | Node::ArrayKind(_)
            | Node::WrongReferenceKind { .. }
            | Node::WrongRangeKind { .. } => true,
            Node::ReferenceKind { .. } | Node::RangeKind { .. } => {
                reads.extend(Reference::of(node).map(Read::Area));
                true
            }
            Node::ReferenceUnion(areas) => areas
                .iter()
                .all(|area| self.collect_reads(area, names, reads)),
            Node::OpConcatenateKind { left, right }
            | Node::OpSumKind { left, right, .. }
            | Node::OpProductKind { left, right, .. }
            | Node::OpPowerKind { left, right }
            | Node::CompareKind { left, right, .. } => {
                self.collect_reads(left, names, reads) && self.collect_reads(right, names, reads)
            }
            Node::UnaryKind { right, .. } => self.collect_reads(right, names, reads),
            Node::ImplicitIntersection { child, .. } => self.collect_reads(child, names, reads),
            Node::FunctionKind { kind, args } => {
                if !reads_only_its_arguments(kind) {
                    return false;
                }
                if let (Function::Sumif | Function::Averageif, Some(values)) = (kind, args.get(2)) {
                    let (Some(values), Some(criteria)) =
                        (Reference::of(values), Reference::of(&args[0]))
                    else {
                        return false;
                    };
                    reads.push(Read::SizedAs(values, criteria));
                }
                args.iter().all(|arg| self.collect_reads(arg, names, reads))
            }
            Node::DefinedNameKind((name, scope, _), _) if names > 0 => {
                match self.get_parsed_defined_name(name, *scope) {
                    Ok(Some(ParsedDefinedName::CellReference(cell))) => {
                        reads.push(Read::Fixed(ReadArea {
                            sheet: cell.sheet,
                            first_row: cell.row,
                            first_column: cell.column,
                            last_row: cell.row,
                            last_column: cell.column,
                        }));
                        true
                    }
                    Ok(Some(ParsedDefinedName::RangeReference(range)))
                        if range.left.sheet == range.right.sheet =>
                    {
                        reads.push(Read::Fixed(ReadArea {
                            sheet: range.left.sheet,
                            first_row: range.left.row.min(range.right.row),
                            first_column: range.left.column.min(range.right.column),
                            last_row: range.left.row.max(range.right.row),
                            last_column: range.left.column.max(range.right.column),
                        }));
                        true
                    }
                    Ok(Some(ParsedDefinedName::FormulaDefinition(node))) => {
                        self.collect_reads(&node, names - 1, reads)
                    }
                    _ => false,
                }
            }
            _ => false,
        }
    }

    /// Evaluates the formulas that the plain values set in `changed` since the
    /// last evaluation reach, and returns them in evaluation order. `reads`
    /// must describe the formulas as they are, and only the values of cells
    /// without one may have changed.
    ///
    /// `formulas` are evaluated whatever they read.
    ///
    /// `None` when it gives up — most formulas are reached, or a circular
    /// reference was met, where the values depend on where the evaluation
    /// starts — and [`Self::evaluate`] has to follow.
    pub fn evaluate_affected(
        &mut self,
        reads: &FormulaReads,
        changed: &[CellReferenceIndex],
        formulas: &[CellReferenceIndex],
    ) -> Option<Vec<CellReferenceIndex>> {
        let affected: Vec<CellReferenceIndex> = reads
            .affected(changed, formulas)?
            .into_iter()
            .map(|formula| reads.formulas[formula as usize])
            .collect();
        self.depth = Default::default();
        self.support.clear();
        self.clear_variable_stack();
        self.clear_lambdas();
        for cell in &affected {
            self.cells.remove(&(cell.sheet, cell.row, cell.column));
        }
        for cell in &affected {
            self.evaluate_cell(*cell);
        }
        debug_assert!(self
            .cells
            .values()
            .all(|state| matches!(state, CellState::Evaluated)));
        (!self.circular).then_some(affected)
    }
}
