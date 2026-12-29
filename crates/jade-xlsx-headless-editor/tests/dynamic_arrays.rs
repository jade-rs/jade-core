//! Dynamic arrays edit as in Excel: a typed `=SEQUENCE(3)` fills the cells
//! below it and is saved as a dynamic array; the spill grows and shrinks
//! with its inputs; typing into a spilled cell blocks the spill (`#SPILL!`)
//! until the cell is cleared again; and undo takes it all back.

use jade_xlsx_headless_api::CellInput;
use jade_xlsx_headless_editor::HeadlessWorkbook;
use jade_xlsx_reader::{CellRange, CellRef};

const SHEET: &str = "Operations";

#[test]
fn removing_a_merge_unblocks_a_dynamic_spill_in_one_history_step() {
    let mut book = book();
    book.merge_cells(SHEET, "J2:K2").unwrap();
    book.set(SHEET, "J1", CellInput::Formula("SEQUENCE(3)".into()))
        .unwrap();
    assert_eq!(column(&book, &["J1", "J2", "J3"]), ["#SPILL!", "", ""]);
    book.unmerge_cells(SHEET, "J2:K2").unwrap();
    assert_eq!(column(&book, &["J1", "J2", "J3"]), ["1", "2", "3"]);
    let saved = HeadlessWorkbook::open_for_editing(book.bytes()).unwrap();
    assert_eq!(column(&saved, &["J1", "J2", "J3"]), ["1", "2", "3"]);
    book.undo().unwrap();
    assert_eq!(column(&book, &["J1", "J2", "J3"]), ["#SPILL!", "", ""]);
    assert!(book.workbook().sheets[0].merges.contains(&range("J2:K2")));
    book.redo().unwrap();
    assert_eq!(column(&book, &["J1", "J2", "J3"]), ["1", "2", "3"]);
}

