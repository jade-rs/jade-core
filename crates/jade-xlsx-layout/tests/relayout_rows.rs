//! Laying out only the rows typing changed gives what a full layout gives.

use jade_xlsx_layout::{
    conditional_format, layout_workbook_sheet, relayout_changes, relayout_changes_keeping,
    relayout_rows, LayoutOptions,
};
use jade_xlsx_reader::conditional_format::{ConditionalFormatting, ConditionalRule, RuleRanking};
use jade_xlsx_reader::ignored_errors::IgnoredError;
use jade_xlsx_reader::sparkline::{Sparkline, SparklineGroup};
use jade_xlsx_reader::{read_xlsx, CellRange, CellRef, CellValue, Sheet};

#[test]
fn a_row_laid_out_again_keeps_the_sheets_ignored_errors() {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../public/fixtures/sample-workbook.xlsx"
    );
    let mut workbook = read_xlsx(&std::fs::read(path).unwrap()).unwrap();
    let options = LayoutOptions::default();
    let row = 4;
    let set = |workbook: &mut jade_xlsx_reader::Workbook, value: &str| {
        let sheet = &mut workbook.sheets[0];
        let cells = &mut sheet
            .rows
            .iter_mut()
            .find(|r| r.index == row)
            .unwrap()
            .cells;
        let cell = cells.iter_mut().find(|c| c.reference.column == 1).unwrap();
        cell.value = CellValue::Text(value.into());
        cell.formula = None;
    };
    set(&mut workbook, "0042");
    workbook.sheets[0].ignored_errors = vec![IgnoredError {
        ranges: vec![CellRange::parse("B5").unwrap()],
        number_stored_as_text: true,
        ..Default::default()
    }];
    let mut layout = layout_workbook_sheet(&workbook, 0, &options).unwrap();
    let flagged = |layout: &jade_xlsx_layout::SheetLayout| {
        layout.cell(CellRef::new(1, row)).expect("B5").error_flag
    };
    assert!(!flagged(&layout));
    // Typing another number stored as text into the same cell.
    set(&mut workbook, "0043");
    assert!(relayout_rows(
        &mut layout,
        &workbook,
        0,
        &options,
        &[row].into()
    ));
    assert!(!flagged(&layout));
    assert_eq!(
        layout,
        layout_workbook_sheet(&workbook, 0, &options).unwrap()
    );
}

/// Gives a sheet a sparkline and rules ranking its cells, which no fixture has.
fn read_across_rows(sheet: &mut Sheet, index: usize) {
    let rank = |rule_type: &str, priority| ConditionalRule {
        rule_type: rule_type.into(),
        priority,
        differential_style_index: Some(0),
        stop_if_true: false,
        operator: None,
        text: None,
        formulas: Vec::new(),
        visual: None,
        issues: Vec::new(),
        ranking: RuleRanking {
            rank: Some(3),
            ..Default::default()
        },
        time_period: None,
    };
    let rules = ["top10", "aboveAverage", "duplicateValues", "uniqueValues"];
    sheet.conditional_formats.push(ConditionalFormatting {
        ranges: vec![CellRange::parse("A1:F40").unwrap()],
        rules: vec![rank(rules[index % 4], 90), rank(rules[(index + 1) % 4], 91)],
    });
    sheet.sparkline_groups.push(SparklineGroup {
        kind: "line".into(),
        sparklines: vec![Sparkline {
            formula: "A1:A9".into(),
            cell: CellRef::new(7, 1),
        }],
        ..Default::default()
    });
}

