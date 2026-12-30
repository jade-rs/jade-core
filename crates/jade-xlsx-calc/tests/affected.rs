//! Typing values evaluates only the formulas they reach. Whatever is typed,
//! every formula must hold what evaluating the whole workbook gives.

use std::collections::BTreeMap;
use std::io::Write;

use jade_xlsx_calc::{
    evaluate_keeping, evaluate_with_manual_filter_rows, reevaluate, Reevaluated, Session,
};
use jade_xlsx_reader::{read_xlsx, Cell, CellRef, CellValue, DefinedName, Workbook};
use zip::write::SimpleFileOptions;

fn at(reference: &str) -> CellRef {
    CellRef::parse(reference).unwrap()
}

/// An empty workbook of two sheets with rows to put cells in.
fn empty_book() -> Workbook {
    let rows: String = (1..=60).map(|row| format!(r#"<row r="{row}"/>"#)).collect();
    let sheet = format!(
        r#"<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetData>{rows}</sheetData></worksheet>"#
    );
    let mut writer = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    for (name, text) in [
        (
            "[Content_Types].xml",
            r#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/></Types>"#,
        ),
        (
            "_rels/.rels",
            r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="xl/workbook.xml"/></Relationships>"#,
        ),
        (
            "xl/workbook.xml",
            r#"<workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><sheets><sheet name="Data" sheetId="1" r:id="rId1"/><sheet name="Other" sheetId="2" r:id="rId2"/></sheets></workbook>"#,
        ),
        (
            "xl/_rels/workbook.xml.rels",
            r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet1.xml"/><Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet2.xml"/></Relationships>"#,
        ),
        ("xl/worksheets/sheet1.xml", &sheet),
        ("xl/worksheets/sheet2.xml", &sheet),
    ] {
        writer
            .start_file(name, SimpleFileOptions::default())
            .unwrap();
        writer.write_all(text.as_bytes()).unwrap();
    }
    let mut book = read_xlsx(&writer.finish().unwrap().into_inner()).unwrap();
    book.full_calculation_on_load = true;
    book
}

fn put(book: &mut Workbook, sheet: usize, at: CellRef, value: CellValue, formula: Option<String>) {
    let rows = &mut book.sheets[sheet].rows;
    let row = rows.iter_mut().find(|row| row.index == at.row).unwrap();
    let cell = Cell {
        reference: at,
        value,
        style_index: None,
        formula,
    };
    match row
        .cells
        .binary_search_by_key(&at.column, |cell| cell.reference.column)
    {
        Ok(index) => row.cells[index] = cell,
        Err(index) => row.cells.insert(index, cell),
    }
}

/// A workbook being typed into, its formulas holding their last values.
struct Typist {
    book: Workbook,
    session: Option<Session>,
}

impl Typist {
    fn new(mut book: Workbook) -> Self {
        let (outcome, session) = evaluate_keeping(&book, "UTC", &BTreeMap::new()).unwrap();
        for cell in outcome.cells {
            book.sheets[cell.sheet]
                .cell_at_mut(cell.reference)
                .unwrap()
                .value = cell.value;
        }
        Self { book, session }
    }

    /// Types the values and checks every formula against an evaluation of the
    /// whole workbook. What was evaluated, `None` without a kept model.
    fn type_values(&mut self, typed: &[(usize, CellRef, CellValue)]) -> Option<Reevaluated> {
        for (sheet, at, value) in typed {
            put(&mut self.book, *sheet, *at, value.clone(), None);
        }
        let manual = BTreeMap::new();
        let mut session = self.session.take()?;
        let outcome =
            reevaluate(&mut session, &self.book, "UTC", &manual, typed, false).unwrap()?;
        for cell in &outcome.cells {
            self.book.sheets[cell.sheet]
                .cell_at_mut(cell.reference)
                .unwrap()
                .value = cell.value.clone();
        }
        let fresh = evaluate_with_manual_filter_rows(&self.book, "UTC", &manual).unwrap();
        for cell in &fresh.cells {
            let found = self.book.sheets[cell.sheet]
                .cell_at(cell.reference)
                .unwrap();
            assert_eq!(
                found.value,
                cell.value,
                "{}!{:?} ={} after typing {typed:?}",
                cell.sheet,
                cell.reference,
                found.formula.as_deref().unwrap_or_default(),
            );
        }
        self.session = Some(session);
        Some(outcome)
    }
}

impl Typist {
    /// Puts back the workbook `before` typing in `cells`, as Undo does,
    /// `stale` being a cached value it holds for one of its formulas. Not
    /// where a formula was typed over: the editor leaves the model then.
    fn put_back(
        &mut self,
        before: Workbook,
        cells: &[(usize, CellRef)],
        stale: Option<(usize, CellRef)>,
    ) -> bool {
        let holds_formula = |(sheet, at): &(usize, CellRef)| {
            before.sheets[*sheet]
                .cell_at(*at)
                .is_some_and(|cell| cell.formula.is_some())
        };
        let Some(session) = self
            .session
            .as_mut()
            .filter(|_| !cells.iter().any(holds_formula))
        else {
            return false;
        };
        let formulas = |book: &Workbook| -> Vec<(usize, CellRef, CellValue)> {
            let sheets = book.sheets.iter().enumerate();
            sheets
                .flat_map(|(index, sheet)| {
                    let cells = sheet.rows.iter().flat_map(|row| &row.cells);
                    cells
                        .filter(|cell| cell.formula.is_some())
                        .map(move |cell| (index, cell.reference, cell.value.clone()))
                })
                .collect()
        };
        let after = std::mem::replace(&mut self.book, before);
        if let Some((sheet, at)) = stale {
            self.book.sheets[sheet].cell_at_mut(at).unwrap().value = CellValue::Number(-987.0);
        }
        let replaced: Vec<_> = formulas(&self.book)
            .into_iter()
            .zip(formulas(&after))
            .filter(|(now, then)| now.2 != then.2)
            .map(|(now, _)| (now.0, now.1))
            .collect();
        session.put_back(
            cells.iter().map(|(sheet, at)| {
                let cell = self.book.sheets[*sheet].cell_at(*at);
                let value = cell.map_or(CellValue::Empty, |cell| cell.value.clone());
                (*sheet, *at, value)
            }),
            replaced,
        );
        true
    }
}

/// Undo puts back what a file had cached, right or wrong; the next typing
/// answers for it as an evaluation of the whole workbook would.
#[test]
fn a_stale_value_put_back_is_answered_again() {
    let mut book = empty_book();
    put(&mut book, 0, at("A1"), CellValue::Number(1.0), None);
    put(&mut book, 0, at("B1"), CellValue::Number(2.0), None);
    for (cell, formula) in [("C1", "A1+1"), ("D1", "B1+1"), ("E1", "F1+1"), ("G1", "H1")] {
        put(
            &mut book,
            0,
            at(cell),
            CellValue::Empty,
            Some(formula.into()),
        );
    }
    let mut typist = Typist::new(book);
    typist.type_values(&[(0, at("B1"), CellValue::Number(3.0))]);
    let before = typist.book.clone();
    typist.type_values(&[(0, at("A1"), CellValue::Number(5.0))]);
    assert!(typist.put_back(before, &[(0, at("A1"))], Some((0, at("D1")))));
    let outcome = typist
        .type_values(&[(0, at("F1"), CellValue::Number(7.0))])
        .unwrap();
    let cells: Vec<_> = outcome.cells.iter().map(|cell| cell.reference).collect();
    assert_eq!(cells, [at("C1"), at("D1"), at("E1")]);
}

/// The formulas evaluated for a value typed in `Data!A1`, after a first value
/// typed there.
fn evaluated(formulas: &[(&str, &str)]) -> Option<Vec<CellRef>> {
    let mut book = empty_book();
    for row in 0..20 {
        let value = CellValue::Number(f64::from(row));
        put(&mut book, 0, CellRef::new(0, row), value, None);
    }
    for (cell, formula) in formulas {
        put(
            &mut book,
            0,
            at(cell),
            CellValue::Empty,
            Some(formula.to_string()),
        );
    }
    let mut typist = Typist::new(book);
    typist.type_values(&[(0, at("A1"), CellValue::Number(5.0))])?;
    let outcome = typist.type_values(&[(0, at("A1"), CellValue::Number(7.0))])?;
    (!outcome.every).then(|| outcome.cells.iter().map(|cell| cell.reference).collect())
}

/// Formulas nothing typed reaches, so that a few others stay a minority.
const APART: [(&str, &str); 8] = [
    ("Z1", "A20*2"),
    ("Z2", "A20*3"),
    ("Z3", "A20*4"),
    ("Z4", "A20*5"),
    ("Z5", "A20*6"),
    ("Z6", "A20*7"),
    ("Z7", "A20*8"),
    ("Z8", "A20*9"),
];

fn reached(formulas: &[(&str, &str)]) -> Option<Vec<CellRef>> {
    evaluated(&[formulas, &APART].concat())
}

#[test]
fn only_the_formulas_a_value_reaches_are_evaluated() {
    assert_eq!(
        reached(&[
            ("C1", "A1*2"),
            ("C2", "SUM(A2:A5)"),
            ("C3", "SUM(A1:A5)+C2"),
            ("C4", "C1+1"),
            ("C5", "IF(A2>100,A1,0)"),
        ]),
        Some(vec![at("C1"), at("C3"), at("C4"), at("C5")]),
        "the branch not taken counts too"
    );
}

#[test]
fn a_formula_whose_reads_are_not_written_in_it_is_always_evaluated() {
    for formula in [
        "INDIRECT(\"A9\")",
        "OFFSET(A3,1,0)",
        "TODAY()",
        "SUBTOTAL(9,A3:A9)",
        "LOOKUP(3,A3:A9,A4)",
        "LET(x,A3,x+1)",
    ] {
        assert_eq!(
            reached(&[("C1", formula), ("C2", "C1+1"), ("C3", "A9")]),
            Some(vec![at("C1"), at("C2")]),
            "{formula}"
        );
    }
}

#[test]
fn sumif_reads_as_much_as_its_criteria_range() {
    assert_eq!(
        reached(&[
            ("C1", "SUMIF(B3:B9,\"\",A19)"),
            ("C2", "SUMIF(D3:E9,\"\",A1)"),
            ("B30", "SUMIF(D1:E3,\"\",A1)"),
        ]),
        Some(vec![at("C2"), at("B30")])
    );
}

#[test]
fn a_name_is_followed_to_the_cells_it_stands_for() {
    let mut book = empty_book();
    for (name, formula) in [
        ("Rate", "Data!$A$1"),
        ("Rates", "Data!$A$1:$A$3"),
        ("Twice", "Rate*2"),
        ("Far", "Data!$A$9"),
    ] {
        book.defined_names.push(DefinedName {
            name: name.into(),
            formula: formula.into(),
            local_sheet_index: None,
            hidden: false,
        });
    }
    for (cell, formula) in [
        ("C1", "Rate+1"),
        ("C2", "SUM(Rates)"),
        ("C3", "Twice"),
        ("C4", "Far"),
    ]
    .into_iter()
    .chain(APART)
    {
        put(
            &mut book,
            0,
            at(cell),
            CellValue::Empty,
            Some(formula.into()),
        );
    }
    let mut typist = Typist::new(book);
    let typed = [(0, at("A1"), CellValue::Number(5.0))];
    let outcome = typist.type_values(&typed).unwrap();
    let cells: Vec<_> = outcome.cells.iter().map(|cell| cell.reference).collect();
    assert_eq!(cells, [at("C1"), at("C2"), at("C3")]);
}

#[test]
fn a_circular_reference_has_everything_evaluated() {
    // Where a circle starts decides what its cells show.
    assert_eq!(reached(&[("C1", "C2+A1"), ("C2", "C1+1")]), None);
    // One that only closes for some values.
    let mut book = empty_book();
    for (cell, formula) in [("C1", "IF(A1>5,C2,1)"), ("C2", "C1+1")]
        .into_iter()
        .chain(APART)
    {
        put(
            &mut book,
            0,
            at(cell),
            CellValue::Empty,
            Some(formula.into()),
        );
    }
    let mut typist = Typist::new(book);
    for (value, every) in [(1.0, false), (9.0, true), (2.0, true), (3.0, false)] {
        let typed = [(0, at("A1"), CellValue::Number(value))];
        assert_eq!(typist.type_values(&typed).unwrap().every, every, "{value}");
    }
}

#[test]
fn clearing_a_cell_and_typing_an_error_reach_the_formulas() {
    let mut book = empty_book();
    for (cell, formula) in [
        ("C1", "ISBLANK(A1)"),
        ("C2", "COUNTBLANK(A1:A9)"),
        ("C3", "A1&\"\""),
    ]
    .into_iter()
    .chain(APART)
    {
        put(
            &mut book,
            0,
            at(cell),
            CellValue::Empty,
            Some(formula.into()),
        );
    }
    let mut typist = Typist::new(book);
    for value in [
        CellValue::Number(1.0),
        CellValue::Empty,
        CellValue::Error("#N/A".into()),
        CellValue::Error("#BUSY!".into()),
        CellValue::Text("a".into()),
        CellValue::Bool(true),
    ] {
        if typist.type_values(&[(0, at("A1"), value)]).is_none() {
            typist = Typist::new(typist.book);
        }
    }
}

#[test]
fn blank_cells_are_counted_past_the_used_ones() {
    let mut book = empty_book();
    for row in [0, 2, 4] {
        put(
            &mut book,
            0,
            CellRef::new(1, row),
            CellValue::Number(1.0),
            None,
        );
    }
    put(
        &mut book,
        0,
        at("B7"),
        CellValue::Empty,
        Some("\"\"".into()),
    );
    let expected = [
        ("D1", "COUNTBLANK(B:B)", 1_048_576.0 - 3.0),
        ("D2", "COUNTBLANK(1:1)", 16_384.0 - 2.0),
        ("D3", "COUNTBLANK(B3:C1048576)", 2.0 * 1_048_574.0 - 2.0),
        ("D4", "COUNTBLANK(XFD:XFD)", 1_048_576.0),
        ("D5", "COUNTBLANK(A900000:B1048576)", 2.0 * 148_577.0),
        ("D6", "COUNTBLANK(B1:B8)", 5.0),
    ];
    for (cell, formula, _) in expected {
        put(
            &mut book,
            0,
            at(cell),
            CellValue::Empty,
            Some(formula.into()),
        );
    }
    let typist = Typist::new(book);
    for (cell, formula, count) in expected {
        let found = typist.book.sheets[0].cell_at(at(cell)).unwrap();
        assert_eq!(found.value, CellValue::Number(count), "{formula}");
    }
}

struct Random(u64);

impl Random {
    fn below(&mut self, bound: usize) -> usize {
        // xorshift64*
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        ((self.0.wrapping_mul(0x2545_F491_4F6C_DD1D) >> 33) as usize) % bound
    }
    fn pick<'a, T: ?Sized>(&mut self, from: &[&'a T]) -> &'a T {
        from[self.below(from.len())]
    }
}

