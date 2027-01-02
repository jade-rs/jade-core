//! `xl/worksheets/sheetN.xml` — the grid itself: column widths, rows, cells and
//! merged ranges.

use std::borrow::Cow;
use std::collections::{BTreeMap, HashMap};

use quick_xml::events::{BytesStart, Event};
use quick_xml::Reader;

use crate::error::Result;
use crate::model::{
    ArrayFormula, ArrayFormulaKind, Cell, CellRange, CellRef, CellValue, ColumnSpan, DataTable,
    FreezePane, HeaderFooter, PageBreak, PageMargins, PageOrientation, PageSetup, Row, Sheet,
    SheetVisibility, MAX_COLUMN_COUNT,
};
use jade_opc::{local_name, Relationships};

/// What a cell's `t` attribute says its `<v>` holds.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum CellType {
    Number,
    SharedString,
    InlineString,
    /// A formula that produced text; `<v>` is the text itself.
    FormulaString,
    Bool,
    Error,
    Date,
}

impl CellType {
    pub(crate) fn parse(value: &str) -> Self {
        match value {
            "s" => CellType::SharedString,
            "inlineStr" => CellType::InlineString,
            "str" => CellType::FormulaString,
            "b" => CellType::Bool,
            "e" => CellType::Error,
            "d" => CellType::Date,
            _ => CellType::Number,
        }
    }
}

/// Parses one worksheet part.
///
/// `shared_strings` is the pool from `xl/sharedStrings.xml`; an index outside it
/// yields empty text rather than an error, because a truncated pool should not
/// make the rest of the sheet unreadable.
pub fn parse_sheet(
    name: &str,
    part_name: &str,
    xml: &str,
    shared_strings: &[String],
) -> Result<Sheet> {
    let relationships = Relationships::default();
    parse_sheet_with_relationships(name, part_name, xml, shared_strings, &relationships)
}

/// Parses a worksheet together with its part relationships, allowing external
/// hyperlinks to resolve without changing the original `parse_sheet` API.
pub fn parse_sheet_with_relationships(
    name: &str,
    part_name: &str,
    xml: &str,
    shared_strings: &[String],
    relationships: &Relationships,
) -> Result<Sheet> {
    parse_sheet_noting_order(
        name,
        part_name,
        xml,
        shared_strings,
        relationships,
        None,
        &BTreeMap::new(),
    )
    .map(|parsed| parsed.sheet)
}

/// A worksheet part read.
pub(crate) struct ParsedSheet {
    pub(crate) sheet: Sheet,
    /// Its rows and cells were already in order.
    pub(crate) in_order: bool,
    /// The part without its rows, when they hold nothing but plain cells:
    /// whatever else the sheet says is in this much shorter text.
    pub(crate) around: Option<String>,
}

/// A row height or column width. `NaN` and the infinities parse as numbers
/// but are no size.
pub(crate) fn parse_size(value: &str) -> Option<f32> {
    value.parse().ok().filter(|size: &f32| size.is_finite())
}

/// [`parse_sheet_with_relationships`], also saying whether the part's rows
/// and cells were already in order, which a writer patching it can use.
pub(crate) fn parse_sheet_noting_order(
    name: &str,
    part_name: &str,
    xml: &str,
    shared_strings: &[String],
    relationships: &Relationships,
    array_flags: Option<&[Option<bool>]>,
    rich_errors: &BTreeMap<usize, &'static str>,
) -> Result<ParsedSheet> {
    let parse = |xml: &str, rows: Option<&str>| {
        parse_sheet_rows(
            name,
            part_name,
            xml,
            rows,
            shared_strings,
            relationships,
            array_flags,
            rich_errors,
        )
    };
    if let Some((around, rows)) = crate::plain_grid::apart(xml) {
        if let Ok(Some((sheet, in_order))) = parse(&around, Some(rows)) {
            debug_assert_eq!(
                Some((&sheet, in_order)),
                parse(xml, None)
                    .ok()
                    .flatten()
                    .as_ref()
                    .map(|(sheet, in_order)| (sheet, *in_order)),
                "rows read on their own are what reading them with the sheet gives"
            );
            return Ok(ParsedSheet {
                sheet,
                in_order,
                around: Some(around),
            });
        }
    }
    let (sheet, in_order) = parse(xml, None)?.expect("rows read with the rest of the sheet");
    Ok(ParsedSheet {
        sheet,
        in_order,
        around: None,
    })
}

