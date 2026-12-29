//! What entering a formula by hand stores: Excel closes the parentheses left
//! open and refuses what it cannot read, so a file never holds either.

use jade_xlsx_calc::formula_text::{closed_formula, entered_formula, to_display_formula};

#[test]
fn open_parentheses_are_closed_and_unreadable_formulas_refused() {
    let cases: &[(&str, Option<&str>)] = &[
        ("SUM(A1:A3", Some("SUM(A1:A3)")),
        ("IF(A1>0,SUM(1,2", Some("IF(A1>0,SUM(1,2))")),
        ("SUM(", None),
        ("1+", None),
        ("-", None),
        ("A1+*2", None),
        ("*2", None),
        ("(1+2))", None),
        ("()", None),
        ("SUM(A1;B1)", None),
        ("\"abc", None),
        ("{1,2", None),
        ("SUM(1+)", None),
        ("", None),
        ("-A1^-2", Some("-A1^-2")),
        ("A1<>B1", Some("A1<>B1")),
        ("A1>=-1", Some("A1>=-1")),
        ("NOW()", Some("NOW()")),
        ("IF(A1,,2)", Some("IF(A1,,2)")),
        ("SUM({1,2;3,4})", Some("SUM({1,2;3,4})")),
        ("\"a\"\"b\"&'It''s'!A1", Some("\"a\"\"b\"&'It''s'!A1")),
        ("50%", Some("50%")),
        ("#REF!+1", Some("#REF!+1")),
        ("A1:B3 B2:C4", Some("A1:B3 B2:C4")),
        ("LAMBDA(x,x)(1)", Some("LAMBDA(x,x)(1)")),
        ("LAMBDA(1)()", Some("LAMBDA(1)()")),
    ];
    for (typed, entered) in cases {
        assert_eq!(entered_formula(typed).as_deref(), *entered, "={typed}");
    }
}

/// Every formula Excel itself saved is one it accepts typed.
#[test]
fn formulas_from_real_workbooks_are_read_unchanged() {
    let directory = concat!(env!("CARGO_MANIFEST_DIR"), "/../../public/fixtures");
    let mut formulas = std::collections::BTreeSet::new();
    for entry in std::fs::read_dir(directory).expect("fixtures") {
        let path = entry.expect("entry").path();
        if path.extension().is_none_or(|extension| extension != "xlsx") {
            continue;
        }
        let Ok(book) = jade_xlsx_reader::read_xlsx(&std::fs::read(&path).expect("read")) else {
            continue;
        };
        for sheet in &book.sheets {
            for cell in sheet.rows.iter().flat_map(|row| &row.cells) {
                // One of each shape: the digits do not matter here.
                if let Some(formula) = &cell.formula {
                    let shape: String = formula.chars().filter(|ch| !ch.is_ascii_digit()).collect();
                    formulas.insert((shape, formula.clone()));
                }
            }
        }
    }
    let mut previous = String::new();
    let refused: Vec<String> = formulas
        .into_iter()
        .filter(|(shape, _)| std::mem::replace(&mut previous, shape.clone()) != *shape)
        .map(|(_, formula)| to_display_formula(&formula))
        .filter(|formula| closed_formula(formula).as_ref() != Some(formula))
        .collect();
    assert!(refused.is_empty(), "{}", refused.join("\n"));
}
