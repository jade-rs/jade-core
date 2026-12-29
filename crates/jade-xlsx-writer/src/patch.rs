//! Splicing cells into a worksheet part.
//!
//! The part is edited as text at byte ranges rather than reparsed and
//! reserialised, so everything the edits do not touch — attribute order,
//! whitespace, elements this crate has never heard of — comes back exactly as
//! it was.

use std::collections::{BTreeMap, HashMap, HashSet};

use quick_xml::events::Event;
use quick_xml::name::QName;
use quick_xml::Reader;

use crate::{CellEdit, NewValue, Result, WriteError};
use jade_xlsx_reader::{CellRange, CellRef};

/// A change to make to the original text: replace `[start, end)` with `text`.
/// A zero-width range is an insertion.
pub(crate) struct Splice {
    pub(crate) start: usize,
    pub(crate) end: usize,
    pub(crate) text: String,
}

/// Applies `edits` to a worksheet part.
pub fn patch_sheet(xml: &str, edits: &[CellEdit]) -> Result<String> {
    patch_sheet_known(xml, edits, false).map(|(patched, _)| patched)
}

/// [`patch_sheet`] for a sheet the caller knows to be in order already —
/// one this writer produced — which is then read only as far as the edits
/// reach rather than through to its end. Also says whether what it returns
/// is in order, for the caller to know next time.
pub fn patch_sheet_known(xml: &str, edits: &[CellEdit], ordered: bool) -> Result<(String, bool)> {
    for edit in edits {
        if edit.reference.column >= jade_xlsx_reader::model::MAX_COLUMN_COUNT
            || edit.reference.row >= jade_xlsx_reader::model::MAX_ROW_COUNT
        {
            return Err(WriteError::CellOutOfBounds {
                column: edit.reference.column,
                row: edit.reference.row,
            });
        }
        let number = match &edit.value {
            NewValue::Number(number)
            | NewValue::FormulaCached {
                cached: jade_xlsx_reader::CellValue::Number(number),
                ..
            } => Some(number),
            _ => None,
        };
        if number.is_some_and(|number| !number.is_finite()) {
            return Err(WriteError::NonFiniteNumber {
                column: edit.reference.column,
                row: edit.reference.row,
            });
        }
        if let NewValue::Formula(formula) | NewValue::FormulaCached { formula, .. } = &edit.value {
            if formula.trim().is_empty() {
                return Err(WriteError::EmptyFormula {
                    column: edit.reference.column,
                    row: edit.reference.row,
                });
            }
        }
        // Text goes through the `_xHHHH_` escape below, so any character can
        // be written; a formula has no such escape, so XML's own limits apply.
        if let NewValue::Formula(text) | NewValue::FormulaCached { formula: text, .. } = &edit.value
        {
            if let Some(character) = text
                .chars()
                .find(|character| !is_xml_10_character(*character))
            {
                return Err(WriteError::InvalidXmlCharacter {
                    column: edit.reference.column,
                    row: edit.reference.row,
                    codepoint: character as u32,
                });
            }
        }
    }

    if let Some(patched) = patch_styles_in_place(xml, edits)? {
        debug_assert_eq!(
            Some(&(patched.clone(), true)),
            patch_checked(xml, edits, ordered).ok().as_ref(),
            "tags given a style one by one read as the walk writes them"
        );
        return Ok((patched, true));
    }
    patch_checked(xml, edits, ordered)
}

/// Edits that only give another style to cells the sheet has, in a sheet
/// whose cells one scan finds. `None` for anything else, and for so few edits
/// that walking up to them costs less than the scan.
fn patch_styles_in_place(xml: &str, edits: &[CellEdit]) -> Result<Option<String>> {
    if edits.len() < 256
        || !edits
            .iter()
            .all(|edit| matches!(edit.value, NewValue::Unchanged) && edit.style_index.is_some())
    {
        return Ok(None);
    }
    let Some(grid) = jade_xlsx_reader::cell_content::plain_spans(xml)? else {
        return Ok(None);
    };
    let key = |at: CellRef| (at.row, at.column);
    // The last edit of a cell wins.
    let styles: BTreeMap<_, _> = edits
        .iter()
        .map(|edit| (key(edit.reference), edit.style_index.unwrap_or_default()))
        .collect();
    let mut patched = String::with_capacity(xml.len() + xml.len() / 16);
    let mut copied = 0;
    let mut spans = grid.cells.iter();
    for (at, style) in styles {
        let Some(cell) = spans
            .find(|span| key(span.at) >= at)
            .filter(|span| key(span.at) == at)
        else {
            return Ok(None);
        };
        let Some(length) = crate::sort::tag_end(&xml[cell.start..cell.end]) else {
            return Ok(None);
        };
        let head = &xml[cell.start..cell.start + length];
        patched.push_str(&xml[copied..cell.start]);
        push_head(&mut patched, head, &mut [(" s=\"", &style.to_string())]);
        copied = cell.start + head.len();
    }
    patched.push_str(&xml[copied..]);
    Ok(Some(patched))
}