/// The sheet in `xml`, its rows there with the rest, or taken out of it and
/// given as `rows`: `None` then when they are not plain enough to be read on
/// their own.
#[allow(clippy::too_many_arguments)]
fn parse_sheet_rows(
    name: &str,
    part_name: &str,
    xml: &str,
    rows: Option<&str>,
    shared_strings: &[String],
    relationships: &Relationships,
    array_flags: Option<&[Option<bool>]>,
    rich_errors: &BTreeMap<usize, &'static str>,
) -> Result<Option<(Sheet, bool)>> {
    let (grid, in_order) = match rows {
        Some(_) => crate::cell_content::worksheet_interpreted(xml)?,
        None => crate::cell_content::worksheet_noting_order(xml)?,
    };
    // Rows the sheet does not own went with the element holding them.
    if rows.is_some() && !grid.contains(crate::plain_grid::EMPTY) {
        return Ok(None);
    }
    let mut protection_seen = false;
    let mut reader = Reader::from_str(&grid);
    reader.config_mut().trim_text(false);

    let (auto_filter, filter_mode) = crate::auto_filter::parse(xml, b"worksheet")?;
    let mut sheet = Sheet {
        auto_filter,
        filter_mode,
        filter_row_state: None,
        name: name.to_string(),
        part_name: part_name.to_string(),
        visibility: SheetVisibility::Visible,
        columns: Vec::new(),
        rows: Vec::new(),
        merges: Vec::new(),
        hyperlinks: crate::hyperlinks::parse(xml, relationships)?,
        comments: Vec::new(),
        data_validations: Vec::new(),
        conditional_formats: crate::conditional_format::parse_conditional_formats(xml)?,
        default_column_width_chars: None,
        default_row_height_points: None,
        default_row_custom_height: false,
        default_rows_hidden: false,
        show_grid_lines: true,
        show_formulas: false,
        show_zeros: true,
        page_break_preview: false,
        tab_selected: false,
        show_headers: true,
        grid_color: None,
        zoom_percent: None,
        freeze_pane: None,
        tables: Vec::new(),
        header_footer: None,
        row_breaks: Vec::new(),
        column_breaks: Vec::new(),
        page_setup: Default::default(),
        shapes: Vec::new(),
        array_formulas: Vec::new(),
        data_tables: Vec::new(),
        scenarios: crate::scenarios::parse(xml)?,
        phonetic_readings: Default::default(),
        rich_text: Default::default(),
        tab_color: None,
        sparkline_groups: crate::sparkline::parse_sparklines(xml)?,
        ignored_errors: crate::ignored_errors::parse(xml)?,
        protection: None,
        outline: Default::default(),
    };

    let mut row: Option<Row> = None;
    let mut cell: Option<Cell> = None;
    let mut array_kind = ArrayFormulaKind::Unknown;
    let mut cell_type = CellType::Number;
    let mut rich_error = None;
    let mut raw_value: Option<String> = None;
    let mut in_value = false;
    let mut in_formula = false;
    let mut in_inline_text = false;
    let mut in_phonetic_guide = false;
    let mut next_row_index = 0u32;
    let mut formula = String::new();
    let mut shared_formula_index: Option<u32> = None;
    let mut shared_formula_cells: HashMap<CellRef, u32> = HashMap::new();
    let mut shared_formula_masters: HashMap<u32, (CellRef, String)> = HashMap::new();
    let mut inline_text = String::new();
    let mut inline_text_start = 0;
    // Which `<headerFooter>` child is being read, and its text so far.
    let mut header_footer_slot: Option<&'static str> = None;
    let mut header_footer_text = String::new();
    let mut in_row_breaks = false;
    let mut in_column_breaks = false;
    // A custom view keeps page settings of its own; the sheet's are outside.
    let mut in_custom_views = false;

    loop {
        let event = reader.read_event()?;
        match event {
            Event::Start(ref element) | Event::Empty(ref element) => {
                let empty = matches!(event, Event::Empty(_));
                match local_name(element.name().as_ref()) {
                    b"headerFooter" => {
                        sheet.header_footer = Some(parse_header_footer(element)?);
                    }
                    b"oddHeader" | b"oddFooter" | b"evenHeader" | b"evenFooter"
                    | b"firstHeader" | b"firstFooter"
                        if !empty && sheet.header_footer.is_some() =>
                    {
                        header_footer_slot = Some(match local_name(element.name().as_ref()) {
                            b"oddHeader" => "oddHeader",
                            b"oddFooter" => "oddFooter",
                            b"evenHeader" => "evenHeader",
                            b"evenFooter" => "evenFooter",
                            b"firstHeader" => "firstHeader",
                            _ => "firstFooter",
                        });
                        header_footer_text.clear();
                    }
                    b"rowBreaks" => in_row_breaks = !empty,
                    b"colBreaks" => in_column_breaks = !empty,
                    b"customSheetViews" => in_custom_views = !empty,
                    b"pageSetUpPr" if !in_custom_views => {
                        sheet.page_setup.fit_to_page = attribute_value(element, b"fitToPage")?
                            .is_some_and(|value| value != "0" && value != "false");
                    }
                    b"printOptions" if !in_custom_views => {
                        let on = |key: &[u8]| -> Result<bool> {
                            Ok(attribute_value(element, key)?
                                .is_some_and(|value| value == "1" || value == "true"))
                        };
                        let setup = &mut sheet.page_setup;
                        setup.center_horizontally = on(b"horizontalCentered")?;
                        setup.center_vertically = on(b"verticalCentered")?;
                        setup.print_grid_lines = on(b"gridLines")?;
                        setup.print_headings = on(b"headings")?;
                    }
                    b"pageMargins" if !in_custom_views => {
                        sheet.page_setup.margins = Some(parse_page_margins(element)?);
                    }
                    b"pageSetup" if !in_custom_views => {
                        parse_page_setup(element, &mut sheet.page_setup)?;
                    }
                    b"brk" if in_row_breaks || in_column_breaks => {
                        if let Some(brk) = parse_break(element)? {
                            if in_row_breaks {
                                sheet.row_breaks.push(brk);
                            } else {
                                sheet.column_breaks.push(brk);
                            }
                        }
                    }
                    b"sheetProtection" => {
                        if protection_seen {
                            return Err(crate::XlsxError::BadSheetProtection(
                                "multiple records".into(),
                            ));
                        }
                        protection_seen = true;
                        let (active, permissions) = crate::sheet_protection::flags(element)?;
                        sheet.protection = active.then_some(permissions);
                    }
                    b"tabColor" => {
                        sheet.tab_color = crate::styles::parse_color(element)?;
                    }
                    b"sheetView" => {
                        if let Some(value) = attribute_value(element, b"showGridLines")? {
                            sheet.show_grid_lines = value != "0" && value != "false";
                        }
                        if let Some(value) = attribute_value(element, b"showFormulas")? {
                            sheet.show_formulas = value == "1" || value == "true";
                        }
                        if let Some(value) = attribute_value(element, b"showZeros")? {
                            sheet.show_zeros = value != "0" && value != "false";
                        }
                        if let Some(value) = attribute_value(element, b"view")? {
                            sheet.page_break_preview = value == "pageBreakPreview";
                        }
                        if let Some(value) = attribute_value(element, b"tabSelected")? {
                            sheet.tab_selected = value == "1" || value == "true";
                        }
                        if let Some(value) = attribute_value(element, b"showRowColHeaders")? {
                            sheet.show_headers = value != "0" && value != "false";
                        }
                        let own_grid_color = attribute_value(element, b"defaultGridColor")?
                            .is_some_and(|value| value == "0" || value == "false");
                        if own_grid_color && sheet.grid_color.is_none() {
                            sheet.grid_color = attribute_value(element, b"colorId")?
                                .and_then(|value| value.parse().ok());
                        }
                        // The first view's zoom: the one Excel opens at.
                        if sheet.zoom_percent.is_none() {
                            sheet.zoom_percent = attribute_value(element, b"zoomScale")?
                                .and_then(|value| value.parse::<u32>().ok())
                                .filter(|percent| (10..=400).contains(percent));
                        }
                    }
                    b"pane" if sheet.freeze_pane.is_none() => {
                        sheet.freeze_pane = parse_freeze_pane(element)?;
                    }
                    b"sheetFormatPr" => {
                        sheet.default_column_width_chars =
                            attribute_value(element, b"defaultColWidth")?
                                .and_then(|value| parse_size(&value));
                        sheet.default_row_height_points =
                            attribute_value(element, b"defaultRowHeight")?
                                .and_then(|value| parse_size(&value));
                        sheet.default_row_custom_height =
                            attribute_value(element, b"customHeight")?
                                .is_some_and(|value| value != "0" && value != "false");
                        sheet.default_rows_hidden = attribute_value(element, b"zeroHeight")?
                            .is_some_and(|value| value != "0" && value != "false");
                    }
                    b"outlinePr" => {
                        let flag = |value: Option<String>| {
                            value.is_none_or(|value| value != "0" && value != "false")
                        };
                        sheet.outline.summary_below =
                            flag(attribute_value(element, b"summaryBelow")?);
                        sheet.outline.summary_right =
                            flag(attribute_value(element, b"summaryRight")?);
                    }
                    b"col" => {
                        if let Some(span) = parse_column(element)? {
                            let (level, collapsed) = outline_attributes(element)?;
                            for column in span.first..=span.last.min(MAX_COLUMN_COUNT - 1) {
                                if level > 0 {
                                    sheet.outline.column_levels.insert(column, level);
                                }
                                if collapsed {
                                    sheet.outline.collapsed_columns.insert(column);
                                }
                            }
                            sheet.columns.push(span);
                        }
                    }
                    b"sheetData" if rows.is_some() => {
                        let read = crate::plain_rows::read(
                            rows.unwrap_or_default(),
                            &crate::plain_rows::Surroundings {
                                custom_height: sheet.default_row_custom_height,
                                hidden: sheet.default_rows_hidden,
                                shared_strings,
                                rich_errors,
                            },
                        );
                        let Some(read) = read else {
                            return Ok(None);
                        };
                        sheet.rows = read.rows;
                        sheet.outline.row_levels.extend(read.levels);
                        sheet.outline.collapsed_rows.extend(read.collapsed);
                        shared_formula_cells = read.shared_formula_cells;
                        shared_formula_masters = read.shared_formula_masters;
                    }
                    b"row" => {
                        let parsed = parse_row(element, next_row_index, &sheet)?;
                        let (level, collapsed) = outline_attributes(element)?;
                        if level > 0 {
                            sheet.outline.row_levels.insert(parsed.index, level);
                        }
                        if collapsed {
                            sheet.outline.collapsed_rows.insert(parsed.index);
                        }
                        next_row_index = parsed.index.saturating_add(1);
                        if empty {
                            sheet.rows.push(parsed);
                        } else {
                            row = Some(parsed);
                        }
                    }
                    b"c" => {
                        let [cm, r, t, vm, s] =
                            attribute_values(element, [b"cm", b"r", b"t", b"vm", b"s"])?;
                        array_kind = match cm {
                            None => ArrayFormulaKind::Legacy,
                            Some(index) => match index
                                .trim_matches([' ', '\t', '\r', '\n'])
                                .parse::<usize>()
                                .ok()
                                .and_then(|index| index.checked_sub(1))
                                .and_then(|index| array_flags?.get(index).copied().flatten())
                            {
                                Some(true) => ArrayFormulaKind::Dynamic,
                                Some(false) => ArrayFormulaKind::Legacy,
                                None => ArrayFormulaKind::Unknown,
                            },
                        };
                        let reference = match r {
                            Some(value) => CellRef::parse(&value)?,
                            // A cell may omit `r`, in which case it sits in the
                            // next column of the current row.
                            None => {
                                let column = row
                                    .as_ref()
                                    .and_then(|row| row.cells.last())
                                    .map(|cell| cell.reference.column + 1)
                                    .unwrap_or(0);
                                let row_index = row.as_ref().map(|row| row.index).unwrap_or(0);
                                CellRef::new(column, row_index)
                            }
                        };
                        cell_type = t
                            .map(|value| CellType::parse(&value))
                            .unwrap_or(CellType::Number);
                        rich_error = if cell_type == CellType::Error && !rich_errors.is_empty() {
                            vm.and_then(|value| value.trim().parse::<usize>().ok())
                                .and_then(|index| rich_errors.get(&index).copied())
                        } else {
                            None
                        };
                        raw_value = None;
                        formula.clear();
                        shared_formula_index = None;
                        inline_text.clear();
                        let parsed = Cell {
                            reference,
                            value: CellValue::Empty,
                            style_index: s.and_then(|value| value.parse().ok()),
                            formula: None,
                        };
                        if empty {
                            if let Some(row) = row.as_mut() {
                                row.cells.push(parsed);
                            }
                        } else {
                            cell = Some(parsed);
                        }
                    }
                    b"v" => {
                        in_value = !empty;
                        raw_value = Some(String::new());
                    }
                    b"f" => {
                        let kind = attribute_value(element, b"t")?;
                        if kind.as_deref() == Some("array") {
                            if let (Some(anchor), Some(range)) = (
                                cell.as_ref().map(|cell| cell.reference),
                                attribute_value(element, b"ref")?
                                    .and_then(|range| CellRange::parse(&range).ok()),
                            ) {
                                sheet.array_formulas.push(ArrayFormula {
                                    anchor,
                                    range,
                                    kind: array_kind,
                                });
                            }
                        }
                        if kind.as_deref() == Some("dataTable") {
                            let flag = |name: &[u8]| -> Result<bool> {
                                Ok(attribute_value(element, name)?
                                    .is_some_and(|value| value == "1" || value == "true"))
                            };
                            let cell_at = |name: &[u8]| -> Result<Option<CellRef>> {
                                Ok(attribute_value(element, name)?
                                    .and_then(|text| CellRef::parse(&text).ok()))
                            };
                            if let Some(range) = attribute_value(element, b"ref")?
                                .and_then(|range| CellRange::parse(&range).ok())
                            {
                                sheet.data_tables.push(DataTable {
                                    range,
                                    two_way: flag(b"dt2D")?,
                                    row: flag(b"dtr")?,
                                    first: if flag(b"del1")? {
                                        None
                                    } else {
                                        cell_at(b"r1")?
                                    },
                                    second: if flag(b"del2")? {
                                        None
                                    } else {
                                        cell_at(b"r2")?
                                    },
                                });
                            }
                        }
                        if kind.as_deref() == Some("shared") {
                            shared_formula_index = attribute_value(element, b"si")?
                                .and_then(|value| value.parse().ok());
                        }
                        if !empty {
                            in_formula = true;
                        }
                    }
                    b"rPh" if !empty && cell.is_some() => in_phonetic_guide = true,
                    b"t" if !empty && cell.is_some() && !in_phonetic_guide => {
                        in_inline_text = true;
                        inline_text_start = inline_text.len();
                    }
                    b"mergeCell" => {
                        if let Some(value) = attribute_value(element, b"ref")? {
                            sheet.merges.push(CellRange::parse(&value)?);
                        }
                    }

                    _ => {}
                }
            }
            Event::Text(ref text) => {
                let decoded = text.xml10_content()?;
                if in_value {
                    if let Some(value) = raw_value.as_mut() {
                        value.push_str(&decoded);
                    }
                } else if in_formula {
                    formula.push_str(&decoded);
                } else if in_inline_text {
                    inline_text.push_str(&decoded);
                } else if header_footer_slot.is_some() {
                    header_footer_text.push_str(&decoded);
                }
            }
            Event::CData(ref text) => {
                let decoded = text.xml10_content()?;
                if in_value {
                    if let Some(value) = raw_value.as_mut() {
                        value.push_str(&decoded);
                    }
                } else if in_formula {
                    formula.push_str(&decoded);
                } else if in_inline_text {
                    inline_text.push_str(&decoded);
                } else if header_footer_slot.is_some() {
                    header_footer_text.push_str(&decoded);
                }
            }
            Event::GeneralRef(ref reference) => {
                let Some(decoded) = decoded_reference(reference) else {
                    continue;
                };
                if in_value {
                    if let Some(value) = raw_value.as_mut() {
                        value.push_str(&decoded);
                    }
                } else if in_formula {
                    formula.push_str(&decoded);
                } else if in_inline_text {
                    inline_text.push_str(&decoded);
                } else if header_footer_slot.is_some() {
                    header_footer_text.push_str(&decoded);
                }
            }
            Event::End(ref element) => match local_name(element.name().as_ref()) {
                b"v" => in_value = false,
                b"f" => in_formula = false,
                b"t" => {
                    if in_inline_text {
                        let text = inline_text.split_off(inline_text_start);
                        inline_text.push_str(&crate::xstring::decode_xstring(&text));
                    }
                    in_inline_text = false;
                }
                b"rPh" => in_phonetic_guide = false,
                b"rowBreaks" => in_row_breaks = false,
                b"colBreaks" => in_column_breaks = false,
                b"customSheetViews" => in_custom_views = false,
                b"oddHeader" | b"oddFooter" | b"evenHeader" | b"evenFooter" | b"firstHeader"
                | b"firstFooter" => {
                    if let (Some(slot), Some(header_footer)) =
                        (header_footer_slot.take(), sheet.header_footer.as_mut())
                    {
                        let text = Some(header_footer_text.clone());
                        match slot {
                            "oddHeader" => header_footer.odd_header = text,
                            "oddFooter" => header_footer.odd_footer = text,
                            "evenHeader" => header_footer.even_header = text,
                            "evenFooter" => header_footer.even_footer = text,
                            "firstHeader" => header_footer.first_header = text,
                            _ => header_footer.first_footer = text,
                        }
                    }
                }
                b"c" => {
                    if let Some(mut parsed) = cell.take() {
                        let value = if raw_value.as_deref() == Some("#VALUE!") {
                            rich_error.or(raw_value.as_deref())
                        } else {
                            raw_value.as_deref()
                        };
                        parsed.value =
                            resolve_value(cell_type, value, &inline_text, shared_strings);
                        if !formula.is_empty() {
                            parsed.formula = Some(formula.clone());
                        }
                        if let Some(index) = shared_formula_index {
                            shared_formula_cells.insert(parsed.reference, index);
                            if !formula.is_empty() {
                                shared_formula_masters
                                    .insert(index, (parsed.reference, formula.clone()));
                            }
                        }
                        if let Some(row) = row.as_mut() {
                            row.cells.push(parsed);
                        }
                    }
                }
                b"row" => {
                    if let Some(row) = row.take() {
                        sheet.rows.push(row);
                    }
                }
                _ => {}
            },
            Event::Eof => break,
            _ => {}
        }
    }

    sheet.rows.sort_by_key(|row| row.index);
    for row in &mut sheet.rows {
        row.cells.sort_by_key(|cell| cell.reference.column);
        for cell in &mut row.cells {
            if cell.formula.is_some() {
                continue;
            }
            let Some(index) = shared_formula_cells.get(&cell.reference) else {
                continue;
            };
            let Some((origin, formula)) = shared_formula_masters.get(index) else {
                continue;
            };
            cell.formula = Some(translate_formula(formula, *origin, cell.reference));
        }
    }
    Ok(Some((sheet, in_order)))
}

