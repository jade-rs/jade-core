//! Column widths of an autofit table as Word for Windows 16.0.19127 resolves
//! them: from the cells' contents and preferred widths, never from the saved
//! `w:tblGrid`. All lengths share one unit.

/// What a cell's `w:tcW` asks for.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Preferred {
    Auto,
    Absolute(f64),
    /// A fraction of the table.
    Fraction(f64),
}

/// One cell's demand on the columns `start..end`, its margins included.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct CellDemand {
    pub start: usize,
    pub end: usize,
    /// The widest piece that cannot break.
    pub minimum: f64,
    /// The longest line without wrapping.
    pub maximum: f64,
    pub no_wrap: bool,
    pub preferred: Preferred,
}

/// The table's `w:tblW`, its percentage already resolved.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct TableFrame {
    pub width: Option<f64>,
    /// The widest an automatic table gets.
    pub room: f64,
    pub nested: bool,
}

/// Widens `widths` to `total`, in proportion to `weights`, taking nothing
/// from a column that already has more than its share.
fn spread(widths: &mut [f64], weights: &[f64], total: f64) {
    let mut fixed = vec![false; widths.len()];
    loop {
        let (mut rest, mut weight) = (total, 0.0);
        for ((width, share), fixed) in widths.iter().zip(weights).zip(&fixed) {
            if *fixed {
                rest -= width;
            } else {
                weight += share;
            }
        }
        if weight <= 0.0 {
            return;
        }
        let scale = rest / weight;
        let mut settled = true;
        for ((width, share), fixed) in widths.iter().zip(weights).zip(&mut fixed) {
            if !*fixed && share * scale < *width {
                *fixed = true;
                settled = false;
            }
        }
        if settled {
            for ((width, share), fixed) in widths.iter_mut().zip(weights).zip(&fixed) {
                if !fixed {
                    *width = share * scale;
                }
            }
            return;
        }
    }
}

/// Takes the columns of `group` down to what `total` leaves them, each
/// between its minimum and its wanted width by the same share.
fn squeeze(widths: &mut [f64], minimums: &[f64], group: &[bool], total: f64) {
    let (mut others, mut low, mut high) = (0.0, 0.0, 0.0);
    for ((width, minimum), in_group) in widths.iter().zip(minimums).zip(group) {
        if *in_group {
            low += minimum;
            high += width;
        } else {
            others += width;
        }
    }
    let share = if high > low {
        (total - others - low) / (high - low)
    } else {
        0.0
    };
    for ((width, minimum), in_group) in widths.iter_mut().zip(minimums).zip(group) {
        if *in_group {
            *width = minimum + (*width - minimum) * share;
        }
    }
}

// Word sizes each absolute column in whole twips. It rounds the change,
// not the resulting edge: a shrinking half twip goes towards the smaller
// width. Return the residual one twip at a time, starting at the first
// column. Nested tables round their cumulative edges separately.
fn fit_absolute_columns(widths: &mut [f64], minimums: &[f64], total: f64) {
    let requested = (total * 15.0).round();
    let initial = (widths.iter().sum::<f64>() * 15.0).round();
    let delta = requested - initial;
    if delta == 0.0 {
        return;
    }
    let shrinking = delta < 0.;
    let basis = |w: f64, m: f64| if shrinking { w - m } else { w };
    let sum: f64 = widths
        .iter()
        .zip(minimums)
        .map(|(&w, &m)| basis(w, m))
        .sum();
    if sum <= 0.0 {
        return;
    }
    let scale = delta / sum;
    let mut residual = delta;
    for (width, &minimum) in widths.iter_mut().zip(minimums) {
        let change = basis(*width, minimum) * scale;
        // Protect an exact half after converting the authored widths to pixels.
        let rounded = (change + change.signum() * 1e-9).round();
        residual -= rounded;
        *width = ((*width * 15.0).round() + rounded) / 15.0;
    }
    for (width, &minimum) in widths.iter_mut().zip(minimums) {
        if residual == 0.0 {
            break;
        }
        let step = residual.signum();
        if step < 0.0 && (*width * 15.0).round() <= (minimum * 15.0).round() {
            continue;
        }
        *width += step / 15.0;
        residual -= step;
    }
}

