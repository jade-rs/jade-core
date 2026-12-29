//! Where a layout's cells are, so that finding one or a screenful does not
//! read every cell of the sheet.

use crate::{axis_range, AxisEntry, PlacedCell, Rect};
use std::collections::BTreeSet;
use std::ops::Range;

/// Derived from [`SheetLayout::cells`](crate::SheetLayout::cells), never part
/// of what a layout says: two equal layouts stay equal whether or not one has
/// it, and one that arrives without it (deserialized, or built by hand) falls
/// back to reading every cell.
#[derive(Debug, Clone, Default)]
pub struct CellIndex {
    /// The number of cells it was built for.
    len: usize,
    /// How many leading cells run in row order. Blank merged ranges follow.
    row_ordered: usize,
    /// The cells a row's band does not find: those reaching out of their own
    /// row, and everything after `row_ordered`. Ascending.
    outside_rows: Vec<usize>,
    /// The cells that anchor a merged range. Ascending.
    merged: Vec<usize>,
}

impl PartialEq for CellIndex {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

impl CellIndex {
    pub(crate) fn new(cells: &[PlacedCell], rows: &[AxisEntry]) -> Self {
        let row_ordered = cells
            .windows(2)
            .position(|pair| pair[1].reference.row < pair[0].reference.row)
            .map_or(cells.len(), |at| at + 1);
        let mut index = Self {
            len: cells.len(),
            row_ordered,
            ..Self::default()
        };
        for (at, cell) in cells.iter().enumerate() {
            if at >= row_ordered || !stays_in_its_row(cell, rows) {
                index.outside_rows.push(at);
            }
            if cell.merge.is_some() {
                index.merged.push(at);
            }
        }
        index
    }

    pub(crate) fn describes(&self, cells: &[PlacedCell]) -> bool {
        self.len == cells.len()
    }

    /// Whether the index still holds after the cells of `changed` rows were
    /// replaced one for one, none of them merged before.
    pub(crate) fn survives(
        &self,
        cells: &[PlacedCell],
        rows: &[AxisEntry],
        changed: &BTreeSet<u32>,
    ) -> bool {
        self.describes(cells)
            && changed.iter().all(|row| {
                let run = self.run(cells, *row, *row);
                let first = self.outside_rows.partition_point(|at| *at < run.start);
                self.outside_rows.get(first).is_none_or(|at| *at >= run.end)
                    && cells[run]
                        .iter()
                        .all(|cell| cell.merge.is_none() && stays_in_its_row(cell, rows))
            })
    }

    pub(crate) fn row_ordered(&self) -> usize {
        self.row_ordered
    }

    pub(crate) fn merged(&self) -> &[usize] {
        &self.merged
    }

    /// The row-ordered cells of rows `first..=last`.
    pub(crate) fn run(&self, cells: &[PlacedCell], first: u32, last: u32) -> Range<usize> {
        let ordered = &cells[..self.row_ordered];
        let start = ordered.partition_point(|cell| cell.reference.row < first);
        let end = ordered.partition_point(|cell| cell.reference.row <= last);
        start..end.max(start)
    }

    /// Every cell that could show in `viewport`, and few others, in the order
    /// the layout holds them — the order they paint in.
    pub(crate) fn near<'a>(
        &'a self,
        cells: &'a [PlacedCell],
        rows: &[AxisEntry],
        viewport: Rect,
    ) -> impl Iterator<Item = &'a PlacedCell> {
        let run = axis_range(rows, viewport.y, viewport.bottom())
            .map_or(0..0, |(first, last)| self.run(cells, first, last));
        let before = self.outside_rows.partition_point(|at| *at < run.start);
        let after = self.outside_rows.partition_point(|at| *at < run.end);
        self.outside_rows[..before]
            .iter()
            .copied()
            .chain(run)
            .chain(self.outside_rows[after..].iter().copied())
            .map(|at| &cells[at])
    }
}

fn stays_in_its_row(cell: &PlacedCell, rows: &[AxisEntry]) -> bool {
    rows.get(cell.reference.row as usize).is_some_and(|row| {
        [cell.rect, cell.text_rect()]
            .iter()
            .all(|rect| rect.y >= row.offset && rect.bottom() <= row.offset + row.size)
    })
}

#[cfg(test)]
mod tests {
    use crate::{layout_workbook_sheet, LayoutOptions, Rect, SheetLayout};
    use jade_xlsx_reader::{read_xlsx, CellRef};

    /// Every fixture's sheets, with and without the index.
    fn layouts() -> Vec<(SheetLayout, SheetLayout)> {
        let folder = concat!(env!("CARGO_MANIFEST_DIR"), "/../../public/fixtures");
        let mut layouts = Vec::new();
        for entry in std::fs::read_dir(folder).unwrap() {
            let path = entry.unwrap().path();
            if path.extension().is_none_or(|extension| extension != "xlsx") {
                continue;
            }
            let Ok(workbook) = read_xlsx(&std::fs::read(&path).unwrap()) else {
                continue;
            };
            for sheet in 0..workbook.sheets.len() {
                let layout =
                    layout_workbook_sheet(&workbook, sheet, &LayoutOptions::default()).unwrap();
                if layout.cells.is_empty() || layout.cells.len() > 20_000 {
                    continue;
                }
                let mut plain = layout.clone();
                plain.cell_index = Default::default();
                layouts.push((layout, plain));
            }
        }
        assert!(!layouts.is_empty());
        layouts
    }

    #[test]
    fn the_index_finds_what_reading_every_cell_finds() {
        for (layout, plain) in layouts() {
            assert!(layout.cell_index.describes(&layout.cells));
            assert!(!plain.cell_index.describes(&plain.cells));
            let step = (layout.cells.len() / 200).max(1);
            for cell in layout.cells.iter().step_by(step) {
                assert_eq!(layout.cell(cell.reference), plain.cell(cell.reference));
                let beside = CellRef::new(cell.reference.column + 1, cell.reference.row);
                assert_eq!(layout.cell(beside), plain.cell(beside));
                let (x, y) = (cell.rect.x + 1.0, cell.rect.bottom() - 1.0);
                assert_eq!(layout.cell_at(x, y), plain.cell_at(x, y));
            }
            for step in 0..12 {
                let viewport = Rect {
                    x: f64::from(step % 3) * 170.0,
                    y: layout.content_height * f64::from(step) / 11.0 - 40.0,
                    width: 640.0,
                    height: 313.0,
                };
                assert!(layout.cells_in(viewport).eq(plain.cells_in(viewport)));
                assert!(layout
                    .text_cells_in(viewport)
                    .eq(plain.text_cells_in(viewport)));
                assert_eq!(
                    layout.blank_cells_in(viewport),
                    plain.blank_cells_in(viewport)
                );
            }
        }
    }
}
