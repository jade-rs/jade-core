//! Bringing a layout up to date after rows or columns came or went: what is
//! past them only moves.

use crate::{
    column_axis, conditional_format, filter_button, layout_sheet_on_axes, merged_rect, row_axis,
    rows_only, styles_keep_their_meaning, Axis, AxisEntry, CellIndex, DisplacedLayout, KeptAxes,
    LayoutOptions, PlacedCell, RestyledCells, SheetLayout,
};
use jade_xlsx_reader::{Cell, CellRef, CellValue, HorizontalAlignment, Row, Sheet, StyleTable};
use std::collections::BTreeSet;

/// `count` rows or columns put in before `at`, or taken out from there on.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Shift {
    axis: Axis,
    at: u32,
    count: u32,
    inserted: bool,
}

impl Shift {
    fn back(self) -> Self {
        Self {
            inserted: !self.inserted,
            ..self
        }
    }

    /// Where a row or column goes; `None` when it is taken out.
    fn index(self, index: u32) -> Option<u32> {
        match (index < self.at, self.inserted) {
            (true, _) => Some(index),
            (false, true) => Some(index + self.count),
            (false, false) => index.checked_sub(self.count).filter(|to| *to >= self.at),
        }
    }

    fn row(self, row: u32) -> Option<u32> {
        match self.axis {
            Axis::Row => self.index(row),
            Axis::Column => Some(row),
        }
    }

    fn cell(self, at: CellRef) -> Option<CellRef> {
        Some(match self.axis {
            Axis::Row => CellRef::new(at.column, self.index(at.row)?),
            Axis::Column => CellRef::new(self.index(at.column)?, at.row),
        })
    }
}

/// How the cells of one layout become those of the other: `leaving` go, the
/// ones set aside come, and the rest move.
#[derive(Debug, Clone)]
pub(crate) struct Moved {
    shift: Shift,
    /// In row order.
    leaving: Vec<CellRef>,
}

impl Moved {
    /// Exchanges `layout` with what is set aside of the other, and turns
    /// this round.
    pub(crate) fn swap(&mut self, aside: &mut SheetLayout, layout: &mut SheetLayout) {
        let coming = std::mem::take(&mut aside.cells);
        let arrived = coming.iter().map(|cell| cell.reference).collect();
        let mut coming = coming.into_iter().peekable();
        let mut leaving = self.leaving.iter().peekable();
        let mut gone = Vec::with_capacity(self.leaving.len());
        let kept = layout.cells.len() - self.leaving.len();
        let mut cells: Vec<PlacedCell> = Vec::with_capacity(kept + coming.len());
        for mut cell in std::mem::take(&mut layout.cells) {
            if leaving.next_if(|at| **at == cell.reference).is_some() {
                gone.push(cell);
                continue;
            }
            let to = self.shift.cell(cell.reference);
            cell.reference = to.expect("what is taken out is among those leaving");
            if let Some(rect) = merged_rect(cell.reference, None, &aside.columns, &aside.rows) {
                cell.rect = rect;
                if let Some(clip) = &mut cell.text_clip {
                    (clip.y, clip.height) = (rect.y, rect.height);
                }
            }
            while let Some(next) = coming.next_if(|next| in_order(next.reference, cell.reference)) {
                cells.push(next);
            }
            cells.push(cell);
        }
        debug_assert!(leaving.next().is_none(), "each cell leaving was there");
        cells.extend(coming);
        layout.cells = gone;
        aside.cells = cells;
        std::mem::swap(aside, layout);
        *self = Self {
            shift: self.shift.back(),
            leaving: arrived,
        };
    }
}

fn in_order(one: CellRef, other: CellRef) -> bool {
    (one.row, one.column) < (other.row, other.column)
}

