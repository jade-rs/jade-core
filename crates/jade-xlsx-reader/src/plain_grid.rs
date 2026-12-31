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
    /// Where the grid stood in the sheet.
    pub(crate) range: std::ops::Range<usize>,
    pub(crate) offsets: Offsets,
}

/// Where the grid's elements are in the sheet, in document order.
#[derive(Default)]
pub(crate) struct Offsets {
    /// Opening tags of rows, cells, values and formulas.
    pub(crate) starts: Vec<usize>,
    /// Their closing tags.
    pub(crate) ends: Vec<usize>,
    pub(crate) rows: Vec<(usize, u32)>,
    pub(crate) cells: Vec<(usize, CellRef)>,
    /// Where each of `cells` ends.
    pub(crate) cell_ends: Vec<usize>,
}

/// What to take from a grid: its rows' text, or where its elements are.
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Take {
    Text,
    Offsets,
    Nothing,
}

const OPEN: &str = "<sheetData>";
const CLOSE: &str = "</sheetData>";
/// Where the rows go back in an interpreted [`PlainGrid::around`].
pub(crate) const EMPTY: &str = "<sheetData></sheetData>";

pub(crate) fn split(xml: &str, take: Take) -> Option<PlainGrid> {
    let std::ops::Range { start, end } = bounds(xml)?;
    let (head, grid, tail) = (&xml[..start], &xml[start..end], &xml[end..]);
    // Rules declared above the grid reach into it.
    if head.contains("ProcessContent") {
        return None;
    }
    let mut scan = Scan {
        text: grid,
        at: 0,
        take,
        base: start,
        rows: String::new(),
        copied: 0,
        offsets: Offsets::default(),
    };
    if take == Take::Text {
        scan.rows.reserve(grid.len());
    }
    scan.rows()?;
    Some(PlainGrid {
        around: [head, tail].concat(),
        rows: scan.rows,
        range: start..end,
        offsets: scan.offsets,
    })
}

/// The sheet with its rows taken out, still to be interpreted, and the rows;
/// `None` when they cannot be told apart by their tags alone.
pub(crate) fn apart(xml: &str) -> Option<(String, &str)> {
    let rows = bounds(xml)?;
    let (head, tail) = (&xml[..rows.start], &xml[rows.end..]);
    (!head.contains("ProcessContent")).then(|| ([head, tail].concat(), &xml[rows]))
}

/// Where the content of a sheet's only `<sheetData>` is, or what is between
/// the first and the last when it has several.
fn bounds(xml: &str) -> Option<std::ops::Range<usize>> {
    let start = xml.find(OPEN)? + OPEN.len();
    let end = xml.rfind(CLOSE)?;
    let (head, tail) = (xml.get(..start)?, xml.get(start.max(end)..)?);
    // Markup that can hide a grid, or the end of one, from a text search.
    for around in [&head[..start - OPEN.len()], &tail[CLOSE.len()..]] {
        if ["sheetData", "<!--", "<![CDATA["]
            .iter()
            .any(|hidden| around.contains(hidden))
        {
            return None;
        }
    }
    (start <= end).then_some(start..end)
}

/// A well-formed sheet with its rows taken out, for work on what stands
/// around them: nearly all of a large sheet is rows.
pub struct WithoutRows {
    pub text: String,
    rows: std::ops::Range<usize>,
}

impl WithoutRows {
    /// The sheet with other rows, after work that left the place where they
    /// stood in `text`.
    pub fn with_rows(text: &str, rows: &str) -> Option<String> {
        let at = text.find(EMPTY)? + OPEN.len();
        Some([&text[..at], rows, &text[at..]].concat())
    }

    /// `text`, changed anywhere but where the rows stood, with the rows `xml`
    /// (the sheet this came from) has.
    pub fn with_rows_of(&self, xml: &str, text: &str) -> Option<String> {
        Self::with_rows(text, xml.get(self.rows.clone())?)
    }