fn parse_header_footer(element: &BytesStart<'_>) -> Result<HeaderFooter> {
    let flag = |key: &[u8], default: bool| -> Result<bool> {
        Ok(match attribute_value(element, key)? {
            Some(value) => value != "0" && value != "false",
            None => default,
        })
    };
    Ok(HeaderFooter {
        odd_header: None,
        odd_footer: None,
        even_header: None,
        even_footer: None,
        first_header: None,
        first_footer: None,
        different_odd_even: flag(b"differentOddEven", false)?,
        different_first: flag(b"differentFirst", false)?,
        scale_with_doc: flag(b"scaleWithDoc", true)?,
        align_with_margins: flag(b"alignWithMargins", true)?,
    })
}

/// `<pageSetup>`'s paper, orientation, scale, fit and page order into
/// `setup`.
fn parse_page_setup(element: &BytesStart<'_>, setup: &mut PageSetup) -> Result<()> {
    let number = |key: &[u8]| -> Result<Option<u32>> {
        Ok(attribute_value(element, key)?.and_then(|value| value.parse().ok()))
    };
    setup.paper_size = number(b"paperSize")?;
    setup.scale = number(b"scale")?;
    setup.fit_to_width = number(b"fitToWidth")?;
    setup.fit_to_height = number(b"fitToHeight")?;
    setup.orientation = match attribute_value(element, b"orientation")?.as_deref() {
        Some("landscape") => Some(PageOrientation::Landscape),
        Some("portrait") => Some(PageOrientation::Portrait),
        _ => None,
    };
    setup.over_then_down =
        attribute_value(element, b"pageOrder")?.as_deref() == Some("overThenDown");
    Ok(())
}