/// `{c}` a cell, `{r}` a range, `{v}` a column of cells, `{a}` a cell or a
/// constant, `{n}` a small number, `{k}` a criterion.
const FORMULAS: &[&str] = &[
    "{a}+{a}*{a}",
    "{a}-{a}/{a}",
    "{a}^{n}",
    "{a}&{a}",
    "{a}<{a}",
    "{a}={a}",
    "-{a}%",
    "+{c}",
    "SUM({r})",
    "SUM({r},{a},{c})",
    "SUM(({r},{r}))",
    "SUM(A:A)",
    "SUM($2:$4)",
    "AVERAGE({r})",
    "AVERAGEA({r})",
    "COUNT({r})",
    "COUNTA({r})",
    "COUNTA(B:B)",
    "COUNTBLANK({r})",
    "COUNTBLANK(C:C)",
    "MAX({r})",
    "MIN({r},{a})",
    "PRODUCT({r})",
    "SUMSQ({r})",
    "SUMPRODUCT({v},{v})",
    "SUMPRODUCT(({v}>{n})*{v})",
    "MEDIAN({r})",
    "LARGE({r},{n})",
    "SMALL({r},{n})",
    "RANK({c},{r})",
    "RANK.EQ({c},{r})",
    "STDEV({r})",
    "STDEV.P({r})",
    "STDEV.S({r})",
    "VAR.P({r})",
    "VAR.S({r})",
    "SUMIF({r},{k})",
    "SUMIF({r},{k},{c})",
    "SUMIF({v},{k},{r})",
    "AVERAGEIF({r},{k},{c})",
    "AVERAGEIF({r},{k})",
    "SUMIF(A:A,{k},B:B)",
    "SUMIF({c}:{c},{k},{c}:{c})",
    "COUNTIF({r},{k})",
    "COUNTIF(A:A,{c})",
    "SUMIFS({v},{v},{k})",
    "SUMIFS(B:B,A:A,{k},C:C,{k})",
    "COUNTIFS({v},{k},{v},{k})",
    "AVERAGEIFS({v},{v},{k})",
    "MAXIFS({v},{v},{k})",
    "MINIFS({v},{v},{k})",
    "IF({a}>{a},{a},{a})",
    "IF({c},{r},{r})",
    "SUM(IF({c}>{n},{r},{r}))",
    "IFERROR({a}/{a},{a})",
    "IFNA({c},{a})",
    "IFERROR(VLOOKUP({a},{r},{n},FALSE),{c})",
    "IFS({a}>{n},{a},TRUE,{a})",
    "SWITCH({c},{n},{a},{a})",
    "AND({a}>{n},{c})",
    "OR({r})",
    "XOR({c},{a}>{n})",
    "NOT({c})",
    "CHOOSE({n},{a},{r},{a})",
    "SUM(CHOOSE({n},{r},{r}))",
    "VLOOKUP({a},{r},{n},FALSE)",
    "VLOOKUP({a},{r},{n})",
    "HLOOKUP({a},{r},{n},FALSE)",
    "INDEX({r},{n},{n})",
    "INDEX({v},{c})",
    "SUM(INDEX({r},{n},0))",
    "INDEX(A:C,{n},{n})",
    "MATCH({a},{v},0)",
    "MATCH({a},{v})",
    "INDEX({v},MATCH({a},{v},0))",
    "XLOOKUP({a},{v},{v},{a})",
    "XMATCH({a},{v})",
    "ROW({c})+COLUMN({c})",
    "ROWS({r})*COLUMNS({r})",
    "ROW()",
    "ROUND({a},{n})",
    "ROUNDUP({a},1)",
    "ROUNDDOWN({a},1)",
    "INT({a})",
    "TRUNC({a})",
    "MOD({a},{n})",
    "QUOTIENT({a},{n})",
    "MROUND({a},{n})",
    "ABS({a})",
    "SQRT({a})",
    "POWER({a},{n})",
    "EXP({n})",
    "LN({a})",
    "LOG({a})",
    "LOG10({a})",
    "SIGN({a})",
    "CEILING({a},{n})",
    "FLOOR({a},{n})",
    "CEILING.MATH({a})",
    "FLOOR.MATH({a})",
    "EVEN({a})",
    "ODD({a})",
    "FACT({n})",
    "SIN({a})+COS({a})+TAN({n})",
    "ASIN({a})+ACOS({a})",
    "ATAN({a})",
    "ATAN2({a},{n})",
    "PI()*{a}",
    "RADIANS({a})",
    "DEGREES({a})",
    "ISBLANK({c})",
    "ISNUMBER({c})",
    "ISTEXT({c})",
    "ISNONTEXT({c})",
    "ISLOGICAL({c})",
    "ISERROR({c})",
    "ISERR({c})",
    "ISNA({c})",
    "ISEVEN({a})",
    "ISODD({a})",
    "N({c})",
    "T({c})",
    "NA()",
    "LEFT({c},{n})",
    "RIGHT({c},{n})",
    "MID({c},{n},{n})",
    "LEN({c})",
    "UPPER({c})&LOWER({c})&PROPER({c})",
    "TRIM({c})",
    "CLEAN({c})",
    "CONCATENATE({a},{c})",
    "CONCAT({r})",
    "CONCAT(C:C)",
    "SUBSTITUTE({c},\"a\",{c})",
    "REPLACE({c},{n},{n},{c})",
    "FIND(\"a\",{c})",
    "SEARCH(\"p*\",{c})",
    "EXACT({c},{c})",
    "REPT({c},{n})",
    "TEXT({c},\"0.00\")",
    "TEXT({a},\"yyyy-mm-dd\")",
    "VALUE({c})",
    "FIXED({a},{n})",
    "CODE({c})",
    "CHAR({n}+64)",
    "ASC({c})",
    "DATE(2024,{n},{a})",
    "YEAR({a})+MONTH({a})*DAY({a})",
    "HOUR({a})+MINUTE({a})+SECOND({a})",
    "TIME({n},{n},{n})",
    "EDATE({a},{n})",
    "EOMONTH({a},{n})",
    "DAYS({a},{a})",
    "WEEKDAY({a})",
    "WEEKNUM({a})",
    "PMT({n}/100,{n},{a})",
    "PV(0.1,{n},{a})",
    "FV(0.1,{n},{a})",
    "NPER(0.1,{a},{n})",
    "NPV(0.1,{r})",
    "IPMT(0.1,1,{n},{a})",
    "PPMT(0.1,1,{n},{a})",
    "Other!{c}+{a}",
    "SUM(Other!{r})",
    "Spot*2",
    "SUM(Block)+Mix",
    "@{v}",
    "{v}",
    "\"1/2\"+{a}",
    "{c}+1",
    // Evaluated every time.
    "INDIRECT(\"A\"&{n})",
    "SUM(OFFSET({c},1,1,2,2))",
    "TODAY()-{a}",
    "SUBTOTAL(9,{r})",
    "AGGREGATE(9,5,{r})",
    "LOOKUP({a},{v},{c})",
    "LOOKUP({a},{r})",
    "TEXTJOIN(\",\",FALSE,A:A)",
    "TEXTJOIN(\",\",TRUE,{r})",
    "LET(x,{c},x+{a})",
    "GEOMEAN({r})",
    "ISFORMULA({c})",
    "LAMBDA(x,x+{c})(1)",
    "SUM({c}:INDEX({v},{n}))",
    "NOSUCH({a})",
];

