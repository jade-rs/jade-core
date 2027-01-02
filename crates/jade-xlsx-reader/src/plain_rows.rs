//! The rows of an ordinary worksheet, read straight from its text.
//!
//! The rows are nearly all of a sheet, and nearly every sheet's are plain
//! (see [`crate::plain_grid`]). Reading those needs none of what the full
//! parser in [`crate::sheet`] is for, which reads each tag as an event after
//! the grid has been recognised and copied. Whatever this does not know is
//! left to that parser, the whole sheet over, so it never has to guess.

use std::borrow::Cow;
use std::collections::{BTreeMap, HashMap};

use crate::model::{Cell, CellRef, CellValue, Row};
use crate::plain_grid::Scan;
use crate::sheet::{resolve_value, CellType};

/// What a sheet says of all its cells, outside the rows.
pub(crate) struct Surroundings<'a> {
    pub(crate) custom_height: bool,
    pub(crate) hidden: bool,
    pub(crate) shared_strings: &'a [String],
    pub(crate) rich_errors: &'a BTreeMap<usize, &'static str>,
}

#[derive(Default)]
pub(crate) struct PlainRows {
    pub(crate) rows: Vec<Row>,
    /// Outline levels by row, and the rows whose group is collapsed.
    pub(crate) levels: Vec<(u32, u8)>,
    pub(crate) collapsed: Vec<u32>,
    pub(crate) shared_formula_cells: HashMap<CellRef, u32>,
    pub(crate) shared_formula_masters: HashMap<u32, (CellRef, String)>,
}

fn on(value: &str) -> bool {
    value != "0" && value != "false"
}

/// The rows in `grid`, the text between `<sheetData>` and its end. `None` for
/// anything but rows in order, of cells in order, each holding plain values,
/// and formulas that fill no more than their own cell.
pub(crate) fn read(grid: &str, sheet: &Surroundings<'_>) -> Option<PlainRows> {
    let mut scan = Scan::over(grid);
    let mut read = PlainRows::default();
    let mut last_row = None::<u32>;
    let mut width = 0;
    loop {
        scan.skip_space();
        if scan.at_end() {
            return Some(read);
        }
        let mut row = Row {
            index: 0,
            height_points: None,
            custom_height: sheet.custom_height,
            custom_format: false,
            hidden: sheet.hidden,
            style_index: None,
            cells: Vec::with_capacity(width),
        };
        let (mut level, mut collapsed) = (0, false);
        let tag = scan.open_with(|key, value| match key {
            "ht" => row.height_points = crate::sheet::parse_size(value),
            "customHeight" => row.custom_height = on(value),
            "customFormat" => row.custom_format = on(value),
            "hidden" => row.hidden = on(value),
            "s" => row.style_index = value.parse().ok(),
            "outlineLevel" => level = value.parse::<u8>().unwrap_or(0).min(7),
            "collapsed" => collapsed = on(value),
            _ => {}
        })?;
        let number: u32 = tag.reference?.parse().ok()?;
        if tag.name != "row" || number == 0 || last_row.is_some_and(|last| number <= last) {
            return None;
        }
        last_row = Some(number);
        row.index = number - 1;
        if level > 0 {
            read.levels.push((row.index, level));
        }
        if collapsed {
            read.collapsed.push(row.index);
        }
        if !tag.empty {
            cells(&mut scan, &mut row, sheet, &mut read)?;
            width = row.cells.len();
        }
        read.rows.push(row);
    }
}

fn cells(
    scan: &mut Scan<'_>,
    row: &mut Row,
    sheet: &Surroundings<'_>,
    read: &mut PlainRows,
) -> Option<()> {
    loop {
        scan.skip_space();
        if scan.close("</row>", false) {
            return Some(());
        }
        let (mut kind, mut error, mut style_index) = (CellType::Number, None, None);
        let tag = scan.open_with(|key, value| match key {
            "t" => kind = CellType::parse(value),
            "s" => style_index = value.parse().ok(),
            "vm" => error = Some(value),
            _ => {}
        })?;
        let reference = CellRef::parse(tag.reference?).ok()?;
        if tag.name != "c"
            || reference.row != row.index
            || (row.cells.last()).is_some_and(|last| reference.column <= last.reference.column)
        {
            return None;
        }
        let mut cell = Cell {
            reference,
            value: CellValue::Empty,
            style_index,
            formula: None,
        };
        if !tag.empty {
            let rich_error = error
                .filter(|_| kind == CellType::Error)
                .and_then(|index| index.trim().parse::<usize>().ok())
                .and_then(|index| sheet.rich_errors.get(&index).copied());
            let content = content(scan)?;
            let raw = match content.raw.as_deref() {
                Some("#VALUE!") => rich_error.or(Some("#VALUE!")),
                raw => raw,
            };
            cell.value = resolve_value(kind, raw, &content.inline, sheet.shared_strings);
            if let Some(index) = content.shared {
                read.shared_formula_cells.insert(reference, index);
                if let Some(formula) = &content.formula {
                    read.shared_formula_masters
                        .insert(index, (reference, formula.clone()));
                }
            }
            cell.formula = content.formula;
        }
        row.cells.push(cell);
    }
}