/// Brings `layout` up to date after rows or columns were inserted or deleted
/// and the formulas followed, and returns what that replaced. `None`, leaving
/// `layout` alone, when that is not what happened, or when the sheet has
/// something placed by more than its row and column.
pub(crate) fn relayout_shifted(
    layout: &mut SheetLayout,
    old: &jade_xlsx_reader::Workbook,
    new: &jade_xlsx_reader::Workbook,
    index: usize,
    options: &LayoutOptions,
) -> Option<DisplacedLayout> {
    let (was, is, styles) = (&old.sheets[index], &new.sheets[index], &new.styles);
    let shift = find_shift(was, is)?;
    let plain = |sheet: &Sheet| {
        sheet.shapes.is_empty()
            && sheet.merges.is_empty()
            && sheet.tables.is_empty()
            && sheet.conditional_formats.is_empty()
            && sheet.sparkline_groups.is_empty()
            && sheet.ignored_errors.is_empty()
            && !sheet.show_formulas
    };
    if !plain(was)
        || !plain(is)
        || !layout.pivots.is_empty()
        || !layout.cell_index.describes(&layout.cells)
        || old.date_system != new.date_system
        || !styles_keep_their_meaning(&old.styles, styles)
        || !same_apart_from_places(was, is)
    {
        return None;
    }
    let laid_out = layout.cells.iter().map(|cell| cell.reference);
    if !laid_out.eq(was
        .rows
        .iter()
        .flat_map(|row| &row.cells)
        .map(|c| c.reference))
    {
        return None;
    }

    let buttons = filter_button::definitions(is);
    let extent = |used: u32, least: u32, button: Option<u32>| {
        used.max(least).max(button.map_or(0, |last| last + 1))
    };
    let columns = column_axis(
        is,
        extent(
            is.used_column_count(),
            options.min_column_count,
            buttons.keys().map(|(_, column)| *column).max(),
        ),
        options,
    );
    let back = shift.back();
    let kept_width = |column: &AxisEntry| {
        let from = match shift.axis {
            Axis::Row => Some(column.index),
            Axis::Column => back.index(column.index),
        };
        from.and_then(|from| layout.columns.get(from as usize))
            .is_none_or(|was| (was.size, was.hidden) == (column.size, column.hidden))
    };
    if !columns.iter().all(kept_width)
        || match shift.axis {
            Axis::Row => columns.len() != layout.columns.len(),
            // Text can spill as far as the grid goes.
            Axis::Column => [(&columns, is), (&layout.columns, was)]
                .iter()
                .any(|(axis, sheet)| {
                    let used = sheet.used_column_count() as usize;
                    axis[used.min(axis.len())..].iter().any(|at| at.size <= 0.0)
                }),
        }
    {
        return None;
    }

    // Text makes room for a filter's button.
    let mut whole: BTreeSet<u32> = BTreeSet::new();
    let had = filter_button::definitions(was);
    match shift.axis {
        Axis::Row => {
            let moved: BTreeSet<_> = had
                .keys()
                .filter_map(|(row, column)| Some((shift.index(*row)?, *column)))
                .collect();
            let now: BTreeSet<_> = buttons.keys().copied().collect();
            whole.extend(moved.symmetric_difference(&now).map(|(row, _)| *row));
        }
        Axis::Column => whole.extend(had.keys().chain(buttons.keys()).map(|(row, _)| *row)),
    }

    let changes = Changes::find(layout, was, is, styles, shift, &columns, whole)?;
    let mut rows = row_axis(
        is,
        extent(
            is.used_row_count(),
            options.min_row_count,
            buttons.keys().map(|(row, _)| *row).max(),
        ),
        &[],
    );
    let mut offset = 0.0;
    for row in &mut rows {
        if !changes.resized.contains(&row.index) {
            let from = back.row(row.index);
            if let Some(was) = from.and_then(|from| layout.rows.get(from as usize)) {
                if was.hidden != row.hidden {
                    return None;
                }
                row.size = was.size;
            }
        }
        row.offset = offset;
        offset += row.size;
    }

    let conditional = conditional_format::ConditionalStyles::new(is, styles);
    let cells = &changes.coming;
    let (mut fresh, computed) = layout_sheet_on_axes(
        is,
        styles,
        options,
        Some(new),
        Some(KeptAxes {
            columns: &columns,
            rows: &rows,
            conditional: &conditional,
        }),
        Some(cells),
    );
    fresh.cells.retain(|cell| cells.contains(cell.reference));
    let (computed_columns, computed_rows) = computed?;
    let own_height = |row: &u32| {
        let row = *row as usize;
        computed_rows.get(row).map(|row| row.size) == rows.get(row).map(|row| row.size)
    };
    // A row's height can hang on wrapped text in any of its cells.
    let several_lines = |cell: &PlacedCell, row: Option<u32>| {
        cell.lines.len() > 1 && !row.is_some_and(|row| changes.whole.contains(&row))
    };
    let mut leaving = changes.leaving.iter().peekable();
    let mut left = layout
        .cells
        .iter()
        .filter(|cell| leaving.next_if(|at| **at == cell.reference).is_some());
    if computed_columns != columns
        || computed_rows.len() != rows.len()
        || !changes.whole.iter().all(own_height)
        || fresh.columns != columns
        || fresh.rows != rows
        || !fresh.pivots.is_empty()
        || fresh
            .cells
            .iter()
            .any(|cell| several_lines(cell, Some(cell.reference.row)))
        || (shift.axis == Axis::Column
            && left.any(|cell| several_lines(cell, Some(cell.reference.row))))
        || !fresh
            .cells
            .iter()
            .map(|cell| cell.reference)
            .eq(cells.cells.iter().copied())
    {
        return None;
    }
    fresh.rule_outcomes = conditional.outcomes(is, (columns.len() as u32, rows.len() as u32));
    let moved = Moved {
        shift,
        leaving: changes.leaving,
    };
    let mut displaced = DisplacedLayout(fresh, Some(moved));
    displaced.swap(layout);
    layout.cell_index = CellIndex::new(&layout.cells, &layout.rows);
    Some(displaced)
}