/// `<pageMargins>`, each side Excel's Normal one where it is missing.
fn parse_page_margins(element: &BytesStart<'_>) -> Result<PageMargins> {
    let normal = PageMargins::default();
    let inches = |key: &[u8], default: f64| -> Result<f64> {
        Ok(attribute_value(element, key)?
            .and_then(|value| value.parse().ok())
            .unwrap_or(default))
    };
    Ok(PageMargins {
        left: inches(b"left", normal.left)?,
        right: inches(b"right", normal.right)?,
        top: inches(b"top", normal.top)?,
        bottom: inches(b"bottom", normal.bottom)?,
        header: inches(b"header", normal.header)?,
        footer: inches(b"footer", normal.footer)?,
    })
}

fn parse_break(element: &BytesStart<'_>) -> Result<Option<PageBreak>> {
    let Some(before) = attribute_value(element, b"id")?.and_then(|value| value.parse::<u32>().ok())
    else {
        return Ok(None);
    };
    let manual =
        attribute_value(element, b"man")?.is_some_and(|value| value != "0" && value != "false");
    Ok(Some(PageBreak { before, manual }))
}

fn parse_freeze_pane(element: &BytesStart<'_>) -> Result<Option<FreezePane>> {
    let state = attribute_value(element, b"state")?;
    if !matches!(state.as_deref(), Some("frozen" | "frozenSplit")) {
        return Ok(None);
    }

    let frozen_columns = attribute_value(element, b"xSplit")?
        .as_deref()
        .and_then(parse_frozen_count)
        .unwrap_or(0);
    let frozen_rows = attribute_value(element, b"ySplit")?
        .as_deref()
        .and_then(parse_frozen_count)
        .unwrap_or(0);
    let top_left_cell =
        attribute_value(element, b"topLeftCell")?.and_then(|value| CellRef::parse(&value).ok());

    Ok(Some(FreezePane {
        frozen_columns,
        frozen_rows,
        top_left_cell,
    }))
}