/// The columns' widths, or `None` where only spanning cells give a column
/// its width.
pub(super) fn column_widths(
    cells: &[CellDemand],
    columns: usize,
    frame: TableFrame,
) -> Option<Vec<f64>> {
    let mut minimums = vec![0.0_f64; columns];
    let mut maximums = vec![0.0_f64; columns];
    let mut absolute = vec![None::<f64>; columns];
    let mut fractions = vec![None::<f64>; columns];
    for cell in cells.iter().filter(|cell| cell.end == cell.start + 1) {
        let column = cell.start;
        let mut minimum = cell.minimum;
        match cell.preferred {
            Preferred::Absolute(width) => {
                absolute[column] = Some(absolute[column].unwrap_or(0.0).max(width));
                if cell.no_wrap {
                    minimum = minimum.max(width);
                }
            }
            Preferred::Fraction(_) | Preferred::Auto if cell.no_wrap => minimum = cell.maximum,
            _ => {}
        }
        if let Preferred::Fraction(width) = cell.preferred {
            fractions[column] = Some(fractions[column].unwrap_or(0.0).max(width));
        }
        minimums[column] = minimums[column].max(minimum);
        maximums[column] = maximums[column].max(cell.maximum);
    }
    if columns == 0 || maximums.iter().any(|width| *width <= 0.0) {
        return None;
    }

    let mut wanted: Vec<f64> = (0..columns)
        .map(|index| minimums[index].max(absolute[index].unwrap_or(maximums[index])))
        .collect();
    let mut spans: Vec<&CellDemand> = cells
        .iter()
        .filter(|cell| cell.end > cell.start + 1)
        .collect();
    spans.sort_by_key(|cell| cell.end - cell.start);
    // A word wider than all the columns under it want widens them in
    // proportion to the middle of what each one has and wants.
    for cell in &spans {
        let range = cell.start..cell.end;
        if cell.minimum > wanted[range.clone()].iter().sum() {
            let weights: Vec<f64> = range
                .clone()
                .map(|index| minimums[index] + wanted[index])
                .collect();
            spread(&mut minimums[range], &weights, cell.minimum);
        }
    }
    for (width, minimum) in wanted.iter_mut().zip(&minimums) {
        *width = width.max(*minimum);
    }
    for cell in &spans {
        let range = cell.start..cell.end;
        let have: f64 = wanted[range.clone()].iter().sum();
        match cell.preferred {
            Preferred::Auto if cell.maximum > have => {
                let weights = wanted[range.clone()].to_vec();
                spread(&mut wanted[range], &weights, cell.maximum);
            }
            Preferred::Absolute(width) if width > have => {
                let autos: f64 = range
                    .clone()
                    .filter(|index| absolute[*index].is_none())
                    .map(|index| wanted[index])
                    .sum();
                if autos > 0.0 {
                    // Columns with a width of their own keep it.
                    let scale = (autos + width - have) / autos;
                    for index in range.filter(|index| absolute[*index].is_none()) {
                        wanted[index] *= scale;
                    }
                } else {
                    wanted[cell.end - 1] += width - have;
                }
            }
            Preferred::Fraction(width) => {
                let known: f64 = range.clone().filter_map(|index| fractions[index]).sum();
                let autos: f64 = range
                    .clone()
                    .filter(|index| fractions[*index].is_none())
                    .map(|index| wanted[index])
                    .sum();
                if autos > 0.0 && width > known {
                    for index in range {
                        if fractions[index].is_none() {
                            fractions[index] = Some((width - known) * wanted[index] / autos);
                        }
                    }
                }
            }
            _ => {}
        }
    }

    // Percentages past 100 in all get what is left of it.
    let mut left = 1.0_f64;
    for fraction in fractions.iter_mut().flatten() {
        *fraction = fraction.min(left);
        left -= *fraction;
    }
    let has_fractions = fractions.iter().any(Option::is_some);
    let mut total = frame.width.unwrap_or_else(|| {
        if !has_fractions {
            return wanted.iter().sum::<f64>().min(frame.room);
        }
        // Wide enough for every percentage to hold its column.
        let mut total = 0.0_f64;
        let mut rest = 0.0;
        for (width, fraction) in wanted.iter().zip(&fractions) {
            match fraction {
                Some(fraction) if *fraction > 0.0 => total = total.max(width / fraction),
                Some(_) => {}
                None => rest += width,
            }
        }
        if rest > 0.0 {
            total = if left > 1e-9 {
                total.max(rest / left)
            } else {
                frame.room
            };
        }
        total.min(frame.room)
    });
    let minimum_total = minimums.iter().sum::<f64>();
    total = total.max(minimum_total.min(frame.room));
    if !frame.nested
        && frame.width.is_some()
        && !has_fractions
        && total >= minimum_total
        && absolute
            .iter()
            .zip(&wanted)
            .all(|(p, &w)| p.is_some_and(|value| (w - value).abs() < 1e-6))
    {
        fit_absolute_columns(&mut wanted, &minimums, total);
        return Some(wanted);
    }

    if left > 1e-9 && fractions.iter().all(Option::is_some) {
        let sum = 1.0 - left;
        if sum > 0.0 {
            for fraction in fractions.iter_mut().flatten() {
                *fraction /= sum;
            }
        }
    }
    let mut widths: Vec<f64> = (0..columns)
        .map(|index| {
            fractions[index].map_or(wanted[index], |fraction| {
                minimums[index].max(fraction * total)
            })
        })
        .collect();
    let percentages: Vec<bool> = fractions.iter().map(Option::is_some).collect();
    let absolutes: Vec<bool> = (0..columns)
        .map(|index| !percentages[index] && absolute[index].is_some())
        .collect();
    let autos: Vec<bool> = (0..columns)
        .map(|index| !percentages[index] && absolute[index].is_none())
        .collect();

    let sum: f64 = widths.iter().sum();
    if sum > total + 1e-6 {
        // Automatic columns give way first, then absolute widths, then
        // percentages.
        for group in [&autos, &absolutes, &percentages] {
            let floor: f64 = widths
                .iter()
                .zip(&minimums)
                .zip(group)
                .map(|((width, minimum), in_group)| if *in_group { *minimum } else { *width })
                .sum();
            if floor <= total {
                squeeze(&mut widths, &minimums, group, total);
                return Some(widths);
            }
            for ((width, minimum), in_group) in widths.iter_mut().zip(&minimums).zip(group) {
                if *in_group {
                    *width = *minimum;
                }
            }
        }
        // Not even the words fit.
        let scale = total / widths.iter().sum::<f64>();
        widths.iter_mut().for_each(|width| *width *= scale);
    } else if sum < total - 1e-6 {
        let group = [&autos, &absolutes, &percentages]
            .into_iter()
            .find(|group| group.iter().any(|in_group| *in_group))?;
        let base: f64 = widths
            .iter()
            .zip(group)
            .filter(|(_, in_group)| **in_group)
            .map(|(width, _)| width)
            .sum();
        for (width, in_group) in widths.iter_mut().zip(group) {
            if *in_group {
                *width *= (base + total - sum) / base;
            }
        }
    }
    Some(widths)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cell(column: usize, minimum: f64, maximum: f64, preferred: Preferred) -> CellDemand {
        CellDemand {
            start: column,
            end: column + 1,
            minimum,
            maximum,
            no_wrap: false,
            preferred,
        }
    }

    fn widths(cells: &[CellDemand], columns: usize, room: f64) -> Vec<f64> {
        column_widths(
            cells,
            columns,
            TableFrame {
                width: None,
                room,
                nested: false,
            },
        )
        .expect("every column has a cell")
        .iter()
        .map(|width| (width * 100.0).round() / 100.0)
        .collect()
    }

    #[test]
    fn absolute_cells_round_the_change_and_share_residual_twips_from_the_left() {
        let fit = |initial: &[i32], total: f64| {
            let cells: Vec<_> = initial
                .iter()
                .enumerate()
                .map(|(i, &w)| {
                    cell(
                        i,
                        370. / 15.,
                        370. / 15.,
                        Preferred::Absolute(f64::from(w) / 15.),
                    )
                })
                .collect();
            let frame = TableFrame {
                width: Some(total / 15.),
                room: 800.,
                nested: false,
            };
            column_widths(&cells, initial.len(), frame)
                .unwrap()
                .iter()
                .map(|w| (w * 15.0).round() as i32)
                .collect::<Vec<_>>()
        };
        let cols = [1786, 1683, 5029, 1234];
        assert_eq!(fit(&cols, 9731.), [1786, 1683, 5028, 1234]);
        assert_eq!(fit(&cols, 9722.), [1785, 1681, 5023, 1233]);
        assert_eq!(fit(&cols, 9735.), [1786, 1684, 5031, 1234]);
        assert_eq!(fit(&[3042; 4], 8674.), [2169, 2169, 2168, 2168]);
        assert_eq!(fit(&[3042; 3], 5782.0884), [1928, 1927, 1927]);
    }

    #[test]
    fn columns_take_their_longest_lines_when_they_fit() {
        let cells = [
            cell(0, 10.0, 30.0, Preferred::Auto),
            cell(1, 20.0, 50.0, Preferred::Auto),
        ];
        assert_eq!(widths(&cells, 2, 1000.0), [30.0, 50.0]);
    }

    #[test]
    fn a_narrow_room_takes_the_same_share_of_each_columns_slack() {
        let cells = [
            cell(0, 10.0, 30.0, Preferred::Auto),
            cell(1, 20.0, 50.0, Preferred::Auto),
        ];
        assert_eq!(widths(&cells, 2, 60.0), [22.0, 38.0]);
    }

    #[test]
    fn an_absolute_width_replaces_the_longest_line() {
        let cells = [
            cell(0, 10.0, 30.0, Preferred::Absolute(80.0)),
            cell(1, 20.0, 50.0, Preferred::Auto),
        ];
        assert_eq!(widths(&cells, 2, 1000.0), [80.0, 50.0]);
    }

    #[test]
    fn a_spanning_word_wider_than_its_columns_widens_them() {
        let cells = [
            cell(0, 10.0, 10.0, Preferred::Auto),
            cell(1, 10.0, 30.0, Preferred::Auto),
            CellDemand {
                start: 0,
                end: 2,
                minimum: 100.0,
                maximum: 100.0,
                no_wrap: false,
                preferred: Preferred::Auto,
            },
        ];
        let found = widths(&cells, 2, 1000.0);
        assert!((found[0] + found[1] - 100.0).abs() < 0.02, "{found:?}");
        assert!(found[1] > found[0], "{found:?}");
    }

    #[test]
    fn a_column_without_a_cell_of_its_own_is_left_to_the_grid() {
        let cells = [cell(0, 10.0, 30.0, Preferred::Auto)];
        assert_eq!(
            column_widths(
                &cells,
                2,
                TableFrame {
                    width: None,
                    room: 100.0,
                    nested: false
                }
            ),
            None
        );
    }
}
