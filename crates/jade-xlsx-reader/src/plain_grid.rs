//! The grid of an ordinary worksheet, copied as text.
//!
//! [`crate::cell_content`] interprets compatibility branches, ignored
//! wrappers and foreign namespaces while it rewrites a sheet, element by
//! element. Almost no sheet has any of that between its rows, and the rows are
//! nearly all of its size. This recognises such a grid with one scan and
//! copies it in long runs. Anything it does not recognise is left to the full
//! interpretation, so it never has to guess.

use crate::CellRef;

/// A sheet split around a grid that needs no interpretation.
pub(crate) struct PlainGrid {
    /// The sheet with its rows taken out, still to be interpreted.
    pub(crate) around: String,
    /// The rows, as interpreting them would have written them.
    pub(crate) rows: String,
}

const OPEN: &str = "<sheetData>";
const CLOSE: &str = "</sheetData>";
/// Where the rows go back in an interpreted [`PlainGrid::around`].
pub(crate) const EMPTY: &str = "<sheetData></sheetData>";

pub(crate) fn split(xml: &str) -> Option<PlainGrid> {
    let start = xml.find(OPEN)? + OPEN.len();
    let end = xml.rfind(CLOSE)?;
    let (head, grid, tail) = (xml.get(..start)?, xml.get(start..end)?, xml.get(end..)?);
    // Markup that can hide a grid, or the end of one, from a text search.
    for around in [&head[..start - OPEN.len()], &tail[CLOSE.len()..]] {
        if ["sheetData", "<!--", "<![CDATA["]
            .iter()
            .any(|hidden| around.contains(hidden))
        {
            return None;
        }
    }
    // Rules declared above the grid reach into it.
    if head.contains("ProcessContent") {
        return None;
    }
    let mut scan = Scan {
        text: grid,
        at: 0,
        rows: String::with_capacity(grid.len()),
        copied: 0,
    };
    scan.rows()?;
    Some(PlainGrid {
        around: [head, tail].concat(),
        rows: scan.rows,
    })
}

struct Scan<'a> {
    text: &'a str,
    at: usize,
    rows: String,
    /// The text before this has been written, or left out.
    copied: usize,
}

struct Tag<'a> {
    name: &'a str,
    empty: bool,
    reference: Option<&'a str>,
}

impl<'a> Scan<'a> {
    /// `None` for anything but rows in order, of cells in order, each holding
    /// plain values.
    fn rows(&mut self) -> Option<()> {
        let mut last_row = None::<u32>;
        loop {
            self.skip_space();
            if self.at == self.text.len() {
                self.leave_out(self.at, self.at);
                return Some(());
            }
            let row = self.open()?;
            if row.name != "row" {
                return None;
            }
            let number: u32 = row.reference?.parse().ok()?;
            if number == 0 || last_row.is_some_and(|last| number <= last) {
                return None;
            }
            last_row = Some(number);
            if !row.empty {
                self.cells(number - 1)?;
            }
        }
    }

    fn cells(&mut self, row: u32) -> Option<()> {
        let mut last_column = None::<u32>;
        loop {
            self.skip_space();
            if self.close("</row>") {
                return Some(());
            }
            let cell = self.open()?;
            if cell.name != "c" {
                return None;
            }
            let at = CellRef::parse(cell.reference?).ok()?;
            if at.row != row || last_column.is_some_and(|last| at.column <= last) {
                return None;
            }
            last_column = Some(at.column);
            if !cell.empty {
                self.cell()?;
            }
        }
    }

    fn cell(&mut self) -> Option<()> {
        loop {
            self.skip_space();
            if self.close("</c>") {
                return Some(());
            }
            let child = self.open()?;
            match child.name {
                _ if child.empty && matches!(child.name, "v" | "f" | "is") => {}
                "v" => self.leaf("</v>")?,
                "f" => self.leaf("</f>")?,
                "is" => loop {
                    self.skip_space();
                    if self.close("</is>") {
                        break;
                    }
                    let text = self.open()?;
                    if text.name != "t" {
                        return None;
                    }
                    if !text.empty {
                        self.leaf("</t>")?;
                    }
                },
                _ => return None,
            }
        }
    }