    /// `None` when the rows cannot be told from the rest by their tags alone.
    pub fn of(xml: &str) -> Option<Self> {
        let rows = bounds(xml)?;
        // A second grid would be taken for rows of the first.
        if rows.is_empty() || xml[rows.clone()].contains("sheetData") {
            return None;
        }
        Some(Self {
            text: [&xml[..rows.start], &xml[rows.end..]].concat(),
            rows,
        })
    }

    /// Where in the sheet an element that starts at `at` in the text starts,
    /// or an opening tag that ends there ends.
    pub fn opening(&self, at: usize) -> usize {
        at + if at > self.rows.start {
            self.rows.len()
        } else {
            0
        }
    }

    /// The same for the start or the end of a closing tag.
    pub fn closing(&self, at: usize) -> usize {
        at + if at >= self.rows.start {
            self.rows.len()
        } else {
            0
        }
    }
}

/// One cell of a [`crate::cell_content::plain_spans`] grid: its place, and
/// where its text is.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CellSpan {
    pub at: CellRef,
    pub start: usize,
    pub end: usize,
}

/// The rows and cells of a [`crate::cell_content::plain_spans`] grid, each in
/// document order.
pub struct GridSpans {
    /// Where each row starts, and its index.
    pub rows: Vec<(usize, u32)>,
    pub cells: Vec<CellSpan>,
    /// Where the rows are, together.
    pub range: std::ops::Range<usize>,
}

pub(crate) struct Scan<'a> {
    text: &'a str,
    at: usize,
    rows: String,
    /// The text before this has been written, or left out.
    copied: usize,
    take: Take,
    /// The grid's own offset in the sheet.
    base: usize,
    offsets: Offsets,
}

pub(crate) struct Tag<'a> {
    start: usize,
    pub(crate) name: &'a str,
    pub(crate) empty: bool,
    pub(crate) reference: Option<&'a str>,
}

impl<'a> Scan<'a> {
    /// Over the text of a grid, for what its elements say alone.
    pub(crate) fn over(text: &'a str) -> Self {
        Self {
            text,
            at: 0,
            take: Take::Nothing,
            base: 0,
            rows: String::new(),
            copied: 0,
            offsets: Offsets::default(),
        }
    }