/// Sheets with what reads values across rows — rules of every kind, charts,
/// sparklines, pivots — typed into again and again: the layout brought up to
/// date each time is what a full layout gives.
#[test]
fn laying_out_a_row_gives_the_whole_layout_whatever_reads_it() {
    let options = LayoutOptions::default();
    let directory = concat!(env!("CARGO_MANIFEST_DIR"), "/../../public/fixtures");
    let mut kept = std::collections::BTreeMap::new();
    for name in [
        "sample-workbook.xlsx",
        "grid-operations-workbook.xlsx",
        "conditional-formats-workbook.xlsx",
        "visual-conditional-workbook.xlsx",
        "charts-workbook.xlsx",
        "objects-workbook.xlsx",
        "pivot-style-compat.xlsx",
    ] {
        let bytes = std::fs::read(format!("{directory}/{name}")).unwrap();
        let mut workbook = read_xlsx(&bytes).unwrap();
        for (index, sheet) in workbook.sheets.iter_mut().enumerate() {
            if name.starts_with("grid") {
                read_across_rows(sheet, index);
            }
        }
        for index in 0..workbook.sheets.len() {
            let mut layout = layout_workbook_sheet(&workbook, index, &options).unwrap();
            for at in 0..workbook.sheets[index].rows.len().min(14) {
                for value in [
                    CellValue::Number(-3.0),
                    CellValue::Number(1e6),
                    CellValue::Text("done".into()),
                    CellValue::Empty,
                    CellValue::Error("#N/A".into()),
                ] {
                    let sheet = &mut workbook.sheets[index];
                    // Half the cells, so the rest of the row has to follow.
                    for cell in sheet.rows[at].cells.iter_mut().step_by(2) {
                        cell.value = value.clone();
                    }
                    let row = sheet.rows[at].index;
                    let rules = || sheet.conditional_formats.iter().flat_map(|f| &f.rules);
                    let features = [
                        ("table", !sheet.tables.is_empty()),
                        ("drawing", !sheet.shapes.is_empty()),
                        ("sparkline", !sheet.sparkline_groups.is_empty()),
                        ("pivot", !workbook.pivots.is_empty()),
                        ("visual", rules().any(|rule| rule.visual.is_some())),
                        ("formula", rules().any(conditional_format::is_formula_rule)),
                        ("rank", rules().any(|rule| rule.ranking.rank == Some(3))),
                    ];
                    let full = layout_workbook_sheet(&workbook, index, &options).unwrap();
                    if relayout_rows(&mut layout, &workbook, index, &options, &[row].into()) {
                        // Kept for the next: one brought up to date can be again.
                        assert!(layout == full, "{name} sheet {index} row {row} {value:?}");
                        for (feature, _) in features.iter().filter(|(_, has)| *has) {
                            *kept.entry(*feature).or_insert(0) += 1;
                        }
                    } else {
                        layout = full;
                    }
                }
            }
        }
    }
    assert_eq!(kept.len(), 7, "{kept:?}");
}

/// Edits of a few rows — values, formats, cells gone and rows gone — in
/// sheets with everything a layout draws: what differs is found, and laying
/// it out gives what a full layout gives, there and back.
#[test]
fn laying_out_what_differs_gives_the_whole_layout() {
    let directory = concat!(env!("CARGO_MANIFEST_DIR"), "/../../public/fixtures");
    let (mut updated, mut refused, mut resized) = (0, 0, 0);
    for name in [
        "sample-workbook.xlsx",
        "grid-operations-workbook.xlsx",
        "conditional-formats-workbook.xlsx",
        "visual-conditional-workbook.xlsx",
        "charts-workbook.xlsx",
        "objects-workbook.xlsx",
        "pivot-style-compat.xlsx",
    ] {
        let bytes = std::fs::read(format!("{directory}/{name}")).unwrap();
        let mut old = read_xlsx(&bytes).unwrap();
        for (index, sheet) in old.sheets.iter_mut().enumerate() {
            if name.starts_with("grid") {
                read_across_rows(sheet, index);
            }
        }
        for index in 0..old.sheets.len() {
            let count = old.sheets[index].rows.len();
            for (least, step) in (0..9).map(|step| (if step % 3 == 0 { 0 } else { 100 }, step)) {
                let options = LayoutOptions {
                    min_row_count: least,
                    min_column_count: least / 4,
                    ..Default::default()
                };
                let mut new = old.clone();
                let styles = new.styles.cell_formats.len() as u32;
                let format = new.styles.cell_formats.first().cloned();
                new.styles.cell_formats.extend(format.map(|mut format| {
                    format.alignment.wrap_text = true;
                    format
                }));
                let sheet = &mut new.sheets[index];
                for at in [count / 3, count / 2, count.saturating_sub(1)] {
                    let Some(row) = sheet.rows.get_mut(at) else {
                        continue;
                    };
                    match step {
                        0 => row.cells.clear(),
                        1 => row
                            .cells
                            .iter_mut()
                            .for_each(|cell| cell.style_index = Some(styles)),
                        2 => row.cells.iter_mut().for_each(|cell| {
                            cell.value = CellValue::Text("A longer text than before".into())
                        }),
                        3 => drop(sheet.rows.remove(at)),
                        4 => {
                            row.custom_format = true;
                            row.style_index = Some(styles);
                        }
                        5 => row.height_points = Some(77.0),
                        6 => {
                            row.height_points = Some(7.3);
                            row.custom_height = true;
                        }
                        7 => row.hidden = !row.hidden,
                        // Wrapped now, and as high as its lines.
                        _ => row.cells.iter_mut().for_each(|cell| {
                            cell.style_index = Some(styles);
                            cell.value =
                                CellValue::Text("Many words, one after another ".repeat(9));
                        }),
                    }
                }
                let mut layout = layout_workbook_sheet(&old, index, &options).unwrap();
                for (from, to) in [(&old, &new), (&new, &old)] {
                    let full = layout_workbook_sheet(to, index, &options).unwrap();
                    let was = layout.rows.clone();
                    if relayout_changes(&mut layout, from, to, index, &options) {
                        assert!(layout == full, "{name} sheet {index} edit {step}");
                        updated += 1;
                        resized += usize::from(layout.rows != was);
                    } else {
                        layout = full;
                        refused += 1;
                    }
                }
            }
        }
    }
    assert!(
        updated > 40 && refused > 20 && resized > 20,
        "{updated} {refused} {resized}"
    );
}