/// The insertion or deletion that could have made `is` of `was`, from how far
/// each goes and where they first differ. Whether it did is for the caller to
/// check.
fn find_shift(was: &Sheet, is: &Sheet) -> Option<Shift> {
    let rows = i64::from(is.used_row_count()) - i64::from(was.used_row_count());
    let columns = i64::from(is.used_column_count()) - i64::from(was.used_column_count());
    let (axis, by) = match (rows, columns) {
        (0, 0) => return None,
        (by, 0) => (Axis::Row, by),
        (0, by) => (Axis::Column, by),
        _ => return None,
    };
    let differ = |old: &Cell, new: &Cell| {
        old.reference.column != new.reference.column
            || old.value != new.value
            || old.style_index != new.style_index
    };
    let pairs = was.rows.iter().zip(&is.rows);
    let at = match axis {
        Axis::Row => {
            let first = pairs.clone().find(|(old, new)| {
                old.index != new.index
                    || old.cells.len() != new.cells.len()
                    || old.cells.iter().zip(&new.cells).any(|(a, b)| differ(a, b))
            });
            match first {
                Some((old, new)) => old.index.min(new.index),
                // All of the shorter one is the start of the longer.
                None => was.used_row_count().min(is.used_row_count()),
            }
        }
        Axis::Column => pairs
            .take(200)
            .filter_map(|(old, new)| {
                let cells = old.cells.iter().zip(&new.cells);
                let first = cells.clone().find(|(old, new)| differ(old, new));
                match first {
                    Some((old, new)) => Some(old.reference.column.min(new.reference.column)),
                    None if old.cells.len() == new.cells.len() => None,
                    None => {
                        let longer = if old.cells.len() > new.cells.len() {
                            old
                        } else {
                            new
                        };
                        Some(longer.cells[cells.len()].reference.column)
                    }
                }
            })
            .min()?,
    };
    Some(Shift {
        axis,
        at,
        count: u32::try_from(by.unsigned_abs()).ok()?,
        inserted: by > 0,
    })
}

/// Whether two sheets agree on all a layout reads that is neither a cell nor
/// placed again with every relayout.
fn same_apart_from_places(was: &Sheet, is: &Sheet) -> bool {
    let none = BTreeSet::new();
    let (was, is) = (rows_only(was, &none), rows_only(is, &none));
    let was = Sheet {
        columns: is.columns.clone(),
        freeze_pane: is.freeze_pane.clone(),
        auto_filter: is.auto_filter.clone(),
        filter_mode: is.filter_mode,
        filter_row_state: is.filter_row_state.clone(),
        outline: is.outline.clone(),
        array_formulas: is.array_formulas.clone(),
        data_validations: is.data_validations.clone(),
        page_setup: is.page_setup.clone(),
        ..was
    };
    was == is
}

/// What a shift alone does not account for, and the cells next to it.
struct Changes {
    /// The cells to lay out, as `is` has them.
    coming: RestyledCells,
    /// Those they take the place of and those taken out, as `was` has them.
    leaving: Vec<CellRef>,
    /// The rows of `is` laid out as a whole.
    whole: BTreeSet<u32>,
    /// Those with another height of their own than they had, or none before.
    resized: BTreeSet<u32>,
}