fn parse_frozen_count(value: &str) -> Option<u32> {
    let count = value.parse::<f64>().ok()?;
    (count.is_finite() && count >= 0.0 && count.fract() == 0.0 && count <= f64::from(u32::MAX))
        .then_some(count as u32)
}

/// Moves the relative A1 references in a formula from `origin` to `target`.
/// Absolute axes, string literals, and quoted sheet names stay put; a
/// reference pushed off the grid becomes `#REF!`.
///
/// These are the movement rules shared formulas follow, and they are exactly
/// what pasting a copied formula needs — which is why the clipboard uses this
/// rather than a second implementation that would drift.
pub fn translate_formula(formula: &str, origin: CellRef, target: CellRef) -> String {
    let column_delta = i64::from(target.column) - i64::from(origin.column);
    let row_delta = i64::from(target.row) - i64::from(origin.row);
    map_references(formula, |reference| {
        let column = if reference.column_absolute {
            Some(reference.column)
        } else {
            shift_axis(reference.column, column_delta)
        };
        let row = if reference.row_absolute {
            Some(reference.row)
        } else {
            shift_axis(reference.row, row_delta)
        };
        column.zip(row)
    })
}

/// Moves a formula as Paste Special's Transpose does, copied from `origin`
/// and pasted at `target`, the cell `origin` lands on in the transposed
/// range. A relative reference's offset from the formula's cell turns with
/// the range — what was one column to the left is one row up — so
/// references inside the range keep to the same cells, transposed. An
/// absolute axis stays; a reference with one moves as an ordinary paste
/// moves it.
pub fn transpose_formula(formula: &str, origin: CellRef, target: CellRef) -> String {
    let column_delta = i64::from(target.column) - i64::from(origin.column);
    let row_delta = i64::from(target.row) - i64::from(origin.row);
    map_references(formula, |reference| {
        if reference.column_absolute || reference.row_absolute {
            let column = if reference.column_absolute {
                Some(reference.column)
            } else {
                shift_axis(reference.column, column_delta)
            };
            let row = if reference.row_absolute {
                Some(reference.row)
            } else {
                shift_axis(reference.row, row_delta)
            };
            return column.zip(row);
        }
        let across = i64::from(reference.column) - i64::from(origin.column);
        let down = i64::from(reference.row) - i64::from(origin.row);
        shift_axis(target.column, down).zip(shift_axis(target.row, across))
    })
}