/// Formatting whole columns, and taking it back: only their cells are laid
/// out again, and the layout is what a full one gives.
#[test]
fn restyled_columns_give_the_whole_layout() {
    let options = LayoutOptions::default();
    let directory = concat!(env!("CARGO_MANIFEST_DIR"), "/../../public/fixtures");
    let (mut updated, mut refused, mut restored) = (0, 0, 0);
    for name in [
        "sample-workbook.xlsx",
        "grid-operations-workbook.xlsx",
        "conditional-formats-workbook.xlsx",
        "charts-workbook.xlsx",
        "objects-workbook.xlsx",
        "pivot-style-compat.xlsx",
    ] {
        let mut before = read_xlsx(&std::fs::read(format!("{directory}/{name}")).unwrap()).unwrap();
        // Bold, wrapped, centred across and struck through.
        let plain = before.styles.cell_formats.len() as u32;
        for change in 0..4 {
            let mut format = before
                .styles
                .cell_formats
                .first()
                .cloned()
                .unwrap_or_default();
            let mut font = before.styles.fonts.first().cloned().unwrap_or_default();
            match change {
                0 => font.bold = true,
                1 => format.alignment.wrap_text = true,
                2 => {
                    format.alignment.horizontal =
                        jade_xlsx_reader::HorizontalAlignment::CenterContinuous
                }
                _ => font.strike = true,
            }
            format.font_index = Some(before.styles.fonts.len() as u32);
            format.apply_font = Some(true);
            before.styles.fonts.push(font);
            before.styles.cell_formats.push(format);
        }
        for index in 0..before.sheets.len() {
            for (column, change) in (0..8).flat_map(|column| (0..4).map(move |c| (column, c))) {
                let mut after = before.clone();
                let sheet = &mut after.sheets[index];
                let style = Some(plain + change);
                for cell in sheet.rows.iter_mut().flat_map(|row| &mut row.cells) {
                    if cell.reference.column == column {
                        cell.style_index = style;
                    }
                }
                // The column's own format, as formatting a whole one gives it.
                match sheet
                    .columns
                    .iter_mut()
                    .find(|span| (span.first..=span.last).contains(&column))
                {
                    Some(span) if span.first == span.last => span.style_index = style,
                    Some(_) => {}
                    None => sheet.columns.push(jade_xlsx_reader::ColumnSpan {
                        first: column,
                        last: column,
                        width_chars: None,
                        custom_width: false,
                        hidden: false,
                        style_index: style,
                    }),
                }
                let mut layout = layout_workbook_sheet(&before, index, &options).unwrap();
                let (first, mut displaced) = (layout.clone(), None);
                relayout_changes_keeping(
                    &mut layout,
                    &before,
                    &after,
                    index,
                    &options,
                    &mut displaced,
                );
                if let Some(mut kept) = displaced {
                    // Back and forward again without laying anything out.
                    let second = layout.clone();
                    for expected in [&first, &second, &first] {
                        kept.swap(&mut layout);
                        assert!(
                            &layout == expected,
                            "{name} {index} column {column} {change}"
                        );
                        restored += 1;
                    }
                }
                layout = first;
                for (from, to) in [(&before, &after), (&after, &before)] {
                    let full = layout_workbook_sheet(to, index, &options).unwrap();
                    if relayout_changes(&mut layout, from, to, index, &options) {
                        assert!(layout == full, "{name} {index} column {column} {change}");
                        updated += 1;
                    } else {
                        layout = full;
                        refused += 1;
                    }
                }
            }
        }
    }
    assert!(updated > 60 && refused > 20, "{updated} {refused}");
    assert!(restored > 60, "{restored}");
}

