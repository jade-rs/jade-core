//! Making cells look different from a caller with no window.

use jade_xlsx_headless_api::CellInput;
use jade_xlsx_headless_editor::{effective_style, FormatChange, HeadlessWorkbook};
use jade_xlsx_reader::{CellRef, HorizontalAlignment};
use std::path::PathBuf;

const SHEET: &str = "売上サマリ";

fn open() -> HeadlessWorkbook {
    let path = PathBuf::from(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../public/fixtures/sample-workbook.xlsx"
    ));
    let bytes = std::fs::read(&path).unwrap_or_else(|error| panic!("{}: {error}", path.display()));
    HeadlessWorkbook::open(&bytes).expect("open")
}

fn font_of(workbook: &HeadlessWorkbook, reference: &str) -> jade_xlsx_reader::Font {
    let sheet = &workbook.workbook().sheets[0];
    let at = CellRef::parse(reference).expect("reference");
    let index = effective_style(sheet, at);
    let styles = &workbook.workbook().styles;
    let format = styles.cell_format(Some(index)).expect("format");
    styles.font(format).cloned().unwrap_or_default()
}

fn bold() -> FormatChange {
    FormatChange {
        bold: Some(true),
        ..FormatChange::default()
    }
}

#[test]
fn bold_makes_the_cells_bold_and_keeps_their_values_and_number_formats() {
    let mut workbook = open();
    assert!(!font_of(&workbook, "B4").bold);

    let summary = workbook
        .set_format(SHEET, "B4:B5", &bold())
        .expect("format");

    assert_eq!(summary.range, "B4:B5");
    assert_eq!(summary.cells, vec!["B4", "B5"]);
    // B4 and B5 share a style, so one xf covers both.
    assert_eq!(summary.styles_added, 1);
    assert!(font_of(&workbook, "B4").bold);
    assert!(font_of(&workbook, "B5").bold);
    // The yen format and the value are as they were.
    let b4 = workbook.cell(SHEET, "B4").expect("cell");
    assert_eq!(b4.display, "¥12,850,000");
    assert_eq!(b4.number, Some(12_850_000.0));
    // And the formula that sums them still sums them.
    assert_eq!(
        workbook.cell(SHEET, "B7").expect("cell").display,
        "¥28,400,000"
    );
}

#[test]
fn the_same_look_is_reused_and_undo_takes_the_whole_change_back() {
    let mut workbook = open();
    let first = workbook
        .set_format(SHEET, "B4:B4", &bold())
        .expect("format");
    assert_eq!(first.styles_added, 1);
    let second = workbook
        .set_format(SHEET, "B5:B5", &bold())
        .expect("format");
    assert_eq!(second.styles_added, 0);
    assert!(font_of(&workbook, "B5").bold);

    assert!(workbook.undo().expect("undo"));
    assert!(!font_of(&workbook, "B5").bold);
    assert!(font_of(&workbook, "B4").bold);
    assert!(workbook.undo().expect("undo"));
    assert!(!font_of(&workbook, "B4").bold);
}

#[test]
fn a_range_with_several_looks_derives_one_style_per_look() {
    let mut workbook = open();
    // A4 is a plain label (style 3), B4:C4 currency (style 4), D4 a formula
    // in currency (style 4): two bases, two new xfs.
    let summary = workbook
        .set_format(SHEET, "A4:D4", &bold())
        .expect("format");
    assert_eq!(summary.styles_added, 2);
    for reference in ["A4", "B4", "C4", "D4"] {
        assert!(font_of(&workbook, reference).bold, "{reference}");
    }
    assert_eq!(workbook.cell(SHEET, "A4").expect("cell").display, "横浜");
    assert_eq!(
        workbook.cell(SHEET, "D4").expect("cell").display,
        "¥28,080,000"
    );
    assert_eq!(
        workbook.cell(SHEET, "D4").expect("cell").formula.as_deref(),
        Some("SUM(B4:C4)")
    );
}

#[test]
fn a_number_format_changes_what_a_cell_shows() {
    let mut workbook = open();
    workbook
        .set_cells(SHEET, &[("F1".to_string(), CellInput::Number(0.256))])
        .expect("set");
    let change = FormatChange {
        number_format: Some("0.0%".to_string()),
        ..FormatChange::default()
    };
    workbook
        .set_format(SHEET, "F1:F1", &change)
        .expect("format");
    assert_eq!(workbook.cell(SHEET, "F1").expect("cell").display, "25.6%");

    // Cells the sheet does not have yet can be formatted too: they come
    // into being empty, and show the format once a value arrives.
    workbook
        .set_format(SHEET, "F2:F2", &change)
        .expect("format");
    workbook
        .set_cells(SHEET, &[("F2".to_string(), CellInput::Number(1.0))])
        .expect("set");
    assert_eq!(workbook.cell(SHEET, "F2").expect("cell").display, "100.0%");
}

#[test]
fn alignment_and_fill_land_on_the_cell() {
    let mut workbook = open();
    let change = FormatChange {
        horizontal: Some(HorizontalAlignment::Center),
        fill_color: Some("FFC000".to_string()),
        ..FormatChange::default()
    };
    workbook
        .set_format(SHEET, "A4:A4", &change)
        .expect("format");
    let sheet = &workbook.workbook().sheets[0];
    let styles = &workbook.workbook().styles;
    let format = styles
        .cell_format(Some(effective_style(
            sheet,
            CellRef::parse("A4").expect("A4"),
        )))
        .expect("format");
    assert_eq!(format.alignment.horizontal, HorizontalAlignment::Center);
    let fill = styles.fill(format).expect("fill");
    assert_eq!(fill.pattern.as_deref(), Some("solid"));
    assert_eq!(
        fill.foreground,
        Some(jade_xlsx_reader::Color::Argb([0xFF, 0xFF, 0xC0, 0x00]))
    );
    // The label's border (style 3) is still there.
    assert_eq!(format.border_index, Some(1));
}