/// An A1 reference found in a formula: where it points, and which of its
/// axes carry a `$`.
struct FoundReference {
    column: u32,
    row: u32,
    column_absolute: bool,
    row_absolute: bool,
}

/// `formula` with each A1 reference outside strings and quoted sheet names
/// moved where `place` says (column, row); `None`, or a place off the grid,
/// becomes `#REF!`.
fn map_references(formula: &str, place: impl Fn(&FoundReference) -> Option<(u32, u32)>) -> String {
    let bytes = formula.as_bytes();
    let mut output = String::with_capacity(formula.len());
    let mut index = 0usize;
    let mut in_string = false;
    let mut in_sheet_name = false;

    while index < bytes.len() {
        let byte = bytes[index];
        if in_string {
            if byte == b'"' {
                output.push('"');
                index += 1;
                if bytes.get(index) == Some(&b'"') {
                    output.push('"');
                    index += 1;
                } else {
                    in_string = false;
                }
            } else {
                let character = formula[index..].chars().next().expect("formula character");
                output.push(character);
                index += character.len_utf8();
            }
            continue;
        }
        if in_sheet_name {
            if byte == b'\'' {
                output.push('\'');
                index += 1;
                if bytes.get(index) == Some(&b'\'') {
                    output.push('\'');
                    index += 1;
                } else {
                    in_sheet_name = false;
                }
            } else {
                let character = formula[index..].chars().next().expect("formula character");
                output.push(character);
                index += character.len_utf8();
            }
            continue;
        }
        if byte == b'"' {
            output.push('"');
            index += 1;
            in_string = true;
            continue;
        }
        if byte == b'[' {
            let end = crate::formula::bracket_end(formula, index);
            output.push_str(&formula[index..end]);
            index = end;
            continue;
        }
        if byte == b'\'' {
            output.push('\'');
            index += 1;
            in_sheet_name = true;
            continue;
        }
        if let Some((end, translated)) = translated_reference(formula, index, &place) {
            output.push_str(&translated);
            index = end;
            continue;
        }

        let character = formula[index..]
            .chars()
            .next()
            .expect("index is inside formula");
        output.push(character);
        index += character.len_utf8();
    }
    output
}

fn translated_reference(
    formula: &str,
    start: usize,
    place: &impl Fn(&FoundReference) -> Option<(u32, u32)>,
) -> Option<(usize, String)> {
    let bytes = formula.as_bytes();
    let previous = start
        .checked_sub(1)
        .and_then(|index| bytes.get(index))
        .copied();
    if previous.is_some_and(is_name_byte) || previous == Some(b'[') {
        return None;
    }

    let mut index = start;
    let column_absolute = bytes.get(index) == Some(&b'$');
    index += usize::from(column_absolute);
    let column_start = index;
    while bytes.get(index).is_some_and(u8::is_ascii_alphabetic) {
        index += 1;
    }
    if index == column_start {
        return None;
    }

    let row_absolute = bytes.get(index) == Some(&b'$');
    index += usize::from(row_absolute);
    let row_start = index;
    while bytes.get(index).is_some_and(u8::is_ascii_digit) {
        index += 1;
    }
    if index == row_start {
        return None;
    }

    let following = bytes.get(index).copied();
    if following.is_some_and(is_name_byte)
        || matches!(following, Some(b'!') | Some(b'[') | Some(b']') | Some(b'('))
    {
        return None;
    }

    let column = column_number(&formula[column_start..row_start - usize::from(row_absolute)])?;
    let row = formula[row_start..index]
        .parse::<u32>()
        .ok()?
        .checked_sub(1)?;
    // XFD1048576 is the edge of an OOXML worksheet. Tokens outside it are
    // names or function identifiers, not cell references.
    if column > 16_383 || row > 1_048_575 {
        return None;
    }
    let Some((column, row)) = place(&FoundReference {
        column,
        row,
        column_absolute,
        row_absolute,
    }) else {
        return Some((index, "#REF!".to_string()));
    };
    if column > 16_383 || row > 1_048_575 {
        return Some((index, "#REF!".to_string()));
    }

    let mut translated = String::new();
    if column_absolute {
        translated.push('$');
    }
    translated.push_str(&column_label(column));
    if row_absolute {
        translated.push('$');
    }
    translated.push_str(&(row + 1).to_string());
    Some((index, translated))
}

fn is_name_byte(byte: u8) -> bool {
    byte >= 0x80 || byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'.')
}

fn column_number(letters: &str) -> Option<u32> {
    let mut column = 0u32;
    for byte in letters.bytes() {
        let digit = u32::from(byte.to_ascii_uppercase().checked_sub(b'A')?) + 1;
        column = column.checked_mul(26)?.checked_add(digit)?;
    }
    column.checked_sub(1)
}

fn column_label(index: u32) -> String {
    let mut label = Vec::new();
    let mut remaining = u64::from(index) + 1;
    while remaining > 0 {
        label.push(b'A' + ((remaining - 1) % 26) as u8);
        remaining = (remaining - 1) / 26;
    }
    label.reverse();
    String::from_utf8(label).expect("ASCII column label")
}

fn shift_axis(axis: u32, delta: i64) -> Option<u32> {
    u32::try_from(i64::from(axis) + delta).ok()
}

