use crate::expressions::types::CellReferenceIndex;
use crate::{
    calc_result::CalcResult, expressions::parser::Node, expressions::token::Error, model::Model,
};

fn from_roman(text: &str) -> Result<i32, Error> {
    if text.encode_utf16().take(256).count() > 255 {
        return Err(Error::VALUE);
    }
    let text = text.trim_matches([' ', '\t', '\n', '\r']);
    let (text, sign) = if let Some(rest) = text.strip_prefix('-') {
        if rest.is_empty() {
            return Err(Error::NUM);
        }
        (rest, -1)
    } else {
        (text, 1)
    };

    let mut total = 0;
    let mut greatest_to_right = 0;
    for letter in text.bytes().rev() {
        let value = match letter.to_ascii_uppercase() {
            b'I' => 1,
            b'V' => 5,
            b'X' => 10,
            b'L' => 50,
            b'C' => 100,
            b'D' => 500,
            b'M' => 1000,
            _ => return Err(Error::VALUE),
        };
        if value < greatest_to_right {
            total -= value;
        } else {
            greatest_to_right = value;
            total += value;
        }
    }
    Ok(sign * total)
}

/// Classic Roman (strict) encoder used as a base for all forms.
fn to_roman(mut n: u32) -> Result<String, String> {
    if !(1..=3999).contains(&n) {
        return Err("value out of range (must be 1..=3999)".into());
    }

    const MAP: &[(u32, &str)] = &[
        (1000, "M"),
        (900, "CM"),
        (500, "D"),
        (400, "CD"),
        (100, "C"),
        (90, "XC"),
        (50, "L"),
        (40, "XL"),
        (10, "X"),
        (9, "IX"),
        (5, "V"),
        (4, "IV"),
        (1, "I"),
    ];

    let mut out = String::with_capacity(15);
    for &(val, sym) in MAP {
        while n >= val {
            out.push_str(sym);
            n -= val;
        }
        if n == 0 {
            break;
        }
    }
    Ok(out)
}

/// Excel/Google Sheets compatible ROMAN(number, [form]) encoder.
/// `form`: 0..=4 (0=Classic, 4=Simplified).
fn to_roman_with_form(n: u32, form: i32) -> Result<String, String> {
    let mut s = to_roman(n)?;
    if form == 0 {
        return Ok(s);
    }
    if !(0..=4).contains(&form) {
        return Err("form must be between 0 and 4".into());
    }

    // Base rules (apply for all f >= 1)
    let base_rules: &[(&str, &str)] = &[
        // C(D|M)XC -> L$1XL
        ("CDXC", "LDXL"),
        ("CMXC", "LMXL"),
        // C(D|M)L -> L$1
        ("CDL", "LD"),
        ("CML", "LM"),
        // X(L|C)IX -> V$1IV
        ("XLIX", "VLIV"),
        ("XCIX", "VCIV"),
        // X(L|C)V -> V$1
        ("XLV", "VL"),
        ("XCV", "VC"),
    ];

    // Level 2 extra rules
    let lvl2_rules: &[(&str, &str)] = &[
        // V(L|C)IV -> I$1
        ("VLIV", "IL"),
        ("VCIV", "IC"),
        // L(D|M)XL -> X$1
        ("LDXL", "XD"),
        ("LMXL", "XM"),
        // L(D|M)VL -> X$1V
        ("LDVL", "XDV"),
        ("LMVL", "XMV"),
        // L(D|M)IL -> X$1IX
        ("LDIL", "XDIX"),
        ("LMIL", "XMIX"),
    ];

    // Level 3 extra rules
    let lvl3_rules: &[(&str, &str)] = &[
        // X(D|M)V -> V$1
        ("XDV", "VD"),
        ("XMV", "VM"),
        // X(D|M)IX -> V$1IV
        ("XDIX", "VDIV"),
        ("XMIX", "VMIV"),
    ];

    // Level 4 extra rules
    let lvl4_rules: &[(&str, &str)] = &[
        // V(D|M)IV -> I$1
        ("VDIV", "ID"),
        ("VMIV", "IM"),
    ];

    // Helper to apply a batch of (from -> to) globally, in order.
    fn apply_rules(mut t: String, rules: &[(&str, &str)]) -> String {
        for (from, to) in rules {
            if t.contains(from) {
                t = t.replace(from, to);
            }
        }
        t
    }

    s = apply_rules(s, base_rules);
    if form >= 2 {
        s = apply_rules(s, lvl2_rules);
    }
    if form >= 3 {
        s = apply_rules(s, lvl3_rules);
    }
    if form >= 4 {
        s = apply_rules(s, lvl4_rules);
    }
    Ok(s)
}

impl<'a> Model<'a> {
    fn roman_scalar_argument(&mut self, arg: &Node, cell: CellReferenceIndex) -> CalcResult {
        match self.evaluate_node_in_context(arg, cell) {
            CalcResult::Range { left, right } if left == right => self.evaluate_cell(left),
            CalcResult::Range { .. } | CalcResult::Array(_) => CalcResult::new_error(
                Error::VALUE,
                cell,
                "Expected a scalar Roman numeral argument".into(),
            ),
            value => value,
        }
    }

    pub(crate) fn fn_roman(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        if args.is_empty() || args.len() > 2 {
            return CalcResult::new_args_number_error(cell);
        }

        let number = self.roman_scalar_argument(&args[0], cell);
        let number = match self.cast_to_number(number, cell) {
            Ok(number) => number.trunc(),
            Err(error) => return error,
        };
        let form = args.get(1).map_or(CalcResult::EmptyArg, |arg| {
            self.roman_scalar_argument(arg, cell)
        });
        let form = match form {
            CalcResult::Boolean(true) => 0,
            CalcResult::Boolean(false) => 4,
            value => match self.cast_to_number(value, cell) {
                Ok(value) => value.trunc() as i32,
                Err(error) => return error,
            },
        };

        if !(0.0..=3999.0).contains(&number) || !(0..=4).contains(&form) {
            return CalcResult::new_error(Error::VALUE, cell, "Invalid ROMAN arguments".into());
        }
        if number == 0.0 {
            return CalcResult::String(String::new());
        }

        let roman_numeral = match to_roman_with_form(number as u32, form) {
            Ok(s) => s,
            Err(e) => {
                return CalcResult::Error {
                    error: Error::VALUE,
                    origin: cell,
                    message: format!("Could not convert to Roman numeral: {e}"),
                }
            }
        };
        CalcResult::String(roman_numeral)
    }

    pub(crate) fn fn_arabic(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        if args.len() != 1 {
            return CalcResult::new_args_number_error(cell);
        }
        let value = self.roman_scalar_argument(&args[0], cell);
        let roman_numeral = match value {
            CalcResult::String(text) => text,
            CalcResult::EmptyCell => return CalcResult::Number(0.0),
            error @ CalcResult::Error { .. } => return error,
            _ => {
                return CalcResult::new_error(
                    Error::VALUE,
                    cell,
                    "Argument must be a text string".into(),
                );
            }
        };
        match from_roman(&roman_numeral) {
            Ok(value) => CalcResult::Number(f64::from(value)),
            Err(error) => CalcResult::new_error(error, cell, "Invalid Roman numeral".into()),
        }
    }
}