#[test]
fn a_change_that_names_nothing_and_a_bad_colour_are_the_callers_mistake() {
    let mut workbook = open();
    let nothing = workbook
        .set_format(SHEET, "B4:B4", &FormatChange::default())
        .expect_err("nothing to change");
    assert!(nothing.is_invalid_input());
    let bad = FormatChange {
        font_color: Some("red".to_string()),
        ..FormatChange::default()
    };
    let error = workbook
        .set_format(SHEET, "B4:B4", &bad)
        .expect_err("bad colour");
    assert!(error.is_invalid_input(), "{error}");
    assert!(!workbook.can_undo());
}

/// A theme colour stays a theme reference (with its tint), so it follows
/// the workbook's theme as Excel's does.
#[test]
fn theme_colours_are_kept_as_theme_references() {
    let mut workbook = open();
    let change = FormatChange {
        font_color: Some("theme:4:0.39997558519241921".to_string()),
        fill_color: Some("theme:5".to_string()),
        ..FormatChange::default()
    };
    workbook
        .set_format(SHEET, "B4:B4", &change)
        .expect("format");
    let reopened = HeadlessWorkbook::open(workbook.bytes()).expect("reopen");
    let font = font_of(&reopened, "B4");
    assert!(
        matches!(
            font.color,
            Some(jade_xlsx_reader::Color::Theme { index: 4, tint, .. }) if (tint - 0.4).abs() < 0.001
        ),
        "{:?}",
        font.color
    );
    let sheet = &reopened.workbook().sheets[0];
    let styles = &reopened.workbook().styles;
    let format = styles
        .cell_format(Some(effective_style(
            sheet,
            CellRef::parse("B4").expect("B4"),
        )))
        .expect("format");
    let fill = styles.fill(format).expect("fill");
    assert!(
        matches!(
            fill.foreground,
            Some(jade_xlsx_reader::Color::Theme { index: 5, .. })
        ),
        "{:?}",
        fill.foreground
    );
    for bad in ["theme:12", "theme:x", "theme:4:2"] {
        let change = FormatChange {
            font_color: Some(bad.to_string()),
            ..FormatChange::default()
        };
        assert!(
            workbook.set_format(SHEET, "B5:B5", &change).is_err(),
            "{bad}"
        );
    }
}

/// A format change alone is taken in place (these builds check it against
/// reading the written package), names the cells a view lays out again, and
/// undoes in place; no value moved, so no calculation is asked for.
#[test]
fn a_format_change_reports_its_cells_and_undoes_in_place() {
    let mut workbook = open();
    workbook.recalculate().expect("current values");
    workbook.take_typed_changes();
    let (bytes, model) = (workbook.bytes().to_vec(), workbook.workbook().clone());

    // B4 holds a value; Z90 is neither a cell nor in a row the sheet has.
    for reference in ["B4", "Z90"] {
        workbook.set_format(SHEET, reference, &bold()).expect("set");
        assert!(font_of(&workbook, reference).bold);
        assert!(!workbook.workbook().full_calculation_on_load);
        assert_eq!(
            workbook.take_typed_changes(),
            Some(vec![(0, CellRef::parse(reference).expect("reference"))])
        );
    }
    for _ in 0..2 {
        assert!(workbook.undo().expect("undo"));
        assert!(workbook.take_typed_changes().is_some());
    }
    assert_eq!(workbook.bytes(), bytes);
    assert_eq!(workbook.workbook(), &model);
    assert!(workbook.redo().expect("redo"));
    assert!(font_of(&workbook, "B4").bold);
}

/// A view lays out again only the rows a format change names, and gets what
/// laying the whole sheet out gives.
#[test]
fn laying_out_the_formatted_rows_alone_gives_the_whole_layout() {
    use jade_xlsx_layout::{layout_workbook_sheet, relayout_rows, LayoutOptions};
    let options = LayoutOptions::default();
    let mut workbook = open();
    workbook.take_typed_changes();
    let changes = [
        bold(),
        FormatChange {
            fill_color: Some("FFE699".into()),
            horizontal: Some(HorizontalAlignment::Center),
            ..FormatChange::default()
        },
        FormatChange {
            number_format: Some("0.000%".into()),
            ..FormatChange::default()
        },
    ];
    let mut kept = 0;
    for change in &changes {
        for range in ["B4", "B4:D6", "A9:H9"] {
            let mut layout = layout_workbook_sheet(workbook.workbook(), 0, &options).unwrap();
            workbook.set_format(SHEET, range, change).expect("set");
            let rows = workbook
                .take_typed_changes()
                .expect("taken in place")
                .into_iter()
                .map(|(_, at)| at.row)
                .collect();
            if relayout_rows(&mut layout, workbook.workbook(), 0, &options, &rows) {
                kept += 1;
                assert!(
                    layout == layout_workbook_sheet(workbook.workbook(), 0, &options).unwrap(),
                    "{range} {change:?}"
                );
            }
        }
    }
    assert!(kept > 0, "some change keeps the rest of the layout");
}