#[derive(Default)]
struct Content<'a> {
    raw: Option<Cow<'a, str>>,
    formula: Option<String>,
    shared: Option<u32>,
    inline: String,
}

fn content<'a>(scan: &mut Scan<'a>) -> Option<Content<'a>> {
    let mut content = Content::default();
    let mut formula_seen = false;
    loop {
        scan.skip_space();
        if scan.close("</c>", false) {
            return Some(content);
        }
        let (mut kind, mut group) = ("", None);
        let child = scan.open_with(|key, value| match key {
            "t" => kind = value,
            "si" => group = value.parse().ok(),
            _ => {}
        })?;
        match child.name {
            "v" if child.empty => content.raw = Some(Cow::Borrowed("")),
            "v" => content.raw = Some(text(scan, "</v>")?),
            "f" => {
                // One formula in a cell; one that fills others is recorded
                // on the sheet too.
                if std::mem::replace(&mut formula_seen, true)
                    || matches!(kind, "array" | "dataTable")
                {
                    return None;
                }
                if kind == "shared" {
                    content.shared = group;
                }
                if !child.empty {
                    let formula = text(scan, "</f>")?;
                    content.formula = (!formula.is_empty()).then(|| formula.into_owned());
                }
            }
            "is" if child.empty => {}
            "is" => loop {
                scan.skip_space();
                if scan.close("</is>", false) {
                    break;
                }
                let run = scan.open_with(|_, _| {})?;
                if run.name != "t" {
                    return None;
                }
                if !run.empty {
                    let run = text(scan, "</t>")?;
                    if run.contains('_') {
                        content
                            .inline
                            .push_str(&crate::xstring::decode_xstring(&run));
                    } else {
                        content.inline.push_str(&run);
                    }
                }
            },
            _ => return None,
        }
    }
}

