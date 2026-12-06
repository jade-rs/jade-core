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

fn compare_autofill(bytes: &[u8]) {
    let mut workbook = HeadlessWorkbook::open(bytes).expect("open Excel capture");
    let rows = workbook.workbook().sheets[0].rows.len();
    let mut mismatches = Vec::new();
    for row in 2..=rows {
        let case = workbook.cell(INPUTS, &format!("A{row}")).unwrap().display;
        let last_seed = workbook.cell(INPUTS, &format!("B{row}")).unwrap().display;
        workbook
            .fill(
                INPUTS,
                &format!("C{row}:{last_seed}{row}"),
                &format!("C{row}:H{row}"),
            )
            .unwrap();
        for col in (last_seed.as_bytes()[0] + 1)..=b'H' {
            let address = format!("{}{row}", char::from(col));
            let actual = workbook.cell(INPUTS, &address).unwrap();
            let expected = workbook.cell(EXCEL, &address).unwrap();
            let numbers_match = match (actual.number, expected.number) {
                (Some(actual), Some(expected)) => {
                    (actual - expected).abs() <= 2e-14 * expected.abs().max(1.0)
                }
                (actual, expected) => actual == expected,
            };
            if !numbers_match
                || actual.kind != expected.kind
                || actual.text != expected.text
                || actual.number_format.as_deref().unwrap_or("General")
                    != expected.number_format.as_deref().unwrap_or("General")
            {
                mismatches.push(format!(
                    "{case} {address}: JADE {:?}, Excel {:?}",
                    (actual.number, actual.text, actual.number_format),
                    (expected.number, expected.text, expected.number_format)
                ));
            }
        }
    }
    assert!(mismatches.is_empty(), "{}", mismatches.join("\n"));
}