pub(crate) fn resolve_value(
    cell_type: CellType,
    raw: Option<&str>,
    inline_text: &str,
    shared_strings: &[String],
) -> CellValue {
    match cell_type {
        CellType::InlineString => {
            if inline_text.is_empty() {
                CellValue::Empty
            } else {
                CellValue::Text(inline_text.to_string())
            }
        }
        CellType::SharedString => match raw.and_then(|value| value.trim().parse::<usize>().ok()) {
            Some(index) => CellValue::Text(shared_strings.get(index).cloned().unwrap_or_default()),
            None => CellValue::Empty,
        },
        CellType::FormulaString => match raw {
            Some(value) => CellValue::Text(crate::xstring::decode_xstring(value)),
            None => CellValue::Empty,
        },
        CellType::Date => match raw {
            Some(value) => CellValue::Text(value.to_string()),
            None => CellValue::Empty,
        },
        CellType::Bool => match raw.map(str::trim) {
            Some("1" | "true") => CellValue::Bool(true),
            Some("0" | "false") => CellValue::Bool(false),
            _ => CellValue::Empty,
        },
        CellType::Error => match raw {
            Some(value) => CellValue::Error(value.to_string()),
            None => CellValue::Empty,
        },
        CellType::Number => match raw.and_then(|value| value.trim().parse::<f64>().ok()) {
            Some(number) => CellValue::Number(number),
            None => CellValue::Empty,
        },
    }
}

fn parse_column(element: &BytesStart<'_>) -> Result<Option<ColumnSpan>> {
    let mut first = None;
    let mut last = None;
    let mut width_chars = None;
    let mut custom_width = false;
    let mut hidden = false;
    let mut style_index = None;
    for attribute in element.attributes() {
        let attribute = attribute?;
        let value = attribute.unescape_value()?;
        match local_name(attribute.key.as_ref()) {
            b"min" => {
                first = value
                    .parse::<u32>()
                    .ok()
                    .map(|index| index.saturating_sub(1))
            }
            b"max" => {
                last = value
                    .parse::<u32>()
                    .ok()
                    .map(|index| index.saturating_sub(1))
            }
            b"width" => width_chars = parse_size(&value),
            b"customWidth" => custom_width = value != "0" && value != "false",
            b"hidden" => hidden = value != "0" && value != "false",
            b"style" => style_index = value.parse().ok(),
            _ => {}
        }
    }
    let (Some(first), Some(last)) = (first, last) else {
        return Ok(None);
    };
    Ok(Some(ColumnSpan {
        first,
        last,
        width_chars,
        custom_width,
        hidden,
        style_index,
    }))
}

/// A row's or column's `outlineLevel` (clamped to Excel's 7) and whether it
/// is `collapsed`.
fn outline_attributes(element: &BytesStart<'_>) -> Result<(u8, bool)> {
    let level = attribute_value(element, b"outlineLevel")?
        .and_then(|value| value.parse::<u8>().ok())
        .unwrap_or(0)
        .min(7);
    let collapsed = attribute_value(element, b"collapsed")?
        .is_some_and(|value| value != "0" && value != "false");
    Ok((level, collapsed))
}

fn parse_row(element: &BytesStart<'_>, fallback_index: u32, sheet: &Sheet) -> Result<Row> {
    let mut index = None;
    let mut height_points = None;
    let mut custom_height = sheet.default_row_custom_height;
    let mut custom_format = false;
    let mut hidden = sheet.default_rows_hidden;
    let mut style_index = None;
    for attribute in element.attributes() {
        let attribute = attribute?;
        let value = attribute.unescape_value()?;
        match local_name(attribute.key.as_ref()) {
            b"r" => {
                index = value
                    .parse::<u32>()
                    .ok()
                    .map(|index| index.saturating_sub(1))
            }
            b"ht" => height_points = parse_size(&value),
            b"customHeight" => custom_height = value != "0" && value != "false",
            b"customFormat" => custom_format = value != "0" && value != "false",
            b"hidden" => hidden = value != "0" && value != "false",
            b"s" => style_index = value.parse().ok(),
            _ => {}
        }
    }
    Ok(Row {
        index: index.unwrap_or(fallback_index),
        height_points,
        custom_height,
        custom_format,
        hidden,
        style_index,
        cells: Vec::new(),
    })
}

fn attribute_value(element: &BytesStart<'_>, key: &[u8]) -> Result<Option<String>> {
    for attribute in element.attributes() {
        let attribute = attribute?;
        if local_name(attribute.key.as_ref()) == key {
            return Ok(Some(attribute.unescape_value()?.into_owned()));
        }
    }
    Ok(None)
}

/// [`attribute_value`] for several keys in one reading of the tag. Every cell
/// of a sheet is asked for the same few.
fn attribute_values<'b, const N: usize>(
    element: &'b BytesStart<'_>,
    keys: [&[u8]; N],
) -> Result<[Option<Cow<'b, str>>; N]> {
    let mut values = [const { None }; N];
    for attribute in element.attributes() {
        let attribute = attribute?;
        let name = local_name(attribute.key.as_ref());
        if let Some(index) = keys.iter().position(|key| *key == name) {
            if values[index].is_none() {
                values[index] = Some(match attribute.value {
                    Cow::Borrowed(raw) if !raw.contains(&b'&') => String::from_utf8_lossy(raw),
                    _ => Cow::Owned(attribute.unescape_value()?.into_owned()),
                });
            }
        }
    }
    Ok(values)
}