/// Adds `head`, an opening tag from a grid that needs no interpretation, with
/// attributes set: each given as the text up to its value (` r="`), which in
/// such a tag stands nowhere else, and a value that needs no escaping. An
/// attribute the tag lacks goes at its end.
pub(crate) fn push_head(out: &mut String, head: &str, updates: &mut [(&str, &str)]) {
    let close = head.len() - if head.ends_with("/>") { 2 } else { 1 };
    let bytes = head.as_bytes();
    // Every key starts with the space before its attribute.
    let place = |key: &str| {
        (0..close)
            .find(|&at| bytes[at] == b' ' && bytes[at..].starts_with(key.as_bytes()))
            .map_or(close, |at| at + key.len())
    };
    if updates.len() > 1 {
        updates.sort_by_cached_key(|(key, _)| place(key));
    }
    let mut copied = 0;
    for (key, value) in updates {
        let at = place(key);
        out.push_str(&head[copied..at]);
        copied = at;
        if at == close {
            out.push_str(key);
            out.push_str(value);
            out.push('"');
        } else {
            out.push_str(value);
            copied += bytes[at..]
                .iter()
                .position(|byte| *byte == b'"')
                .unwrap_or(0);
        }
    }
    out.push_str(&head[copied..]);
}

/// [`patch_sheet_known`] once the edits are known to be writable.
fn patch_checked(xml: &str, edits: &[CellEdit], ordered: bool) -> Result<(String, bool)> {
    // Replacing one member of a shared formula leaves the other members
    // pointing at a group that no longer describes them. Expand only groups
    // touched by the edit, keeping each cell's cached <v> unchanged.
    let expanded = detach_edited_shared_formulas(xml, edits)?;
    let expanded = patch_compatible_cells(&expanded, edits)?;
    // A sheet whose rows or cells are already out of order — some writers
    // leave them so — is put in order first: Excel drops such a sheet's
    // cells when it repairs the file, and the splices below assume order.
    let through = edits.iter().map(|edit| edit.reference.row).max();
    let source = match through {
        Some(last) if ordered && !expanded.contains("AlternateContent") => {
            jade_xlsx_reader::cell_content::worksheet_source_through(&expanded, last)?
        }
        _ => jade_xlsx_reader::cell_content::worksheet_source(&expanded)?,
    };
    let in_order = source.is_ordered();
    let ordered = if source.is_ordered() {
        None
    } else {
        order_sheet_data(&expanded, &source)?
    };
    let ordered_now = ordered.is_some();
    let xml = ordered.as_deref().unwrap_or(expanded.as_str());

    // Rows and columns in order, because cells and rows have to stay sorted:
    // Excel reads a sheet whose rows are out of order as corrupt.
    let mut pending: BTreeMap<u32, BTreeMap<u32, &CellEdit>> = BTreeMap::new();
    for edit in edits {
        pending
            .entry(edit.reference.row)
            .or_default()
            .insert(edit.reference.column, edit);
    }

    // The sheet's structure was found above; only a reordered sheet has to
    // be read for it again.
    let owned = if ordered.is_some() {
        jade_xlsx_reader::cell_content::worksheet_source(xml)?
    } else {
        source
    };
    let mut reader = Reader::from_str(xml);
    reader.config_mut().trim_text(false);
    let mut splices: Vec<Splice> = Vec::new();
    let mut current_row: Option<(u32, BTreeMap<u32, &CellEdit>, String, u32)> = None;
    let mut in_sheet_data = false;
    let mut saw_sheet_data = false;
    let mut sheet_data_prefix = String::new();
    let mut next_row_index = 0u32;
    let mut buf = Vec::new();

    loop {
        // Every edit placed, and the rows left in order: the rest of the
        // sheet stays as it is, so there is no need to read it.
        if in_sheet_data && pending.is_empty() && current_row.is_none() {
            break;
        }
        let start = reader.buffer_position() as usize;
        let event = reader.read_event_into(&mut buf)?;
        match event {
            Event::Start(ref element) | Event::Empty(ref element)
                if owned.owns_start(start) && local(element.name().as_ref()) == b"dimension" =>
            {
                let empty = matches!(event, Event::Empty(_));
                if let Some(original) =
                    cell_attribute(element, b"ref")?.and_then(|value| CellRange::parse(&value).ok())
                {
                    let expanded = expand_range(original, edits);
                    if expanded != original {
                        splices.push(Splice {
                            start,
                            end: reader.buffer_position() as usize,
                            text: element_with_ref(element, expanded, empty)?,
                        });
                    }
                }
            }
            Event::Start(ref element)
                if owned.owns_start(start) && local(element.name().as_ref()) == b"sheetData" =>
            {
                in_sheet_data = true;
                saw_sheet_data = true;
                sheet_data_prefix = namespace_prefix(element.name().as_ref());
            }
            Event::Empty(ref element)
                if owned.owns_start(start) && local(element.name().as_ref()) == b"sheetData" =>
            {
                // An empty sheet: everything goes inside a `<sheetData>` that
                // has to be opened first.
                saw_sheet_data = true;
                let end = reader.buffer_position() as usize;
                let prefix = namespace_prefix(element.name().as_ref());
                let mut text = element_head(element)?;
                for (row, cells) in std::mem::take(&mut pending) {
                    text.push_str(&row_xml(row, &cells, &prefix));
                }
                text.push_str("</");
                text.push_str(&qualified_name(element.name().as_ref()));
                text.push('>');
                splices.push(Splice { start, end, text });
            }
            Event::Start(ref element) | Event::Empty(ref element)
                if owned.owns_start(start)
                    && in_sheet_data
                    && local(element.name().as_ref()) == b"row" =>
            {
                let empty = matches!(event, Event::Empty(_));
                let row_prefix = namespace_prefix(element.name().as_ref());
                let index = cell_attribute(element, b"r")?
                    .and_then(|value| value.parse::<u32>().ok())
                    .filter(|value| *value > 0)
                    .map(|value| value - 1)
                    .unwrap_or(next_row_index);
                next_row_index = index.saturating_add(1);

                // Rows the file does not have, that sort before this one.
                let mut text = String::new();
                while let Some(first) = pending.keys().next().copied() {
                    if first >= index {
                        break;
                    }
                    let cells = pending.remove(&first).expect("a row");
                    text.push_str(&row_xml(first, &cells, &row_prefix));
                }
                if !text.is_empty() {
                    splices.push(Splice {
                        start,
                        end: start,
                        text,
                    });
                }

                let cells = pending.remove(&index).unwrap_or_default();
                if empty {
                    // `<row r="3"/>` with cells to add: reopen it.
                    if !cells.is_empty() {
                        let end = reader.buffer_position() as usize;
                        let mut text = element_head(element)?;
                        for (column, edit) in &cells {
                            text.push_str(&cell_xml(
                                CellRef::new(*column, index),
                                edit,
                                None,
                                &row_prefix,
                            ));
                        }
                        text.push_str("</");
                        text.push_str(&qualified_name(element.name().as_ref()));
                        text.push('>');
                        splices.push(Splice { start, end, text });
                    }
                } else if cells.is_empty() {
                    // Nothing to write in this row: pass over its cells.
                    reader.read_to_end_into(element.name(), &mut Vec::new())?;
                } else {
                    current_row = Some((index, cells, row_prefix, 0));
                }
            }
            Event::Start(ref element) | Event::Empty(ref element)
                if owned.owns_start(start)
                    && current_row.is_some()
                    && local(element.name().as_ref()) == b"c" =>
            {
                let empty = matches!(event, Event::Empty(_));
                let name_bytes = element.name().as_ref().to_vec();
                let cell_prefix = namespace_prefix(&name_bytes);
                let (row, cells, row_prefix, next_column) = current_row.as_mut().expect("a row");
                let row = *row;
                let reference = match cell_attribute(element, b"r")? {
                    Some(value) => {
                        CellRef::parse(&value).unwrap_or_else(|_| CellRef::new(*next_column, row))
                    }
                    None => CellRef::new(*next_column, row),
                };
                *next_column = reference.column.saturating_add(1);

                // Cells that sort before this one.
                let mut text = String::new();
                while let Some(first) = cells.keys().next().copied() {
                    if first >= reference.column {
                        break;
                    }
                    let edit = cells.remove(&first).expect("a cell");
                    text.push_str(&cell_xml(CellRef::new(first, row), edit, None, row_prefix));
                }
                if !text.is_empty() {
                    splices.push(Splice {
                        start,
                        end: start,
                        text,
                    });
                }

                if let Some(edit) = cells.remove(&reference.column) {
                    if matches!(edit.value, NewValue::Unchanged) {
                        // Only the opening tag changes; the content is left
                        // to the reader, which walks through it untouched.
                        if let Some(style) = edit.style_index {
                            splices.push(Splice {
                                start,
                                end: reader.buffer_position() as usize,
                                text: element_head_with_style(element, &style.to_string(), empty)?,
                            });
                        }
                    } else {
                        // The style index moves to the replacement, so a
                        // value written into a formatted cell keeps its
                        // format unless the edit brings its own.
                        let style = cell_attribute(element, b"s")?;
                        if !empty {
                            reader.read_to_end_into(QName(&name_bytes), &mut Vec::new())?;
                        }
                        let end = reader.buffer_position() as usize;
                        splices.push(Splice {
                            start,
                            end,
                            text: preserve_namespaces(
                                cell_xml(reference, edit, style.as_deref(), &cell_prefix),
                                element,
                            )?,
                        });
                    }
                }
            }
            Event::End(ref element)
                if owned.owns_end(start) && local(element.name().as_ref()) == b"row" =>
            {
                if let Some((row, cells, prefix, _)) = current_row.take() {
                    let mut text = String::new();
                    for (column, edit) in &cells {
                        text.push_str(&cell_xml(CellRef::new(*column, row), edit, None, &prefix));
                    }
                    if !text.is_empty() {
                        splices.push(Splice {
                            start,
                            end: start,
                            text,
                        });
                    }
                }
            }
            Event::End(ref element)
                if owned.owns_end(start) && local(element.name().as_ref()) == b"sheetData" =>
            {
                in_sheet_data = false;
                let mut text = String::new();
                for (row, cells) in std::mem::take(&mut pending) {
                    text.push_str(&row_xml(row, &cells, &sheet_data_prefix));
                }
                if !text.is_empty() {
                    splices.push(Splice {
                        start,
                        end: start,
                        text,
                    });
                }
            }
            Event::Eof => break,
            _ => {}
        }
        buf.clear();
    }

    if !saw_sheet_data {
        return Err(WriteError::NoSheetData("the worksheet".to_string()));
    }

    // In order as it came, or put in order above; edits keep it so.
    let reordered = ordered_now;
    Ok((apply(xml, splices), in_order || reordered))
}