impl Changes {
    /// `None` when that is so much that a full layout is as quick.
    fn find(
        layout: &SheetLayout,
        was: &Sheet,
        is: &Sheet,
        styles: &StyleTable,
        shift: Shift,
        columns: &[AxisEntry],
        mut whole: BTreeSet<u32>,
    ) -> Option<Self> {
        let back = shift.back();
        // Text next to the columns that came or went can spill otherwise.
        let beside = columns_beside(shift, columns);
        let clipped: Vec<CellRef> = match shift.axis {
            Axis::Row => Vec::new(),
            Axis::Column => layout
                .cells
                .iter()
                .filter(|cell| cell.text_clip.is_some())
                .filter_map(|cell| shift.cell(cell.reference))
                .collect(),
        };
        let own_height = |row: &Row| (row.hidden, row.custom_height, row.height_points);
        let own_format = |row: &Row| row.style_index.filter(|_| row.custom_format);
        let spills = |style: Option<u32>, value: &CellValue| {
            let alignment = styles.cell_format(style).map(|format| format.alignment);
            let alignment = alignment.unwrap_or_default();
            alignment.horizontal == HorizontalAlignment::CenterContinuous
                || (matches!(value, CellValue::Text(_)) && !alignment.wrap_text)
        };
        let (mut coming, mut leaving) = (Vec::new(), Vec::new());
        let mut resized = BTreeSet::new();
        let count: usize = is.rows.iter().map(|row| row.cells.len()).sum();
        let mut old_rows = was.rows.iter().peekable();
        let gone = |row: &Row, leaving: &mut Vec<CellRef>| {
            leaving.extend(row.cells.iter().map(|cell| cell.reference));
        };
        for new in &is.rows {
            let from = back.row(new.index);
            let mut old = None;
            // Rows no row of `is` comes from.
            while let Some(row) = old_rows.next_if(|row| match shift.row(row.index) {
                Some(to) => to <= new.index,
                None => true,
            }) {
                if Some(row.index) == from {
                    old = Some(row);
                } else {
                    if shift.row(row.index).is_some() {
                        resized.extend(shift.row(row.index));
                    }
                    gone(row, &mut leaving);
                }
            }
            if old.is_none_or(|old| own_height(old) != own_height(new)) {
                resized.insert(new.index);
                whole.insert(new.index);
            }
            let known = coming.len();
            let taken = leaving.len();
            let mut moved =
                old.filter(|old| !whole.contains(&new.index) && own_format(old) == own_format(new));
            if let Some(old) = moved {
                let mut before = old.cells.iter().peekable();
                let clipped = &clipped[clipped.partition_point(|at| at.row < new.index)..];
                for cell in &new.cells {
                    let at = cell.reference;
                    while let Some(cell) =
                        before.next_if(|cell| shift.cell(cell.reference).is_none())
                    {
                        leaving.push(cell.reference);
                    }
                    let Some(from) = back.cell(at) else {
                        coming.push(at);
                        continue;
                    };
                    let style = is.effective_style_index_in_row(at, cell.style_index, Some(new));
                    let same = before.next().is_some_and(|before| {
                        before.reference == from
                            && before.value == cell.value
                            && before.formula.is_some() == cell.formula.is_some()
                            && style
                                == was.effective_style_index_in_row(
                                    from,
                                    before.style_index,
                                    Some(old),
                                )
                    });
                    if !same {
                        moved = None;
                        break;
                    }
                    if beside.contains(&at.column) && spills(style, &cell.value)
                        || clipped
                            .iter()
                            .take_while(|clipped| clipped.row == at.row)
                            .any(|clipped| *clipped == at)
                    {
                        coming.push(at);
                        leaving.push(from);
                    }
                }
                for cell in before {
                    if shift.cell(cell.reference).is_some() {
                        moved = None;
                    }
                    leaving.push(cell.reference);
                }
            }
            if moved.is_none() {
                coming.truncate(known);
                leaving.truncate(taken);
                whole.insert(new.index);
                coming.extend(new.cells.iter().map(|cell| cell.reference));
                if let Some(old) = old {
                    gone(old, &mut leaving);
                }
            }
            if coming.len() > count / 2 {
                return None;
            }
        }
        for row in old_rows {
            resized.extend(shift.row(row.index));
            gone(row, &mut leaving);
        }
        for (at, runs) in &is.rich_text {
            let from = back.cell(*at);
            if from.is_some_and(|from| was.rich_text.get(&from) != Some(runs)) {
                return None;
            }
        }
        let still = |at: &&CellRef| shift.cell(**at).is_some();
        if was.rich_text.keys().filter(still).count()
            != is
                .rich_text
                .keys()
                .filter(|at| back.cell(**at).is_some())
                .count()
        {
            return None;
        }
        let mut has = vec![false; columns.len()];
        for at in &coming {
            *has.get_mut(at.column as usize)? = true;
        }
        leaving.sort_unstable_by_key(|at| (at.row, at.column));
        Some(Self {
            coming: RestyledCells {
                cells: coming,
                columns: has,
            },
            leaving,
            whole,
            resized,
        })
    }
}

/// The columns of the new sheet on either side of where columns came or went,
/// past any that take no room.
fn columns_beside(shift: Shift, columns: &[AxisEntry]) -> Vec<u32> {
    if shift.axis == Axis::Row {
        return Vec::new();
    }
    let after = shift.at + if shift.inserted { shift.count } else { 0 };
    let split = |at: u32| columns.split_at((at as usize).min(columns.len()));
    let mut found = Vec::new();
    for column in split(shift.at).0.iter().rev() {
        found.push(column.index);
        if column.size > 0.0 {
            break;
        }
    }
    for column in split(after).1 {
        found.push(column.index);
        if column.size > 0.0 {
            break;
        }
    }
    found
}
