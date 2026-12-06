use jade_xlsx_headless_editor::HeadlessWorkbook;

const INPUTS: &str = "Inputs";
const EXCEL: &str = "Excel";

#[test]
fn ordinal_fill_matches_windows_excel() {
    let mut workbook = HeadlessWorkbook::open(include_bytes!(
        "../../../public/fixtures/windows-excel-ordinal-fill.xlsx"
    ))
    .expect("open Excel capture");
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
            if (actual.kind, &actual.text) != (expected.kind, &expected.text) {
                mismatches.push(format!(
                    "{case} {address}: JADE {:?}, Excel {:?}",
                    actual.text, expected.text
                ));
            }
        }
    }
    assert!(mismatches.is_empty(), "{}", mismatches.join("\n"));
}