fn patch_compatible_cells(xml: &str, edits: &[CellEdit]) -> Result<String> {
    if !xml.contains("AlternateContent") || edits.is_empty() {
        return Ok(xml.to_string());
    }
    let by_cell: HashMap<_, _> = edits.iter().map(|edit| (edit.reference, edit)).collect();
    let mut splices = Vec::new();
    let references = by_cell.keys().copied().collect();
    for source in jade_xlsx_reader::cell_content::compatible_cells(xml, &references)? {
        if source.selected {
            continue;
        }
        let Some(edit) = by_cell.get(&source.reference) else {
            continue;
        };
        let mut reader = Reader::from_str(&xml[source.range.start..source.head_end]);
        let event = reader.read_event()?;
        let (Event::Start(ref element) | Event::Empty(ref element)) = event else {
            continue;
        };
        if matches!(edit.value, NewValue::Unchanged) {
            if let Some(style) = edit.style_index {
                splices.push(Splice {
                    start: source.range.start,
                    end: source.head_end,
                    text: element_head_with_style(
                        element,
                        &style.to_string(),
                        matches!(event, Event::Empty(_)),
                    )?,
                });
            }
        } else {
            let style = cell_attribute(element, b"s")?;
            let prefix = namespace_prefix(element.name().as_ref());
            splices.push(Splice {
                start: source.range.start,
                end: source.range.end,
                text: preserve_namespaces(
                    cell_xml(source.reference, edit, style.as_deref(), &prefix),
                    element,
                )?,
            });
        }
    }
    Ok(apply(xml, splices))
}

