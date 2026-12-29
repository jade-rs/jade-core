use jade_xlsx_headless_editor::HeadlessWorkbook;

const INPUTS: &str = "Inputs";
const EXCEL: &str = "Excel";

#[test]
fn ordinal_fill_matches_windows_excel() {
    compare_autofill(include_bytes!(
        "../../../public/fixtures/windows-excel-ordinal-fill.xlsx"
    ));
}

#[test]
fn date_fill_matches_windows_excel() {
    compare_autofill(include_bytes!(
        "../../../public/fixtures/windows-excel-date-fill.xlsx"
    ));
}

#[test]
fn quarter_fill_matches_windows_excel() {
    compare_autofill(include_bytes!(
        "../../../public/fixtures/windows-excel-quarter-fill.xlsx"
    ));
}

#[test]
fn clock_series_matches_windows_excel() {
    compare_autofill(include_bytes!(
        "../../../public/fixtures/windows-excel-clock-fill.xlsx"
    ));
}

#[test]
fn text_series_matches_windows_excel() {
    compare_autofill(include_bytes!(
        "../../../public/fixtures/windows-excel-text-fill.xlsx"
    ));
}

#[test]
fn mixed_series_matches_windows_excel() {
    compare_autofill(include_bytes!(
        "../../../public/fixtures/windows-excel-mixed-fill.xlsx"
    ));
}

#[test]
fn calendar_series_matches_windows_excel_in_both_date_systems() {
    // Excel's date-time fills can store a fraction slightly below or above
    // the displayed time. Allow 0.0864 seconds when comparing the serials.
    for bytes in [
        include_bytes!("../../../public/fixtures/windows-excel-calendar-fill.xlsx").as_slice(),
        include_bytes!("../../../public/fixtures/windows-excel-calendar-1904-fill.xlsx").as_slice(),
    ] {
        compare_autofill_with_tolerance(bytes, 1e-6);
    }
}

fn compare_autofill(bytes: &[u8]) {
    compare_autofill_with_tolerance(bytes, 0.0);
}

fn compare_autofill_with_tolerance(bytes: &[u8], serial_tolerance: f64) {
    let mut workbook = HeadlessWorkbook::open(bytes).expect("open Excel capture");
    let rows = workbook.workbook().sheets[0].rows.len();
    let mut mismatches = Vec::new();
    for row in 2..=rows {
        let case = workbook.cell(INPUTS, &format!("A{row}")).unwrap().display;
        let columns = workbook.cell(INPUTS, &format!("B{row}")).unwrap().display;
        let (first_seed, last_seed) = columns.split_once(':').unwrap_or(("C", &columns));
        let seeds = first_seed.as_bytes()[0]..=last_seed.as_bytes()[0];
        workbook
            .fill(
                INPUTS,
                &format!("{first_seed}{row}:{last_seed}{row}"),
                &format!("C{row}:H{row}"),
            )
            .unwrap();
        for col in (b'C'..=b'H').filter(|col| !seeds.contains(col)) {
            let address = format!("{}{row}", char::from(col));
            let actual = workbook.cell(INPUTS, &address).unwrap();
            let expected = workbook.cell(EXCEL, &address).unwrap();
            let numbers_match = match (actual.number, expected.number) {
                (Some(actual), Some(expected)) => {
                    (actual - expected).abs()
                        <= serial_tolerance.max(2e-14 * expected.abs().max(1.0))
                }
                (actual, expected) => actual == expected,
            };
            if !numbers_match
                || actual.kind != expected.kind
                || actual.text != expected.text
                || actual.formula != expected.formula
                || actual.number_format.as_deref().unwrap_or("General")
                    != expected.number_format.as_deref().unwrap_or("General")
            {
                mismatches.push(format!(
                    "{case} {address}: JADE {:?}, Excel {:?}",
                    (
                        actual.number,
                        actual.text,
                        actual.formula,
                        actual.number_format
                    ),
                    (
                        expected.number,
                        expected.text,
                        expected.formula,
                        expected.number_format
                    )
                ));
            }
        }
    }
    assert!(mismatches.is_empty(), "{}", mismatches.join("\n"));
}