fn random_value(random: &mut Random) -> CellValue {
    match random.below(12) {
        0 => CellValue::Empty,
        1 => CellValue::Text(
            random
                .pick(&["apple", "pear", "a", "", "1/2", "12", "TRUE"])
                .into(),
        ),
        2 => CellValue::Bool(random.below(2) == 0),
        3 => CellValue::Error(random.pick(&["#N/A", "#DIV/0!"]).into()),
        4 => CellValue::Number(45_000.0 + random.below(400) as f64),
        5 => CellValue::Number(random.below(100) as f64 / 7.0),
        _ => CellValue::Number(random.below(12) as f64 - 2.0),
    }
}

/// Values fill `A1:E12`; formulas fill `F1:K12`, reading values and formulas
/// before them, now and then one after.
fn random_formula(random: &mut Random, position: usize) -> String {
    let cell = |random: &mut Random| {
        let formula = position > 0 && random.below(3) == 0;
        let (column, row) = if formula {
            let reach = if random.below(60) == 0 { 72 } else { position };
            let other = random.below(reach);
            (5 + other / 12, other % 12)
        } else {
            (random.below(5), random.below(12))
        };
        (column, row)
    };
    let name =
        |(column, row): (usize, usize)| format!("{}{}", (b'A' + column as u8) as char, row + 1);
    let mut text = String::new();
    let mut rest = random.pick(FORMULAS);
    while let Some(start) = rest.find('{') {
        text.push_str(&rest[..start]);
        let kind = &rest[start + 1..start + 2];
        rest = &rest[start + 3..];
        let constant = kind == "a" && random.below(3) == 0;
        match kind {
            "n" => text.push_str(&(random.below(4) + 1).to_string()),
            "k" => text
                .push_str(random.pick(&["\">2\"", "\"a*\"", "3", "\"\"", "\"<>\"", "A1", "TRUE"])),
            "r" | "v" => {
                let (column, row) = (random.below(5), random.below(8));
                let width = if kind == "v" {
                    0
                } else {
                    random.below(5 - column)
                };
                let height = if kind == "v" {
                    4
                } else {
                    random.below(12 - row)
                };
                text.push_str(&name((column, row)));
                text.push(':');
                text.push_str(&name((column + width, row + height)));
            }
            _ if constant => text.push_str(random.pick(&["2", "0.5", "\"a\"", "TRUE", "-1"])),
            _ => {
                let (column, row) = cell(random);
                text.push_str(&name((column, row)));
            }
        }
    }
    text.push_str(rest);
    text
}