struct SharedFormulaTag {
    reference: CellRef,
    index: u32,
    start: usize,
    end: usize,
    prefix: String,
    namespaces: String,
}

/// Whether `keys` rise strictly.
fn ascending(keys: impl Iterator<Item = Option<u32>>) -> bool {
    let mut last = None;
    for key in keys {
        if last.is_some() && key <= last {
            return false;
        }
        last = key;
    }
    true
}

/// An element of `<sheetData>` or a `<row>`: where it is in the text, and
/// the row or column its `r` names.
struct Span {
    start: usize,
    end: usize,
    key: Option<u32>,
}

/// The sheet with `<sheetData>`'s rows sorted by row and each row's cells by
/// column, or `None` when they already are (or cannot be sorted safely: an
/// element without an `r`, or anything else among them).
fn order_sheet_data(
    xml: &str,
    owned: &jade_xlsx_reader::cell_content::WorksheetSource,
) -> Result<Option<String>> {
    let mut reader = Reader::from_str(xml);
    reader.config_mut().trim_text(false);
    let mut buf = Vec::new();
    let mut depth_in_data: Option<usize> = None;
    let mut data_span: Option<(usize, usize)> = None;
    let mut rows: Vec<(Span, Vec<Span>, usize, usize)> = Vec::new();
    let mut row_inner_start = 0;
    let mut cell_start = 0;
    let mut cell_key = None;
    loop {
        let start = reader.buffer_position() as usize;
        let event = reader.read_event_into(&mut buf)?;
        let end = reader.buffer_position() as usize;
        match (&event, depth_in_data) {
            (Event::Eof, _) => break,
            (Event::Start(element), None)
                if owned.owns_start(start) && local(element.name().as_ref()) == b"sheetData" =>
            {
                depth_in_data = Some(0);
                data_span = Some((end, end));
            }
            (Event::End(element), Some(0))
                if owned.owns_end(start) && local(element.name().as_ref()) == b"sheetData" =>
            {
                if let Some((inner, _)) = data_span {
                    data_span = Some((inner, start));
                }
                depth_in_data = None;
            }
            (Event::Start(element) | Event::Empty(element), Some(0)) => {
                if !owned.owns_start(start) || local(element.name().as_ref()) != b"row" {
                    return Ok(None);
                }
                let key = cell_attribute(element, b"r")?.and_then(|value| value.parse().ok());
                if key.is_none() {
                    return Ok(None);
                }
                let span = Span { start, end, key };
                if matches!(event, Event::Start(_)) {
                    depth_in_data = Some(1);
                    row_inner_start = end;
                }
                rows.push((span, Vec::new(), end, end));
            }
            (Event::End(element), Some(1))
                if owned.owns_end(start) && local(element.name().as_ref()) == b"row" =>
            {
                if let Some(row) = rows.last_mut() {
                    row.0.end = end;
                    row.2 = row_inner_start;
                    row.3 = start;
                }
                depth_in_data = Some(0);
            }
            (Event::Start(element) | Event::Empty(element), Some(1)) => {
                if !owned.owns_start(start) || local(element.name().as_ref()) != b"c" {
                    return Ok(None);
                }
                let key = cell_attribute(element, b"r")?
                    .and_then(|value| CellRange::parse(&value).ok())
                    .map(|range| range.start.column);
                if key.is_none() {
                    return Ok(None);
                }
                if matches!(event, Event::Empty(_)) {
                    if let Some(row) = rows.last_mut() {
                        row.1.push(Span { start, end, key });
                    }
                } else {
                    cell_start = start;
                    cell_key = key;
                    depth_in_data = Some(2);
                }
            }
            (Event::End(element), Some(2))
                if owned.owns_end(start) && local(element.name().as_ref()) == b"c" =>
            {
                if let Some(row) = rows.last_mut() {
                    row.1.push(Span {
                        start: cell_start,
                        end,
                        key: cell_key,
                    });
                }
                depth_in_data = Some(1);
            }
            (Event::Start(_), Some(depth)) if depth >= 2 => depth_in_data = Some(depth + 1),
            (Event::End(_), Some(depth)) if depth >= 3 => depth_in_data = Some(depth - 1),
            _ => {}
        }
        buf.clear();
    }
    let Some((inner_start, inner_end)) = data_span else {
        return Ok(None);
    };
    let rows_sorted = ascending(rows.iter().map(|row| row.0.key));
    let cells_sorted = rows
        .iter()
        .all(|row| ascending(row.1.iter().map(|cell| cell.key)));
    if rows_sorted && cells_sorted {
        return Ok(None);
    }
    let mut order: Vec<usize> = (0..rows.len()).collect();
    order.sort_by_key(|&index| rows[index].0.key);
    if order
        .windows(2)
        .any(|pair| rows[pair[0]].0.key == rows[pair[1]].0.key)
    {
        // Two rows with one number: which to keep is not this pass's call.
        return Ok(None);
    }
    let mut text = String::with_capacity(xml.len());
    text.push_str(&xml[..inner_start]);
    for index in order {
        let (row, cells, inner, inner_close) = &rows[index];
        let mut cells: Vec<&Span> = cells.iter().collect();
        if ascending(cells.iter().map(|cell| cell.key)) {
            text.push_str(&xml[row.start..row.end]);
            continue;
        }
        cells.sort_by_key(|cell| cell.key);
        text.push_str(&xml[row.start..*inner]);
        for cell in cells {
            text.push_str(&xml[cell.start..cell.end]);
        }
        text.push_str(&xml[*inner_close..row.end]);
    }
    text.push_str(&xml[inner_end..]);
    Ok(Some(text))
}