/// Changing column widths, and taking that back: only what the widths place
/// is laid out again, and the layout is what a full one gives.
#[test]
fn resized_columns_give_the_whole_layout() {
    let options = LayoutOptions::default();
    let directory = concat!(env!("CARGO_MANIFEST_DIR"), "/../../public/fixtures");
    let (mut updated, mut refused) = (0, 0);
    for name in [
        "sample-workbook.xlsx",
        "grid-operations-workbook.xlsx",
        "conditional-formats-workbook.xlsx",
        "objects-workbook.xlsx",
        "pivot-style-compat.xlsx",
    ] {
        let before = read_xlsx(&std::fs::read(format!("{directory}/{name}")).unwrap()).unwrap();
        for index in 0..before.sheets.len() {
            for (column, width) in (0..8).flat_map(|at| [0.5, 3.0, 40.0].map(|width| (at, width))) {
                let mut after = before.clone();
                let columns = &mut after.sheets[index].columns;
                match columns
                    .iter_mut()
                    .find(|span| (span.first..=span.last).contains(&column))
                {
                    Some(span) => span.width_chars = Some(width),
                    None => columns.push(jade_xlsx_reader::ColumnSpan {
                        first: column,
                        last: column,
                        width_chars: Some(width),
                        custom_width: true,
                        hidden: false,
                        style_index: None,
                    }),
                }
                columns.sort_by_key(|span| span.first);
                let label = format!("{name} {index} column {column} width {width}");
                let first = layout_workbook_sheet(&before, index, &options).unwrap();
                let full = layout_workbook_sheet(&after, index, &options).unwrap();
                let (mut layout, mut displaced) = (first.clone(), None);
                if !relayout_changes_keeping(
                    &mut layout,
                    &before,
                    &after,
                    index,
                    &options,
                    &mut displaced,
                ) {
                    assert!(layout == first, "left alone: {label}");
                    refused += 1;
                    continue;
                }
                assert!(layout == full, "{label}");
                let mut kept = displaced.expect("what the widths replaced");
                for expected in [&first, &full] {
                    kept.swap(&mut layout);
                    assert!(&layout == expected, "back and forward: {label}");
                }
                updated += 1;
            }
        }
    }
    assert!(updated > 60, "{updated} updated, {refused} refused");
}

#[test]
fn a_note_is_placed_without_laying_out_the_cells() {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../public/fixtures/sample-workbook.xlsx"
    );
    let before = read_xlsx(&std::fs::read(path).unwrap()).unwrap();
    let options = LayoutOptions::default();
    let mut after = before.clone();
    after.sheets[0]
        .comments
        .push(jade_xlsx_reader::model::CellComment {
            reference: CellRef::parse("C4").unwrap(),
            author: Some("me".into()),
            text: "hi".into(),
        });
    let mut layout = layout_workbook_sheet(&before, 0, &options).unwrap();
    for (from, to) in [(&before, &after), (&after, &before)] {
        assert!(relayout_changes(&mut layout, from, to, 0, &options));
        assert!(layout == layout_workbook_sheet(to, 0, &options).unwrap());
    }
}