/// How often only some formulas were evaluated, and how often all.
fn type_at_random(seed: u64, rounds: usize) -> (usize, usize) {
    let mut random = Random(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
    let mut book = empty_book();
    for (name, formula) in [
        ("Spot", "Data!$B$2"),
        ("Block", "Data!$A$1:$B$3"),
        ("Mix", "Spot+Data!$C$4"),
    ] {
        book.defined_names.push(DefinedName {
            name: name.into(),
            formula: formula.into(),
            local_sheet_index: None,
            hidden: false,
        });
    }
    for sheet in 0..2 {
        for index in 0..60 {
            let cell = CellRef::new(index / 12, index % 12);
            let value = random_value(&mut random);
            put(&mut book, sheet, cell, value, None);
        }
    }
    let formulas = 1 + random.below(72);
    for index in 0..formulas {
        let cell = CellRef::new(5 + index as u32 / 12, index as u32 % 12);
        let formula = random_formula(&mut random, index);
        put(&mut book, 0, cell, CellValue::Empty, Some(formula));
    }
    let mut typist = Typist::new(book);
    let (mut some, mut all) = (0, 0);
    for _ in 0..rounds {
        let typed: Vec<_> = (0..1 + random.below(3) / 2)
            .map(|_| {
                let sheet = usize::from(random.below(6) == 0);
                // Below the values too, where only whole columns reach.
                let row = if random.below(12) == 0 {
                    30
                } else {
                    random.below(12)
                };
                let cell = CellRef::new(random.below(5) as u32, row as u32);
                (sheet, cell, random_value(&mut random))
            })
            .collect();
        let before = typist.book.clone();
        match typist.type_values(&typed) {
            Some(outcome) if outcome.every => all += 1,
            Some(_) => some += 1,
            None => typist = Typist::new(typist.book),
        }
        if random.below(3) == 0 {
            let cells: Vec<_> = typed.iter().map(|(sheet, at, _)| (*sheet, *at)).collect();
            typist.put_back(before, &cells, None);
        }
    }
    (some, all)
}

#[test]
fn random_formulas_hold_what_a_whole_evaluation_gives() {
    let seeds = std::env::var("JADE_AFFECTED_SEEDS")
        .ok()
        .and_then(|text| {
            let (first, last) = text.split_once("..")?;
            Some(first.parse().ok()?..last.parse().ok()?)
        })
        .unwrap_or(0..80);
    let (mut some, mut all) = (0, 0);
    for seed in seeds {
        let counts = std::panic::catch_unwind(|| type_at_random(seed, 12));
        let counts = counts.unwrap_or_else(|_| panic!("seed {seed}"));
        some += counts.0;
        all += counts.1;
    }
    eprintln!("{some} evaluations of some formulas, {all} of all");
    assert!(
        some > all / 4,
        "only {some} of {} took the short way",
        some + all
    );
}