pub(crate) fn detach_edited_shared_formulas(xml: &str, edits: &[CellEdit]) -> Result<String> {
    if edits.is_empty() || !xml.contains("shared") {
        return Ok(xml.to_string());
    }

    let edited: HashSet<CellRef> = edits
        .iter()
        .filter(|edit| !matches!(edit.value, NewValue::Unchanged))
        .map(|edit| edit.reference)
        .collect();
    if edited.is_empty() {
        return Ok(xml.to_string());
    }
    let owned = jade_xlsx_reader::cell_content::worksheet_source(xml)?;
    let mut reader = Reader::from_str(xml);
    reader.config_mut().trim_text(false);
    let mut tags = Vec::new();
    let mut pending_formula: Option<SharedFormulaTag> = None;
    let mut next_row = 0u32;
    let mut current_row = None;
    let mut next_column = 0u32;
    let mut current_cell = None;
    let mut buf = Vec::new();

    loop {
        let start = reader.buffer_position() as usize;
        let event = reader.read_event_into(&mut buf)?;
        match event {
            Event::Start(ref element) | Event::Empty(ref element)
                if owned.owns_start(start) && local(element.name().as_ref()) == b"row" =>
            {
                let row = cell_attribute(element, b"r")?
                    .and_then(|value| value.parse::<u32>().ok())
                    .filter(|value| *value > 0)
                    .map(|value| value - 1)
                    .unwrap_or(next_row);
                next_row = row.saturating_add(1);
                current_row = Some(row);
                next_column = 0;
                if matches!(event, Event::Empty(_)) {
                    current_row = None;
                }
            }
            Event::Start(ref element) | Event::Empty(ref element)
                if owned.owns_start(start)
                    && current_row.is_some()
                    && local(element.name().as_ref()) == b"c" =>
            {
                let row = current_row.expect("inside row");
                let reference = cell_attribute(element, b"r")?
                    .and_then(|value| CellRef::parse(&value).ok())
                    .unwrap_or_else(|| CellRef::new(next_column, row));
                next_column = reference.column.saturating_add(1);
                current_cell = Some(reference);
                if matches!(event, Event::Empty(_)) {
                    current_cell = None;
                }
            }
            Event::Start(ref element) | Event::Empty(ref element)
                if owned.owns_start(start)
                    && current_cell.is_some()
                    && local(element.name().as_ref()) == b"f" =>
            {
                if cell_attribute(element, b"t")?.as_deref() == Some("shared") {
                    if let Some(index) =
                        cell_attribute(element, b"si")?.and_then(|value| value.parse::<u32>().ok())
                    {
                        let tag = SharedFormulaTag {
                            reference: current_cell.expect("inside cell"),
                            index,
                            start,
                            end: reader.buffer_position() as usize,
                            prefix: namespace_prefix(element.name().as_ref()),
                            namespaces: namespace_declarations(element)?,
                        };
                        if matches!(event, Event::Empty(_)) {
                            tags.push(tag);
                        } else {
                            pending_formula = Some(tag);
                        }
                    }
                }
            }
            Event::End(ref element)
                if owned.owns_end(start) && local(element.name().as_ref()) == b"f" =>
            {
                if let Some(mut tag) = pending_formula.take() {
                    tag.end = reader.buffer_position() as usize;
                    tags.push(tag);
                }
            }
            Event::End(ref element)
                if owned.owns_end(start) && local(element.name().as_ref()) == b"c" =>
            {
                current_cell = None;
            }
            Event::End(ref element)
                if owned.owns_end(start) && local(element.name().as_ref()) == b"row" =>
            {
                current_row = None;
            }
            Event::Eof => break,
            _ => {}
        }
        buf.clear();
    }

    let affected: HashSet<u32> = tags
        .iter()
        .filter(|tag| edited.contains(&tag.reference))
        .map(|tag| tag.index)
        .collect();
    if affected.is_empty() {
        return Ok(xml.to_string());
    }

    let sheet = jade_xlsx_reader::sheet::parse_sheet("", "", xml, &[])?;
    let formulas: HashMap<CellRef, &str> = sheet
        .rows
        .iter()
        .flat_map(|row| row.cells.iter())
        .filter_map(|cell| {
            cell.formula
                .as_deref()
                .map(|formula| (cell.reference, formula))
        })
        .collect();
    let splices = tags
        .into_iter()
        .filter(|tag| affected.contains(&tag.index))
        .filter_map(|tag| {
            let formula = formulas.get(&tag.reference)?;
            Some(Splice {
                start: tag.start,
                end: tag.end,
                text: format!(
                    "<{0}f{2}>{1}</{0}f>",
                    tag.prefix,
                    escape(formula),
                    tag.namespaces
                ),
            })
        })
        .collect();
    Ok(apply(xml, splices))
}

