//! Laying out only the rows typing changed gives what a full layout gives.

use jade_xlsx_layout::{conditional_format, layout_workbook_sheet, relayout_rows, LayoutOptions};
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