#[test]
fn entered_scalar_aggregate_keeps_array_evaluation_beside_imported_normal_formulas() {
    let mut package = jade_opc::OpcPackage::open(include_bytes!(
        "../../../public/fixtures/grid-operations-workbook.xlsx"
    ))
    .unwrap();
    package.replace("xl/worksheets/sheet1.xml", br#"<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetData><row r="1"><c r="A1" t="inlineStr"><is><t>a</t></is></c></row><row r="2"><c r="A2" t="inlineStr"><is><t>bb</t></is></c></row><row r="3"><c r="A3" t="inlineStr"><is><t>ccc</t></is></c></row><row r="5"><c r="B5" t="e"><f>SUM(LEN(A1:A3))</f><v>#VALUE!</v></c><c r="C5"><f t="array" ref="C5">SUM(LEN(A1:A3))</f><v>6</v></c></row></sheetData></worksheet>"#.to_vec());
    let mut book = HeadlessWorkbook::open_for_editing(&package.write().unwrap()).unwrap();
    book.set(SHEET, "D5", CellInput::Formula("SUM(LEN(A1:A3))".into()))
        .unwrap();
    assert_eq!(column(&book, &["B5", "C5", "D5"]), ["#VALUE!", "6", "6"]);
    assert!(book.workbook().sheets[0]
        .array_formulas
        .iter()
        .any(|array| {
            array.anchor == CellRef::parse("D5").unwrap()
                && array.kind == jade_xlsx_reader::ArrayFormulaKind::Dynamic
                && array.range == range("D5")
        }));
    book.set(SHEET, "F5", CellInput::Formula("FORMULATEXT(D5)".into()))
        .unwrap();
    assert_eq!(shown(&book, "F5"), "=SUM(LEN(A1:A3))");
    let outputs = [
        (0, CellRef::parse("B5").unwrap()),
        (0, CellRef::parse("D5").unwrap()),
    ];
    let original = vec![
        jade_xlsx_reader::CellValue::Error("#VALUE!".into()),
        jade_xlsx_reader::CellValue::Number(6.0),
    ];
    let mut probe = book.what_if().unwrap();
    for at in ["B5", "D5"] {
        probe
            .probe(
                book.workbook(),
                &[(
                    0,
                    CellRef::parse(at).unwrap(),
                    jade_xlsx_reader::CellValue::Number(99.0),
                )],
                &outputs,
            )
            .unwrap();
        assert_eq!(
            probe.probe(book.workbook(), &[], &outputs).unwrap(),
            original
        );
    }
    book.set(SHEET, "A2", CellInput::Text("four".into()))
        .unwrap();
    assert_eq!(column(&book, &["B5", "C5", "D5"]), ["#VALUE!", "8", "8"]);
    book.undo().unwrap();
    assert_eq!(shown(&book, "D5"), "6");
    book.redo().unwrap();
    let saved = book.save_bytes().unwrap();
    let mut reopened = HeadlessWorkbook::open_for_editing(&saved).unwrap();
    reopened
        .set(SHEET, "A3", CellInput::Text("x".into()))
        .unwrap();
    assert_eq!(
        column(&reopened, &["B5", "C5", "D5"]),
        ["#VALUE!", "6", "6"]
    );
}

#[test]
fn entering_nested_textsplit_and_xlookup_keeps_excel_array_evaluation() {
    let mut workbook = book();
    workbook
        .set_cells(
            SHEET,
            &[
                ("AA1".into(), CellInput::Number(10.0)),
                ("AA2".into(), CellInput::Number(20.0)),
                ("AA3".into(), CellInput::Text(":".into())),
                ("AA4".into(), CellInput::Text("/".into())),
                (
                    "AB1".into(),
                    CellInput::Formula(r#"ARRAYTOTEXT(TEXTSPLIT({"a:b";"c:d"},":"),1)"#.into()),
                ),
                (
                    "AB2".into(),
                    CellInput::Formula("ISREF(XLOOKUP({2},{1;2},AA1:AA2,-99))".into()),
                ),
                (
                    "AB3".into(),
                    CellInput::Formula("ARRAYTOTEXT(XLOOKUP(9,{1;2},{10;20},{90,91}),1)".into()),
                ),
                (
                    "AB4".into(),
                    CellInput::Formula(r#"ARRAYTOTEXT(TEXTSPLIT("a:b",":"),1)"#.into()),
                ),
                (
                    "AB5".into(),
                    CellInput::Formula("ISREF(XLOOKUP(2,{1;2},AA1:AA2,-99))".into()),
                ),
                (
                    "AB6".into(),
                    CellInput::Formula(r#"ARRAYTOTEXT(TEXTSPLIT("a:b",AA3:AA4),1)"#.into()),
                ),
                (
                    "AB7".into(),
                    CellInput::Formula(r#"ARRAYTOTEXT(TEXTSPLIT("a:b",{":","/"}),1)"#.into()),
                ),
            ],
        )
        .unwrap();

    let bytes = workbook.save_bytes().unwrap();
    let saved = HeadlessWorkbook::open_for_editing(&bytes).unwrap();
    let sheet = &saved.workbook().sheets[0];
    for address in ["AB1", "AB2", "AB3", "AB6"] {
        let at = CellRef::parse(address).unwrap();
        assert!(sheet.array_formulas.iter().any(|formula| {
            formula.anchor == at
                && formula.range == range(address)
                && formula.kind == jade_xlsx_reader::ArrayFormulaKind::Dynamic
        }));
    }
    for address in ["AB4", "AB5", "AB7"] {
        let at = CellRef::parse(address).unwrap();
        assert!(!sheet
            .array_formulas
            .iter()
            .any(|formula| formula.anchor == at));
    }
    assert_eq!(
        column(&saved, &["AB1", "AB2", "AB3", "AB4", "AB5", "AB6", "AB7"]),
        [
            r#"{"a";"c"}"#,
            "FALSE",
            "{90,91}",
            r#"{"a","b"}"#,
            "TRUE",
            r#"{"a","b"}"#,
            r#"{"a","b"}"#,
        ]
    );
}

fn book() -> HeadlessWorkbook {
    HeadlessWorkbook::open_for_editing(include_bytes!(
        "../../../public/fixtures/grid-operations-workbook.xlsx"
    ))
    .unwrap()
}

fn shown(book: &HeadlessWorkbook, reference: &str) -> String {
    book.cell(SHEET, reference).unwrap().display
}

fn column(book: &HeadlessWorkbook, cells: &[&str]) -> Vec<String> {
    cells.iter().map(|cell| shown(book, cell)).collect()
}

fn array_ranges(book: &HeadlessWorkbook) -> Vec<(CellRef, CellRange)> {
    let workbook = jade_xlsx_reader::read_xlsx(book.bytes()).unwrap();
    let sheet = workbook
        .sheets
        .iter()
        .find(|sheet| sheet.name == SHEET)
        .unwrap();
    sheet
        .array_formulas
        .iter()
        .map(|array| (array.anchor, array.range))
        .collect()
}

fn range(reference: &str) -> CellRange {
    CellRange::parse(reference).unwrap()
}

#[test]
fn entered_index_vector_selections_save_scalar_and_spill_modes() {
    let mut workbook = book();
    let formulas = [
        ("J1", "TYPE(HOUR(INDEX({2;3},1)))"),
        ("J2", "TYPE(MINUTE(INDEX({2;3},1)))"),
        ("J3", "TYPE(SECOND(INDEX({2;3},1)))"),
        ("J4", "TYPE(HOUR(INDEX({2,3},1)))"),
        ("J5", "TYPE(HOUR({2}))"),
        ("J7", "INDEX({2;3},0)"),
    ];
    workbook
        .set_cells(
            SHEET,
            &formulas
                .map(|(address, formula)| (address.into(), CellInput::Formula(formula.into()))),
        )
        .unwrap();
    let saved = workbook.export_bytes().unwrap();
    let reopened = HeadlessWorkbook::open_for_editing(&saved).unwrap();
    assert_eq!(
        column(&reopened, &["J1", "J2", "J3", "J4", "J5", "J7", "J8"]),
        ["1", "1", "1", "1", "64", "2", "3"]
    );
    assert_eq!(
        array_ranges(&reopened),
        [(CellRef::parse("J7").unwrap(), range("J7:J8"))]
    );
}

#[test]
fn entered_indirect_retains_ordinary_intersection_and_actual_spills() {
    const CASES: &str = "Cases";
    let mut workbook = HeadlessWorkbook::open(include_bytes!(
        "../../../public/fixtures/windows-excel-indirect-reference-arguments.xlsx"
    ))
    .unwrap();
    workbook
        .set_defined_name(&jade_xlsx_reader::DefinedName {
            name: "F1048577".into(),
            formula: "Cases!$F$9:$F$10".into(),
            local_sheet_index: None,
            hidden: false,
        })
        .unwrap();
    let ordinary_rows = [100, 104, 116, 117, 118, 120, 121];
    let mut edits: Vec<_> = ordinary_rows
        .iter()
        .map(|row| {
            let formula = workbook
                .cell(CASES, &format!("B{row}"))
                .unwrap()
                .formula
                .unwrap();
            (format!("C{row}"), CellInput::Formula(formula))
        })
        .collect();
    edits.extend(
        [
            ("J1", "INDIRECT(\"F9:F10\")"),
            ("J4", "ROW(INDIRECT(\"F9:F10\"))"),
            ("J7", "SUM(INDIRECT(\"F9:F10\"))"),
            ("J10", "SUM(INDIRECT(IF(F119:F120,\"F10\",\"F9\")))"),
            ("J12", "SUM(INDIRECT(@F115:F116))"),
            ("J16", "ROW(INDIRECT(\"F1048577\"))"),
        ]
        .map(|(address, formula)| (address.into(), CellInput::Formula(formula.into()))),
    );
    workbook.set_cells(CASES, &edits).unwrap();

    let saved = workbook.export_bytes().unwrap();
    let reopened = HeadlessWorkbook::open_for_editing(&saved).unwrap();
    for row in ordinary_rows {
        let expected = reopened.cell(CASES, &format!("B{row}")).unwrap();
        let actual = reopened.cell(CASES, &format!("C{row}")).unwrap();
        assert_eq!(
            (actual.kind, actual.number, actual.text),
            (expected.kind, expected.number, expected.text),
            "C{row}"
        );
    }
    for (address, expected) in [
        ("J1", "8"),
        ("J2", "2"),
        ("J4", "9"),
        ("J5", "10"),
        ("J7", "10"),
        ("J10", "2"),
        ("J12", "#VALUE!"),
        ("J16", "9"),
        ("J17", "10"),
    ] {
        assert_eq!(reopened.cell(CASES, address).unwrap().display, expected);
    }
    let explicit_intersection = reopened.cell(CASES, "J12").unwrap().formula.unwrap();
    assert!(explicit_intersection.contains('@') || explicit_intersection.contains("SINGLE("));
    let ranges: Vec<_> = reopened.workbook().sheets[0]
        .array_formulas
        .iter()
        .map(|array| (array.anchor, array.range))
        .collect();
    assert_eq!(
        ranges,
        [
            ("J1", "J1:J2"),
            ("J4", "J4:J5"),
            ("J10", "J10"),
            ("J16", "J16:J17"),
        ]
        .map(|(anchor, cells)| (CellRef::parse(anchor).unwrap(), range(cells)))
    );
}

#[test]
fn a_typed_spill_fills_its_cells_and_is_saved_as_one() {
    let mut book = book();
    book.set(SHEET, "J1", CellInput::Formula("SEQUENCE(3)".into()))
        .unwrap();
    assert_eq!(
        column(&book, &["J1", "J2", "J3", "J4"]),
        ["1", "2", "3", ""]
    );
    assert_eq!(
        array_ranges(&book),
        [(CellRef::parse("J1").unwrap(), range("J1:J3"))]
    );
    // Reopened, the spill is still there and still the formula's.
    let reopened = HeadlessWorkbook::open_for_editing(book.bytes()).unwrap();
    assert_eq!(column(&reopened, &["J1", "J2", "J3"]), ["1", "2", "3"]);
    assert_eq!(reopened.bytes(), book.bytes(), "reopening changed the file");

    // One undo takes the formula and its spill back.
    assert!(book.undo().unwrap());
    assert_eq!(column(&book, &["J1", "J2", "J3"]), ["", "", ""]);
}

#[test]
fn a_spill_grows_and_shrinks_with_its_input() {
    let mut book = book();
    book.set(SHEET, "K1", CellInput::Number(5.0)).unwrap();
    book.set(SHEET, "J1", CellInput::Formula("SEQUENCE(K1)".into()))
        .unwrap();
    assert_eq!(
        column(&book, &["J1", "J2", "J3", "J4", "J5", "J6"]),
        ["1", "2", "3", "4", "5", ""]
    );
    book.set(SHEET, "K1", CellInput::Number(2.0)).unwrap();
    assert_eq!(
        column(&book, &["J1", "J2", "J3", "J4", "J5"]),
        ["1", "2", "", "", ""]
    );
    assert_eq!(
        array_ranges(&book),
        [(CellRef::parse("J1").unwrap(), range("J1:J2"))]
    );
}

#[test]
fn typing_into_a_spill_blocks_it_until_the_cell_is_cleared() {
    let mut book = book();
    book.set(SHEET, "J1", CellInput::Formula("SEQUENCE(3)".into()))
        .unwrap();
    book.set(SHEET, "J2", CellInput::Text("x".into())).unwrap();
    assert_eq!(column(&book, &["J1", "J2", "J3"]), ["#SPILL!", "x", ""]);
    book.set(SHEET, "J2", CellInput::Blank).unwrap();
    assert_eq!(column(&book, &["J1", "J2", "J3"]), ["1", "2", "3"]);
}

#[test]
fn unrepresentable_dynamic_metadata_rejects_typing_without_changes() {
    let mut package = jade_opc::OpcPackage::open(include_bytes!(
        "../../../public/fixtures/grid-operations-workbook.xlsx"
    ))
    .unwrap();
    let metadata = r#"<metadata xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><metadataTypes count="0"/><metadataTypes count="0"/></metadata>"#;
    package.replace("xl/metadata.xml", metadata.as_bytes().to_vec());
    let rels = package.part_str("xl/_rels/workbook.xml.rels").unwrap().unwrap().replace("</Relationships>", r#"<Relationship Id="rId900" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/sheetMetadata" Target="metadata.xml"/></Relationships>"#);
    package.replace("xl/_rels/workbook.xml.rels", rels.into_bytes());
    let mut book = HeadlessWorkbook::open_for_editing(&package.write().unwrap()).unwrap();
    let before_bytes = book.bytes().to_vec();
    let before_model = book.workbook().clone();
    let result = book.set(SHEET, "J5", CellInput::Formula("SEQUENCE(3)".into()));
    assert!(
        matches!(
            &result,
            Err(jade_xlsx_headless_editor::HeadlessError::Write(
                jade_xlsx_writer::WriteError::ArrayMetadata(_)
            ))
        ),
        "{result:?}"
    );
    assert!(result.unwrap_err().is_invalid_input());
    assert_eq!(book.bytes(), before_bytes);
    assert_eq!(book.workbook(), &before_model);
    assert!(!book.undo().unwrap());
    book.set(SHEET, "N5", CellInput::Formula("1+1".into()))
        .unwrap();
    assert_eq!(shown(&book, "N5"), "2");
    assert_eq!(
        jade_opc::OpcPackage::open(book.bytes())
            .unwrap()
            .part_str("xl/metadata.xml")
            .unwrap()
            .unwrap(),
        metadata
    );
}