fn expand_range(range: CellRange, edits: &[CellEdit]) -> CellRange {
    let mut start = CellRef::new(
        range.start.column.min(range.end.column),
        range.start.row.min(range.end.row),
    );
    let mut end = CellRef::new(
        range.start.column.max(range.end.column),
        range.start.row.max(range.end.row),
    );
    for edit in edits {
        start.column = start.column.min(edit.reference.column);
        start.row = start.row.min(edit.reference.row);
        end.column = end.column.max(edit.reference.column);
        end.row = end.row.max(edit.reference.row);
    }
    CellRange { start, end }
}

fn element_with_ref(
    element: &quick_xml::events::BytesStart<'_>,
    range: CellRange,
    empty: bool,
) -> Result<String> {
    let mut out = String::from("<");
    out.push_str(&String::from_utf8_lossy(element.name().as_ref()));
    for attribute in element.attributes() {
        let attribute = attribute?;
        if local(attribute.key.as_ref()) == b"ref" {
            continue;
        }
        out.push(' ');
        out.push_str(&String::from_utf8_lossy(attribute.key.as_ref()));
        out.push_str("=\"");
        out.push_str(&escape(&attribute.unescape_value()?));
        out.push('"');
    }
    out.push_str(" ref=\"");
    out.push_str(&format_dimension(range));
    out.push_str(if empty { "\"/>" } else { "\">" });
    Ok(out)
}

fn format_dimension(range: CellRange) -> String {
    let start = format!(
        "{}{}",
        column_label(range.start.column),
        range.start.row + 1
    );
    if range.start == range.end {
        return start;
    }
    format!(
        "{start}:{}{}",
        column_label(range.end.column),
        range.end.row + 1
    )
}

pub(crate) fn is_xml_10_character(character: char) -> bool {
    matches!(
        character,
        '\u{9}' | '\u{A}' | '\u{D}'
            | '\u{20}'..='\u{D7FF}'
            | '\u{E000}'..='\u{FFFD}'
            | '\u{10000}'..='\u{10FFFF}'
    )
}

pub(crate) fn apply(xml: &str, mut splices: Vec<Splice>) -> String {
    splices.sort_by_key(|splice| (splice.start, splice.end));
    let mut out = String::with_capacity(xml.len());
    let mut cursor = 0usize;
    for splice in splices {
        if splice.start < cursor {
            continue;
        }
        out.push_str(&xml[cursor..splice.start]);
        out.push_str(&splice.text);
        cursor = splice.end.max(splice.start);
    }
    out.push_str(&xml[cursor..]);
    out
}

/// `<row r="3">…</row>` for a row the file does not have.
fn row_xml(row: u32, cells: &BTreeMap<u32, &CellEdit>, prefix: &str) -> String {
    let mut out = format!("<{prefix}row r=\"{}\">", row + 1);
    for (column, edit) in cells {
        out.push_str(&cell_xml(CellRef::new(*column, row), edit, None, prefix));
    }
    out.push_str(&format!("</{prefix}row>"));
    out
}