/// The text an entity reference stands for.
///
/// `quick-xml` reports `&amp;` as its own event rather than as text, so a
/// parser that only handles `Event::Text` silently drops every `&`, `<` and
/// `>` a cell contains.
fn decoded_reference(reference: &quick_xml::events::BytesRef<'_>) -> Option<String> {
    let name = reference.decode().ok()?;
    quick_xml::escape::unescape(&format!("&{name};"))
        .ok()
        .map(|text| text.into_owned())
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_size_is_a_finite_number() {
        assert_eq!(super::parse_size("18.75"), Some(18.75));
        for value in ["NaN", "inf", "-infinity", "1e999", "", "あ"] {
            assert_eq!(super::parse_size(value), None, "{value}");
        }
    }

    #[test]
    fn formula_sources_share_only_proven_legacy_array_text() {
        use super::*;
        let xml = r#"<worksheet><sheetData><row r="1"><c r="A1"><f t="array" ref="A1:A3">SUM(B1, 2)</f><v>7</v></c><c r="B1"><v>5</v></c><c r="C1" cm="1"><f t="array" ref="C1:C3">SEQUENCE(3)</f></c><c r="D1"><f>1+2</f></c></row></sheetData></worksheet>"#;
        let sheet = parse_sheet("Sheet1", "xl/worksheets/sheet1.xml", xml, &[]).unwrap();
        assert_eq!(
            sheet.formula_source_at(CellRef::new(0, 2)),
            Some((CellRef::new(0, 0), "SUM(B1, 2)"))
        );
        assert!(sheet.cell_at(CellRef::new(0, 2)).is_none());
        assert!(sheet.formula_source_at(CellRef::new(2, 2)).is_none());
        assert!(sheet.formula_source_at(CellRef::new(1, 0)).is_none());
        assert_eq!(
            sheet.formula_source_at(CellRef::new(3, 0)),
            Some((CellRef::new(3, 0), "1+2"))
        );
    }

    #[test]
    fn array_identity_requires_a_resolved_dynamic_flag() {
        use super::*;
        for (attribute, flags, expected) in [
            ("", None, ArrayFormulaKind::Legacy),
            ("cm=\"1\"", None, ArrayFormulaKind::Unknown),
            (
                "cm=\"1\"",
                Some(&[Some(true)][..]),
                ArrayFormulaKind::Dynamic,
            ),
            (
                "cm=\"1\"",
                Some(&[Some(false)][..]),
                ArrayFormulaKind::Legacy,
            ),
            ("cm=\"1\"", Some(&[None][..]), ArrayFormulaKind::Unknown),
            (
                "cm=\"0\"",
                Some(&[Some(true)][..]),
                ArrayFormulaKind::Unknown,
            ),
            (
                "cm=\"2\"",
                Some(&[Some(true)][..]),
                ArrayFormulaKind::Unknown,
            ),
            (
                "cm=\"bad\"",
                Some(&[Some(true)][..]),
                ArrayFormulaKind::Unknown,
            ),
        ] {
            let xml = format!(
                r#"<worksheet><sheetData><row r="1"><c r="A1" {attribute}><f t="array" ref="A1:A2">SEQUENCE(2)</f><v>1</v></c></row></sheetData></worksheet>"#
            );
            let ParsedSheet { sheet, .. } = parse_sheet_noting_order(
                "Sheet1",
                "xl/worksheets/sheet1.xml",
                &xml,
                &[],
                &Relationships::default(),
                flags,
                &std::collections::BTreeMap::new(),
            )
            .unwrap();
            assert_eq!(sheet.array_formulas[0].kind, expected, "{attribute}");
        }
    }
    use super::translate_formula as translate_shared_formula;
    use crate::CellRef;

    #[test]
    fn empty_formula_text_cache_is_distinct_from_missing_cache() {
        let xml = r#"<worksheet><sheetData><row r="1">
            <c r="A1" t="str"><f>""</f><v/></c>
            <c r="B1" t="str"><f>""</f><v></v></c>
            <c r="C1" t="str"><f>""</f></c>
            <c r="D1"><f>2</f><v/></c>
        </row></sheetData></worksheet>"#;
        let sheet = super::parse_sheet("Sheet1", "xl/worksheets/sheet1.xml", xml, &[]).unwrap();
        let values: Vec<_> = sheet.rows[0]
            .cells
            .iter()
            .map(|cell| cell.value.clone())
            .collect();
        assert_eq!(
            values,
            [
                crate::CellValue::Text(String::new()),
                crate::CellValue::Text(String::new()),
                crate::CellValue::Empty,
                crate::CellValue::Empty,
            ]
        );
    }

    #[test]
    fn rich_text_escapes_are_decoded_before_joining_runs() {
        let runs = "<r><t>_x00</t></r><r><t>41_</t></r><r><t>_x0042_</t></r><r><t>_x005F_x0043_</t></r><r><t>_x00<![CDATA[44]]>_</t></r>";
        let xml = format!("<sst xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\"><si>{runs}</si></sst>");
        let strings = crate::shared_strings::parse_shared_strings(&xml).unwrap();
        assert_eq!(strings, ["_x0041_B_x0043_D"]);
        let rich = crate::rich_text::parse_shared_runs(&xml).unwrap();
        let joined: String = rich[0]
            .as_ref()
            .unwrap()
            .iter()
            .map(|run| run.text.as_str())
            .collect();
        assert_eq!(joined, strings[0]);

        let xml = format!("<worksheet xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\"><sheetData><row r=\"1\"><c r=\"A1\" t=\"inlineStr\"><is>{runs}</is></c></row></sheetData></worksheet>");
        let sheet = super::parse_sheet("Sheet1", "xl/worksheets/sheet1.xml", &xml, &[]).unwrap();
        assert_eq!(
            sheet.rows[0].cells[0].value,
            crate::CellValue::Text(strings[0].clone())
        );
    }

    #[test]
    fn shared_formula_translation_respects_formula_tokens() {
        let translated = translate_shared_formula(
            r#""A1"+'売 上'!A1+LOG10(A1)+$A1+A$1+$A$1+日本語A1"#,
            CellRef::new(0, 0),
            CellRef::new(1, 1),
        );
        assert_eq!(
            translated,
            r#""A1"+'売 上'!B2+LOG10(B2)+$A2+B$1+$A$1+日本語A1"#
        );
    }

    #[test]
    fn a_shared_reference_shifted_past_the_grid_becomes_ref_error() {
        assert_eq!(
            translate_shared_formula("A1", CellRef::new(1, 1), CellRef::new(0, 0)),
            "#REF!"
        );
        assert_eq!(
            translate_shared_formula("XFD1048576", CellRef::new(0, 0), CellRef::new(1, 1)),
            "#REF!"
        );
    }
}