/// Putting a filter on a list or a table, choosing in it, and taking it off:
/// only the rows with its buttons are laid out again.
#[test]
fn changed_filters_give_the_whole_layout() {
    use jade_xlsx_reader::auto_filter::{AutoFilter, FilterColumn, FilterCriterion};
    let options = LayoutOptions::default();
    let directory = concat!(env!("CARGO_MANIFEST_DIR"), "/../../public/fixtures");
    let filter_on = |reference: CellRange, chosen: bool| AutoFilter {
        reference: Some(reference),
        columns: chosen
            .then(|| FilterColumn {
                column_id: 0,
                hidden_button: false,
                show_button: true,
                criterion: Some(FilterCriterion {
                    kind: "filters".into(),
                    attributes: Default::default(),
                    children: Vec::new(),
                }),
            })
            .into_iter()
            .collect(),
        issues: Vec::new(),
    };
    let (mut updated, mut refused, mut of_tables) = (0, 0, 0);
    for name in [
        "sample-workbook.xlsx",
        "grid-operations-workbook.xlsx",
        "conditional-formats-workbook.xlsx",
        "objects-workbook.xlsx",
        "filtered-subtotal-workbook.xlsx",
        "clipboard-workbook.xlsx",
    ] {
        let mut plain = read_xlsx(&std::fs::read(format!("{directory}/{name}")).unwrap()).unwrap();
        for sheet in &mut plain.sheets {
            sheet.auto_filter = None;
            sheet.filter_mode = None;
        }
        for index in 0..plain.sheets.len() {
            let mut books = vec![plain.clone()];
            for (row, columns, chosen) in [(0, 2, false), (0, 2, true), (1, 4, true), (3, 1, false)]
            {
                let mut book = plain.clone();
                let range = CellRange {
                    start: CellRef::new(0, row),
                    end: CellRef::new(columns, row + 6),
                };
                book.sheets[index].auto_filter = Some(filter_on(range, chosen));
                book.sheets[index].filter_mode = chosen.then_some(true);
                // The name the list is kept under comes with it.
                book.defined_names.push(jade_xlsx_reader::DefinedName {
                    name: "_xlnm._FilterDatabase".into(),
                    formula: "A1:C7".into(),
                    local_sheet_index: Some(index),
                    hidden: true,
                });
                books.push(book);
            }
            let tables = plain.sheets[index].tables.len();
            if tables > 0 {
                let mut book = plain.clone();
                for table in &mut book.sheets[index].tables {
                    table.auto_filter = table.filter.is_none();
                    table.filter = match table.filter {
                        Some(_) => None,
                        None => Some(filter_on(table.reference, true)),
                    };
                }
                books.push(book);
            }
            // A choice hides rows.
            let mut book = books[2].clone();
            if let Some(row) = book.sheets[index].rows.get_mut(2) {
                row.hidden = true;
            }
            books.push(book);
            let layouts: Vec<_> = books
                .iter()
                .map(|book| layout_workbook_sheet(book, index, &options).unwrap())
                .collect();
            for from in 0..books.len() {
                for to in (0..books.len()).filter(|to| *to != from) {
                    let mut layout = layouts[from].clone();
                    if relayout_changes(&mut layout, &books[from], &books[to], index, &options) {
                        assert!(layout == layouts[to], "{name} {index} from {from} to {to}");
                        updated += 1;
                        of_tables += usize::from(tables > 0 && (from == 5 || to == 5));
                    } else {
                        assert!(layout == layouts[from], "left alone: {name} {index}");
                        refused += 1;
                    }
                }
            }
        }
    }
    assert!(updated > 60, "{updated} updated, {refused} refused");
    assert!(of_tables > 0, "a table's filter changed");
}

/// `sheet` with `count` rows (or columns) put in before `at`, or taken out
/// from there on, as the writer leaves it.
fn shifted(sheet: &Sheet, rows: bool, at: u32, count: u32, inserted: bool) -> Sheet {
    let index = |index: u32| match (index < at, inserted) {
        (true, _) => Some(index),
        (false, true) => Some(index + count),
        (false, false) => (index >= at + count).then(|| index - count),
    };
    let cell = |from: CellRef| {
        Some(match rows {
            true => CellRef::new(from.column, index(from.row)?),
            false => CellRef::new(index(from.column)?, from.row),
        })
    };
    let mut sheet = sheet.clone();
    sheet.rows.retain_mut(|row| {
        row.cells.retain_mut(|one| match cell(one.reference) {
            Some(to) => {
                one.reference = to;
                true
            }
            None => false,
        });
        let to = if rows {
            index(row.index)
        } else {
            Some(row.index)
        };
        row.index = to.unwrap_or(row.index);
        to.is_some()
    });
    if !rows {
        // One span a column, moved with it.
        let spans = std::mem::take(&mut sheet.columns);
        for span in spans {
            for column in span.first..=span.last.min(60) {
                if let Some(to) = index(column) {
                    sheet.columns.push(jade_xlsx_reader::ColumnSpan {
                        first: to,
                        last: to,
                        ..span.clone()
                    });
                }
            }
        }
    }
    sheet.rich_text = std::mem::take(&mut sheet.rich_text)
        .into_iter()
        .filter_map(|(at, runs)| Some((cell(at)?, runs)))
        .collect();
    sheet.phonetic_readings.clear();
    sheet
        .comments
        .retain_mut(|note| match cell(note.reference) {
            Some(to) => {
                note.reference = to;
                true
            }
            None => false,
        });
    if let Some(range) = sheet
        .auto_filter
        .as_mut()
        .and_then(|f| f.reference.as_mut())
    {
        if let (Some(start), Some(end)) = (cell(range.start), cell(range.end)) {
            (range.start, range.end) = (start, end);
        }
    }
    sheet
}