/// A cell element for `edit`. `existing_style` is the `s` of the cell being
/// replaced, which the edit's own style index overrides.
fn cell_xml(
    reference: CellRef,
    edit: &CellEdit,
    existing_style: Option<&str>,
    prefix: &str,
) -> String {
    let reference = format!("{}{}", column_label(reference.column), reference.row + 1);
    let style = match edit.style_index {
        Some(index) => format!(" s=\"{index}\""),
        None => existing_style
            .map(|style| format!(" s=\"{style}\""))
            .unwrap_or_default(),
    };
    match &edit.value {
        NewValue::Remove => String::new(),
        NewValue::Error(value) => format!("<{prefix}c r=\"{reference}\"{style} t=\"e\"><{prefix}v>{}</{prefix}v></{prefix}c>", escape(value)),
        NewValue::FormulaCached { formula, cached } => {
            use jade_xlsx_reader::CellValue;
            let (kind, value) = match cached {
                CellValue::Empty => ("", String::new()),
                CellValue::Number(value) => ("", format!("<{prefix}v>{}</{prefix}v>", number_text(*value))),
                CellValue::Text(value) => {
                    let space = if preserve_text_space(value) { " xml:space=\"preserve\"" } else { "" };
                    (" t=\"str\"", format!("<{prefix}v{space}>{}</{prefix}v>", escape(&jade_xlsx_reader::xstring::encode_xstring(value))))
                }
                CellValue::Bool(value) => (" t=\"b\"", format!("<{prefix}v>{}</{prefix}v>", u8::from(*value))),
                CellValue::Error(value) => (" t=\"e\"", format!("<{prefix}v>{}</{prefix}v>", escape(value))),
            };
            format!("<{prefix}c r=\"{reference}\"{style}{kind}><{prefix}f>{}</{prefix}f>{value}</{prefix}c>", escape(formula))
        }
        NewValue::Blank | NewValue::Unchanged => format!("<{prefix}c r=\"{reference}\"{style}/>"),
        NewValue::Number(number) => format!(
            "<{prefix}c r=\"{reference}\"{style}><{prefix}v>{}</{prefix}v></{prefix}c>",
            number_text(*number)
        ),
        NewValue::Bool(flag) => format!(
            "<{prefix}c r=\"{reference}\"{style} t=\"b\"><{prefix}v>{}</{prefix}v></{prefix}c>",
            u8::from(*flag)
        ),
        NewValue::Formula(formula) => format!(
            "<{prefix}c r=\"{reference}\"{style}><{prefix}f>{}</{prefix}f></{prefix}c>",
            escape(formula)
        ),
        // Characters XML cannot carry — a carriage return above all — go
        // through SpreadsheetML's `_xHHHH_` escape first, then XML's own.
        NewValue::Text(text) => format!(
            "<{prefix}c r=\"{reference}\"{style} t=\"inlineStr\"><{prefix}is><{prefix}t xml:space=\"preserve\">{}</{prefix}t></{prefix}is></{prefix}c>",
            escape(&jade_xlsx_reader::xstring::encode_xstring(text))
        ),
    }
}

/// A number the way a sheet part writes one: no exponent for ordinary
/// magnitudes, and no trailing `.0`.
pub(crate) fn number_text(value: f64) -> String {
    if value == value.trunc() && value.abs() < 1e15 {
        return format!("{}", value as i64);
    }
    let text = value.to_string();
    // Windows Excel rejects the sheet if a numeric value has 255 or more
    // characters. Scientific notation retains the full value in those cases.
    if text.len() > 254 {
        return format!("{value:e}");
    }
    text
}

pub(crate) fn preserve_text_space(text: &str) -> bool {
    let whitespace = [' ', '\t', '\r', '\n'];
    text.starts_with(whitespace) || text.ends_with(whitespace)
}

pub(crate) fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            other => out.push(other),
        }
    }
    out
}

/// The opening tag of an element with its `s` attribute set to `style` —
/// replaced where there is one, appended otherwise — self-closing when the
/// element was.
fn element_head_with_style(
    element: &quick_xml::events::BytesStart<'_>,
    style: &str,
    empty: bool,
) -> Result<String> {
    element_head_with_attribute(element, b"s", style, empty)
}

/// The opening tag of an element with one attribute set to `value` —
/// replaced where there is one, appended otherwise — self-closing when the
/// element was.
pub(crate) fn element_head_with_attribute(
    element: &quick_xml::events::BytesStart<'_>,
    key: &[u8],
    value: &str,
    empty: bool,
) -> Result<String> {
    let mut head = String::from("<");
    head.push_str(&String::from_utf8_lossy(element.name().as_ref()));
    let mut replaced = false;
    for attribute in element.attributes() {
        let attribute = attribute?;
        head.push(' ');
        head.push_str(&String::from_utf8_lossy(attribute.key.as_ref()));
        head.push_str("=\"");
        if attribute.key.as_ref() == key {
            head.push_str(&escape(value));
            replaced = true;
        } else {
            head.push_str(&escape(&attribute.unescape_value()?));
        }
        head.push('"');
    }
    if !replaced {
        head.push(' ');
        head.push_str(&String::from_utf8_lossy(key));
        head.push_str("=\"");
        head.push_str(&escape(value));
        head.push('"');
    }
    head.push_str(if empty { "/>" } else { ">" });
    Ok(head)
}