/// The text up to `end`, with the entities XML itself defines put back.
/// `None` for any other, and for the line ends XML would change.
fn text<'a>(scan: &mut Scan<'a>, end: &str) -> Option<Cow<'a, str>> {
    let raw = scan.leaf_text(end)?;
    if !raw.bytes().any(|byte| matches!(byte, b'&' | b'\r')) {
        return Some(Cow::Borrowed(raw));
    }
    let mut out = String::with_capacity(raw.len());
    let mut rest = raw;
    while let Some(at) = rest.find(['&', '\r']) {
        out.push_str(&rest[..at]);
        let (entity, after) = rest[at..].split_once(';')?;
        out.push(match entity {
            "&amp" => '&',
            "&lt" => '<',
            "&gt" => '>',
            "&quot" => '"',
            "&apos" => '\'',
            _ => return None,
        });
        rest = after;
    }
    out.push_str(rest);
    Some(Cow::Owned(out))
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    /// A sheet of these rows, read by the full parser when they are not plain.
    fn sheet(rows: &str) -> String {
        format!(
            "<worksheet xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\" xmlns:x14ac=\"urn:x\"><sheetFormatPr defaultRowHeight=\"15\" customHeight=\"1\" zeroHeight=\"1\"/><sheetData>{rows}</sheetData><mergeCells><mergeCell ref=\"A1:B1\"/></mergeCells></worksheet>"
        )
    }

    fn parse(xml: &str) -> crate::Result<crate::sheet::ParsedSheet> {
        crate::sheet::parse_sheet_noting_order(
            "Sheet1",
            "xl/worksheets/sheet1.xml",
            xml,
            &["shared".to_string()],
            &Default::default(),
            None,
            &BTreeMap::from([(1, "#SPILL!")]),
        )
    }

    #[test]
    fn plain_rows_are_read_on_their_own() {
        let read = parse(&sheet(concat!(
            "<row r=\"1\" ht=\"20.5\" customHeight=\"0\" outlineLevel=\"2\" collapsed=\"1\" x14ac:dyDescent=\"0.2\">",
            "<c r=\"A1\" s=\"3\"><v> 1.5 </v></c><c r=\"B1\" t=\"s\"><v>0</v></c><c r=\"C1\" t=\"str\"><f>\"a\"&amp;\"b\"</f><v>a_x000A_b</v></c>",
            "<c r=\"D1\" t=\"inlineStr\"><is><t>x &lt; </t><t xml:space=\"preserve\"> y</t></is></c><c r=\"E1\" t=\"e\" vm=\"1\"><v>#VALUE!</v></c></row>\n",
            "<row r=\"3\" s=\"2\" customFormat=\"1\" hidden=\"0\"><c r=\"A3\" t=\"b\"><f t=\"shared\" si=\"4\" ref=\"A3:B3\">A1=1</f><v>1</v></c><c r=\"B3\"><f t=\"shared\" si=\"4\"/><v/></c></row>",
        )))
        .unwrap();
        assert!(read.around.is_some() && read.in_order);
        let sheet = read.sheet;
        let values: Vec<_> = sheet.rows[0]
            .cells
            .iter()
            .map(|c| c.value.clone())
            .collect();
        assert_eq!(
            values,
            [
                CellValue::Number(1.5),
                CellValue::Text("shared".into()),
                CellValue::Text("a\nb".into()),
                CellValue::Text("x <  y".into()),
                CellValue::Error("#SPILL!".into()),
            ]
        );
        assert_eq!(
            sheet.rows[0].cells[2].formula.as_deref(),
            Some("\"a\"&\"b\"")
        );
        assert!(!sheet.rows[0].custom_height && sheet.rows[0].hidden);
        assert_eq!(sheet.outline.row_levels.get(&0), Some(&2));
        assert_eq!(sheet.rows[1].cells[1].formula.as_deref(), Some("B1=1"));
    }

    #[test]
    fn what_needs_the_full_parser_is_left_to_it() {
        for rows in [
            "<row r=\"1\"><c r=\"A1\"><f t=\"array\" ref=\"A1:A2\">B1</f><v>1</v></c></row>",
            "<row r=\"1\"><c r=\"A1\" t=\"str\"><v>a&#10;b</v></c></row>",
            "<row r=\"1\"><c r=\"A1\" t=\"str\"><v>a\r\nb</v></c></row>",
            "<row r=\"1\"><c><v>1</v></c></row>",
        ] {
            let read = parse(&sheet(rows)).unwrap();
            assert!(read.around.is_none(), "{rows}");
            assert_eq!(read.sheet.rows.len(), 1);
        }
    }

    proptest! {
        /// Whatever cells hold, reading rows on their own gives what the full
        /// parser does: `parse_sheet_noting_order` asserts it.
        #[test]
        fn reading_agrees_with_the_full_parser(cells in proptest::collection::vec((
            prop_oneof![Just(""), Just(" t=\"s\""), Just(" t=\"str\" s=\"4\""), Just(" t=\"b\""), Just(" t=\"e\" vm=\"1\""),
                Just(" t=\"inlineStr\""), Just(" t=\"d\""), Just(" s=\"x\" cm=\"1\"")],
            prop_oneof![Just(""), Just("<f>A1&amp;B1</f>"), Just("<f/>"), Just("<f t=\"shared\" si=\"0\">A1+$B$1</f>"),
                Just("<f t=\"shared\" si=\"0\"/>"), Just("<f t=\"array\" ref=\"A1:B2\">C1</f>"), Just("<f>1</f><f>2</f>")],
            prop_oneof![Just(""), Just("<v/>"), Just("<v>0</v>"), Just("<v> 1e3</v>"), Just("<v>#VALUE!</v>"), Just("<v>1</v><v>2</v>"),
                Just("<v>a&gt;_x0041_&bad;</v>"), Just("<v>&#65;</v>"), Just("<is><t>_x0041_</t><t> b&quot;</t></is>"), Just("<v>a & b</v>")],
        ), 1..24)) {
            let mut rows = String::new();
            for (at, (attributes, formula, value)) in cells.iter().enumerate() {
                let (row, column) = (at / 4 + 1, ['A', 'B', 'D', 'E'][at % 4]);
                if at % 4 == 0 {
                    rows += &format!("<row r=\"{row}\" ht=\"1{row}\">");
                }
                rows += &format!("<c r=\"{column}{row}\"{attributes}>{formula}{value}</c>");
                if at % 4 == 3 || at + 1 == cells.len() {
                    rows += "</row>";
                }
            }
            let _ = parse(&sheet(&rows));
        }
    }
}