    pub(crate) fn at_end(&self) -> bool {
        self.at == self.text.len()
    }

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
            self.note(&row);
            if self.take == Take::Offsets {
                self.offsets.rows.push((row.start, number - 1));
            }
            if !row.empty {
                self.cells(number - 1)?;
            }
        }
    }

    fn cells(&mut self, row: u32) -> Option<()> {
        let mut last_column = None::<u32>;
        loop {
            self.skip_space();
            if self.close("</row>", true) {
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
            self.note(&cell);
            if self.take == Take::Offsets {
                self.offsets.cells.push((cell.start, at));
            }
            if !cell.empty {
                self.cell()?;
            }
            if self.take == Take::Offsets {
                self.offsets.cell_ends.push(self.base + self.at);
            }
        }
    }

    fn cell(&mut self) -> Option<()> {
        loop {
            self.skip_space();
            if self.close("</c>", true) {
                return Some(());
            }
            let child = self.open()?;
            if matches!(child.name, "v" | "f") {
                self.note(&child);
            }
            match child.name {
                _ if child.empty && matches!(child.name, "v" | "f" | "is") => {}
                "v" => self.leaf("</v>", true)?,
                "f" => self.leaf("</f>", true)?,
                "is" => loop {
                    self.skip_space();
                    if self.close("</is>", false) {
                        break;
                    }
                    let text = self.open()?;
                    if text.name != "t" {
                        return None;
                    }
                    if !text.empty {
                        self.leaf("</t>", false)?;
                    }
                },
                _ => return None,
            }
        }
    }

    /// Text up to `end`, with no element, comment or character data inside.
    fn leaf(&mut self, end: &str, noted: bool) -> Option<()> {
        self.at += self.text[self.at..].find('<')?;
        self.close(end, noted).then_some(())
    }

    /// The text [`Self::leaf`] goes over.
    pub(crate) fn leaf_text(&mut self, end: &str) -> Option<&'a str> {
        let from = self.at;
        // Values are a few characters: stepping through them beats setting
        // up a search.
        let length = self.text.as_bytes()[from..]
            .iter()
            .position(|byte| *byte == b'<')?;
        self.at += length;
        self.close(end, false)
            .then(|| &self.text[from..from + length])
    }

    fn note(&mut self, tag: &Tag<'_>) {
        if self.take == Take::Offsets {
            self.offsets.starts.push(tag.start);
        }
    }

    pub(crate) fn close(&mut self, end: &str, noted: bool) -> bool {
        let found = self.text.as_bytes()[self.at..].starts_with(end.as_bytes());
        if found {
            if noted && self.take == Take::Offsets {
                self.offsets.ends.push(self.base + self.at);
            }
            self.at += end.len();
        }
        found
    }

    /// White space between elements, which no element here keeps.
    pub(crate) fn skip_space(&mut self) {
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
        if self.take == Take::Text {
            self.rows.push_str(&self.text[self.copied..from]);
        }
        self.copied = to;
    }

    /// An opening tag whose attributes can be copied as they are. Attributes
    /// of other namespaces are left out, as interpreting the tag would.
    fn open(&mut self) -> Option<Tag<'a>> {
        self.open_with(|_, _| {})
    }

    /// [`Self::open`], giving `attribute` each attribute that is not left out.
    pub(crate) fn open_with(
        &mut self,
        mut attribute: impl FnMut(&'a str, &'a str),
    ) -> Option<Tag<'a>> {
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
            start: self.base + self.at,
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
            let value = &text[value_from..at];
            at += 1;
            if !key.contains(':') {
                attribute(key, value);
            } else if key != "xml:space" {
                self.leave_out(space, at);
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cell_content::{offsets_agree, worksheet_interpreted, worksheet_noting_order};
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
        assert!(split(&xml, Take::Text).is_some());
        assert_eq!(
            worksheet_noting_order(&xml).unwrap(),
            worksheet_interpreted(&xml).unwrap()
        );
        assert!(offsets_agree(&xml));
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
            assert!(split(&sheet(grid), Take::Text).is_none(), "{grid}");
        }
        let hidden =
            sheet("<row r=\"1\"/>").replace("<cols>", "<!--<sheetData></sheetData>--><cols>");
        assert!(split(&hidden, Take::Text).is_none());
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
        assert!(offsets_agree(&xml));
    }

    #[test]
    fn a_sheet_without_its_rows_still_says_where_things_are() {
        let xml = sheet("<row r=\"1\"><c r=\"A1\"><v>1</v></c> <c r=\"B1\"/></row>");
        let without = WithoutRows::of(&xml).unwrap();
        assert!(without.text.contains(EMPTY));
        for tag in ["<cols>", "<sheetData>", "<mergeCells>"] {
            let at = without.text.find(tag).unwrap();
            assert_eq!(without.opening(at), xml.find(tag).unwrap(), "{tag}");
        }
        let head = without.text.find(OPEN).unwrap() + OPEN.len();
        assert_eq!(without.opening(head), xml.find(OPEN).unwrap() + OPEN.len());
        assert_eq!(without.closing(head), xml.find(CLOSE).unwrap());
        assert_eq!(without.closing(without.text.len()), xml.len());
        let cells = crate::cell_content::plain_spans(&xml)
            .unwrap()
            .unwrap()
            .cells;
        assert_eq!(
            &xml[cells[0].start..cells[0].end],
            "<c r=\"A1\"><v>1</v></c>"
        );
        assert_eq!(&xml[cells[1].start..cells[1].end], "<c r=\"B1\"/>");
        for hidden in [
            "<row r=\"1\"/></sheetData><sheetData><row r=\"2\"/>",
            "<row r=\"1\"><!--</sheetData>--></row>",
            "",
        ] {
            assert!(WithoutRows::of(&sheet(hidden)).is_none(), "{hidden}");
        }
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
            prop_assert!(offsets_agree(&xml));
        }
    }
}