    /// Text up to `end`, with no element, comment or character data inside.
    fn leaf(&mut self, end: &str) -> Option<()> {
        self.at += self.text[self.at..].find('<')?;
        self.close(end).then_some(())
    }

    fn close(&mut self, end: &str) -> bool {
        let found = self.text.as_bytes()[self.at..].starts_with(end.as_bytes());
        if found {
            self.at += end.len();
        }
        found
    }

    /// White space between elements, which no element here keeps.
    fn skip_space(&mut self) {
        let from = self.at;
        let bytes = self.text.as_bytes();
        while matches!(bytes.get(self.at), Some(b' ' | b'\t' | b'\r' | b'\n')) {
            self.at += 1;
        }
        if self.at > from {
            self.leave_out(from, self.at);
        }
    }

    fn leave_out(&mut self, from: usize, to: usize) {
        self.rows.push_str(&self.text[self.copied..from]);
        self.copied = to;
    }

    /// An opening tag whose attributes can be copied as they are. Attributes
    /// of other namespaces are left out, as interpreting the tag would.
    fn open(&mut self) -> Option<Tag<'a>> {
        let text = self.text;
        let bytes = text.as_bytes();
        if bytes.get(self.at) != Some(&b'<') {
            return None;
        }
        let mut at = self.at + 1;
        let name_from = at;
        while bytes.get(at).is_some_and(u8::is_ascii_alphabetic) {
            at += 1;
        }
        let mut tag = Tag {
            name: &text[name_from..at],
            empty: false,
            reference: None,
        };
        let mut seen = [""; 16];
        for count in 0.. {
            let space = at;
            while bytes.get(at) == Some(&b' ') {
                at += 1;
            }
            match bytes.get(at)? {
                b'>' => {
                    self.at = at + 1;
                    return Some(tag);
                }
                b'/' if bytes.get(at + 1) == Some(&b'>') => {
                    self.at = at + 2;
                    tag.empty = true;
                    return Some(tag);
                }
                _ if at == space => return None,
                _ => {}
            }
            let key_from = at;
            while bytes
                .get(at)
                .is_some_and(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b':' | b'_'))
            {
                at += 1;
            }
            let key = &text[key_from..at];
            if key.is_empty()
                || key.starts_with("xmlns")
                || key.starts_with("mc:")
                || seen[..count.min(seen.len())].contains(&key)
            {
                return None;
            }
            *seen.get_mut(count)? = key;
            if bytes.get(at) != Some(&b'=') || bytes.get(at + 1) != Some(&b'"') {
                return None;
            }
            let value_from = at + 2;
            at = value_from;
            loop {
                match bytes.get(at)? {
                    b'"' => break,
                    b'&' | b'<' | b'\t' | b'\r' | b'\n' => return None,
                    _ => at += 1,
                }
            }
            if key == "r" {
                tag.reference = Some(&text[value_from..at]);
            }
            at += 1;
            if key.contains(':') && key != "xml:space" {
                self.leave_out(space, at);
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cell_content::{worksheet_interpreted, worksheet_noting_order};
    use proptest::prelude::*;

    const HEAD: &str = r#"<?xml version="1.0"?><worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:x14ac="urn:x" xmlns:mc="http://schemas.openxmlformats.org/markup-compatibility/2006" mc:Ignorable="x14ac">"#;

    fn sheet(grid: &str) -> String {
        format!("{HEAD}<cols><col min=\"1\" max=\"2\"/></cols><sheetData>{grid}</sheetData><mergeCells><mergeCell ref=\"A1:B1\"/></mergeCells></worksheet>")
    }

    #[test]
    fn an_ordinary_grid_is_copied_as_interpreting_it_writes_it() {
        let xml = sheet(concat!(
            "\n <row r=\"1\" spans=\"1:3\" x14ac:dyDescent=\"0.25\"> <c r=\"A1\" s=\"2\"><v>1</v></c>",
            "<c r=\"B1\" t=\"str\"><f t=\"shared\" si=\"0\" ref=\"B1:B2\">A1&amp;\"x\"</f><v>a &lt; b</v></c><c r=\"C1\"/></row>\r\n",
            "<row r=\"4\" ht=\"20\" customHeight=\"1\"/><row r=\"9\"><c r=\"A9\" t=\"inlineStr\"><is><t xml:space=\"preserve\"> 日本 \n</t></is></c><c r=\"XFD9\"><f/><v></v></c></row>",
        ));
        assert!(split(&xml).is_some());
        assert_eq!(
            worksheet_noting_order(&xml).unwrap(),
            worksheet_interpreted(&xml).unwrap()
        );
    }

    #[test]
    fn a_grid_that_needs_interpreting_is_left_alone() {
        for grid in [
            "<mc:AlternateContent/>",
            "<x14ac:row r=\"1\"/>",
            "<row><c><v>1</v></c></row>",
            "<row r=\"2\"/><row r=\"1\"/>",
            "<row r=\"1\"><c r=\"B1\"/><c r=\"A1\"/></row>",
            "<row r=\"1\"><c r=\"A2\"/></row>",
            "<row r=\"1\"><c r=\"A1\"><!-- x --><v>1</v></c></row>",
            "<row r=\"1\"><c r=\"A1\"><v><![CDATA[1]]></v></c></row>",
            "<row r=\"1\"><c r=\"A1\"><is><r><t>1</t></r></is></c></row>",
            "<row r=\"1\"><c r=\"A1\" t=\"&#115;\"><v>1</v></c></row>",
            "<row r=\"1\" xmlns=\"urn:other\"><c r=\"A1\"/></row>",
            "<row r=\"1\"><c r=\"A1\"><extLst/></c></row>",
            "<row r=\"1\">",
        ] {
            assert!(split(&sheet(grid)).is_none(), "{grid}");
        }
        let hidden =
            sheet("<row r=\"1\"/>").replace("<cols>", "<!--<sheetData></sheetData>--><cols>");
        assert!(split(&hidden).is_none());
    }

    #[test]
    fn a_grid_the_sheet_does_not_own_stays_out() {
        let xml = sheet("<row r=\"1\"><c r=\"A1\"><v>1</v></c></row>")
            .replace("<sheetData>", "<x14ac:keep xmlns=\"urn:x\"><sheetData>")
            .replace("</sheetData>", "</sheetData></x14ac:keep>");
        assert_eq!(
            worksheet_noting_order(&xml).unwrap(),
            worksheet_interpreted(&xml).unwrap()
        );
    }

    proptest! {
        /// Whatever pieces a grid is made of, copying it and interpreting it
        /// agree, errors included.
        #[test]
        fn copying_agrees_with_interpreting(pieces in proptest::collection::vec(prop_oneof![
            Just("<row r=\"1\">"), Just("<row r=\"2\" x14ac:dyDescent=\"1\">"), Just("<row>"), Just("</row>"),
            Just("<row r=\"3\"/>"), Just("<c r=\"A1\">"), Just("<c r=\"B1\" s=\"1\">"), Just("<c r=\"A2\" t=\"s\">"),
            Just("<c r=\"C1\"/>"), Just("</c>"), Just("<v>1</v>"), Just("<v>&amp;</v>"), Just("<v/>"), Just("<f>A1</f>"),
            Just("<is><t>x</t></is>"), Just("<is>"), Just("</is>"), Just(" "), Just("x"), Just("<!--c-->"),
            Just("<x14ac:c r=\"D1\"/>"), Just("<c r=\"E1\" r=\"F1\"/>"),
        ], 0..14)) {
            let xml = sheet(&pieces.concat());
            match (worksheet_noting_order(&xml), worksheet_interpreted(&xml)) {
                (Ok(copied), Ok(interpreted)) => prop_assert_eq!(copied, interpreted),
                (copied, interpreted) => prop_assert_eq!(copied.is_err(), interpreted.is_err()),
            }
        }
    }
}