/// Rows and columns inserted and deleted: what is past them moves, and what
/// is next to them is laid out again.
#[test]
fn inserted_and_deleted_rows_and_columns_give_the_whole_layout() {
    let options = LayoutOptions::default();
    let directory = concat!(env!("CARGO_MANIFEST_DIR"), "/../../public/fixtures");
    let (mut updated, mut refused) = ([[0; 2]; 2], 0);
    let mut books: Vec<(String, jade_xlsx_reader::Workbook)> = [
        "sample-workbook.xlsx",
        "grid-operations-workbook.xlsx",
        "clipboard-workbook.xlsx",
        "filtered-subtotal-workbook.xlsx",
        "objects-workbook.xlsx",
    ]
    .iter()
    .map(|name| {
        let bytes = std::fs::read(format!("{directory}/{name}")).unwrap();
        (name.to_string(), read_xlsx(&bytes).unwrap())
    })
    .collect();
    // The same without what has a sheet laid out in full, and with text that
    // spills over as many columns as are free.
    for (name, book) in books.clone() {
        let mut plain = book;
        for sheet in &mut plain.sheets {
            sheet.merges.clear();
            sheet.shapes.clear();
            sheet.tables.clear();
            sheet.conditional_formats.clear();
            sheet.sparkline_groups.clear();
            sheet.ignored_errors.clear();
            for (at, row) in sheet.rows.iter_mut().enumerate() {
                let position = at % row.cells.len().max(1);
                if let Some(cell) = row.cells.get_mut(position) {
                    cell.value = CellValue::Text("spills over what is next to it ".repeat(3));
                    cell.formula = None;
                }
                if at % 3 == 0 && row.cells.len() > 2 {
                    row.cells.remove(1);
                }
            }
        }
        books.push((format!("plain {name}"), plain));
    }
    for (name, before) in &books {
        for index in 0..before.sheets.len() {
            let first = layout_workbook_sheet(before, index, &options).unwrap();
            for (rows, at, count, inserted) in [true, false]
                .into_iter()
                .flat_map(|rows| [0, 1, 2, 3, 5].map(|at| (rows, at)))
                .flat_map(|(rows, at)| [1, 2].map(|count| (rows, at, count)))
                .flat_map(|(rows, at, count)| [true, false].map(|i| (rows, at, count, i)))
            {
                let mut after = before.clone();
                after.sheets[index] = shifted(&before.sheets[index], rows, at, count, inserted);
                let label = format!("{name} {index} rows {rows} at {at} {count} {inserted}");
                let full = layout_workbook_sheet(&after, index, &options).unwrap();
                let (mut layout, mut displaced) = (first.clone(), None);
                let relaid = relayout_changes_keeping(
                    &mut layout,
                    before,
                    &after,
                    index,
                    &options,
                    &mut displaced,
                );
                if !relaid {
                    assert!(layout == first, "left alone: {label}");
                    refused += 1;
                    continue;
                }
                assert!(layout == full, "{label}");
                let Some(mut kept) = displaced else {
                    continue;
                };
                for expected in [&first, &full, &first] {
                    kept.swap(&mut layout);
                    assert!(&layout == expected, "back and forward: {label}");
                    for cell in &expected.cells {
                        assert_eq!(layout.cell(cell.reference), Some(cell), "found: {label}");
                    }
                }
                updated[usize::from(rows)][usize::from(inserted)] += 1;
            }
        }
    }
    println!("{updated:?} updated, {refused} refused");
    assert!(
        updated.iter().flatten().all(|count| *count > 20),
        "{updated:?} updated, {refused} refused"
    );
}