/// The opening tag of an element, as written, turned from `<row .../>` into
/// `<row ...>`.
pub(crate) fn element_head(element: &quick_xml::events::BytesStart<'_>) -> Result<String> {
    let mut head = String::from("<");
    head.push_str(&String::from_utf8_lossy(element.name().as_ref()));
    for attribute in element.attributes() {
        let attribute = attribute?;
        head.push(' ');
        head.push_str(&String::from_utf8_lossy(attribute.key.as_ref()));
        head.push_str("=\"");
        head.push_str(&escape(&attribute.unescape_value()?));
        head.push('"');
    }
    head.push('>');
    Ok(head)
}

pub(crate) fn cell_attribute(
    element: &quick_xml::events::BytesStart<'_>,
    key: &[u8],
) -> Result<Option<String>> {
    for attribute in element.attributes() {
        let attribute = attribute?;
        if attribute.key.as_ref() == key {
            return Ok(Some(attribute.unescape_value()?.into_owned()));
        }
    }
    Ok(None)
}

fn namespace_declarations(element: &quick_xml::events::BytesStart<'_>) -> Result<String> {
    let mut out = String::new();
    for attribute in element.attributes() {
        let attribute = attribute?;
        if attribute.key.as_ref() == b"xmlns" || attribute.key.as_ref().starts_with(b"xmlns:") {
            out.push(' ');
            out.push_str(&String::from_utf8_lossy(attribute.key.as_ref()));
            out.push_str("=\"");
            out.push_str(&escape(&attribute.unescape_value()?));
            out.push('"');
        }
    }
    Ok(out)
}

pub(crate) fn preserve_namespaces(
    mut replacement: String,
    element: &quick_xml::events::BytesStart<'_>,
) -> Result<String> {
    if let Some(close) = replacement.find('>') {
        let at = if replacement.as_bytes().get(close.wrapping_sub(1)) == Some(&b'/') {
            close - 1
        } else {
            close
        };
        replacement.insert_str(at, &namespace_declarations(element)?);
    }
    Ok(replacement)
}

pub(crate) fn attribute(
    element: &quick_xml::events::BytesStart<'_>,
    key: &[u8],
) -> Result<Option<String>> {
    for attribute in element.attributes() {
        let attribute = attribute?;
        if local(attribute.key.as_ref()) == key {
            return Ok(Some(attribute.unescape_value()?.into_owned()));
        }
    }
    Ok(None)
}

pub(crate) fn local(name: &[u8]) -> &[u8] {
    match name.iter().position(|byte| *byte == b':') {
        Some(index) => &name[index + 1..],
        None => name,
    }
}

pub(crate) fn namespace_prefix(name: &[u8]) -> String {
    match name.iter().position(|byte| *byte == b':') {
        Some(index) => String::from_utf8_lossy(&name[..=index]).into_owned(),
        None => String::new(),
    }
}

pub(crate) fn qualified_name(name: &[u8]) -> String {
    String::from_utf8_lossy(name).into_owned()
}

/// `A`, `Z`, `AA` — the same base-26 naming the layout crate uses, duplicated
/// here rather than depending on layout from a writer.
fn column_label(index: u32) -> String {
    let mut label = Vec::new();
    let mut remaining = u64::from(index) + 1;
    while remaining > 0 {
        label.push(b'A' + ((remaining - 1) % 26) as u8);
        remaining = (remaining - 1) / 26;
    }
    label.reverse();
    String::from_utf8(label).expect("ASCII")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn styled(row: u32, style: u32) -> CellEdit {
        CellEdit {
            reference: CellRef::new(1, row),
            value: NewValue::Unchanged,
            style_index: Some(style),
        }
    }

    #[test]
    fn many_styles_are_given_tag_by_tag_as_the_walk_gives_them() {
        let rows: String = (1..=300)
            .map(|row| {
                let cell = match row % 4 {
                    0 => format!("<c r=\"B{row}\"/>"),
                    1 => format!("<c r=\"B{row}\" s=\"2\"><v>{row}</v></c>"),
                    2 => format!("<c s=\"1\" r=\"B{row}\" t=\"b\"><v>1</v></c>"),
                    _ => format!("<c r=\"B{row}\" t=\"str\"><f>A{row}</f><v>x</v></c>"),
                };
                format!("<row r=\"{row}\"><c r=\"A{row}\"/>{cell}</row>")
            })
            .collect();
        let xml = format!("<worksheet xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\"><sheetData>{rows}</sheetData></worksheet>");
        let mut edits: Vec<_> = (0..300).map(|row| styled(row, row % 5)).collect();
        edits.push(styled(3, 9));
        let patched = patch_styles_in_place(&xml, &edits)
            .unwrap()
            .expect("cells the sheet has");
        assert_eq!(patched, patch_checked(&xml, &edits, false).unwrap().0);
        // A cell the sheet does not have has to be made.
        edits.push(styled(300, 1));
        assert!(patch_styles_in_place(&xml, &edits).unwrap().is_none());
    }
}
