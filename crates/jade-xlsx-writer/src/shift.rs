//! Inserting and deleting rows and columns.
//!
//! A row that comes or goes moves everything below it: the rows and cells
//! themselves, the merges, hyperlinks, validations, conditional formats,
//! protected ranges and page breaks that cover them, the sheet's dimension,
//! and every formula anywhere in the workbook that points at the sheet —
//! including the defined names. The parts hung off the sheet follow too:
//! its tables ([`crate::table`]), the drawing with its shapes and text
//! boxes, the comments and the VML that places them, and every chart whose
//! series point at the sheet ([`crate::drawing`]). As with every other
//! write here, the parts are spliced as text, so what the change does not
//! touch comes back exactly as it was.
//!
//! Shared formulas survive an insertion (their children derive from the
//! master by position, which still holds); a deletion could take the master
//! away, so on the changed sheet a deletion writes every shared formula out
//! as the plain formula the reader already expanded it to. The calculation
//! chain, which lists formula cells by address, is dropped — Excel rebuilds
//! it — rather than rewritten.

use quick_xml::events::Event;
use quick_xml::name::QName;
use quick_xml::Reader;

use jade_opc::OpcPackage;
use jade_xlsx_reader::{
    plain_grid::WithoutRows, shift_formula, Axis, CellRange, CellRef, Sheet, StructureChange,
    Workbook,
};

use crate::patch::{apply, attribute, escape, local, push_head, Splice};
use crate::sort::tag_end;
use crate::{Result, WriteError};

/// Applies `change` to the whole workbook and returns the new `.xlsx` bytes.
///
/// `workbook` is the model read from `original`; it supplies the sheet
/// names, part names and expanded shared formulas the rewrite needs.
pub fn restructure(
    original: &[u8],
    workbook: &Workbook,
    change: &StructureChange,
) -> Result<Vec<u8>> {
    if change.count == 0 {
        return Err(WriteError::EmptyStructureChange);
    }
    let limit = match change.axis {
        Axis::Rows => jade_xlsx_reader::model::MAX_ROW_COUNT,
        Axis::Columns => jade_xlsx_reader::model::MAX_COLUMN_COUNT,
    };
    if change.at >= limit || change.count > limit.saturating_sub(change.at) {
        return Err(WriteError::StructureOutOfBounds {
            at: change.at,
            count: change.count,
        });
    }
    if !workbook
        .sheets
        .iter()
        .any(|sheet| sheet.name.eq_ignore_ascii_case(&change.sheet))
    {
        return Err(WriteError::NoSuchSheet(change.sheet.clone()));
    }

    for sheet in &workbook.sheets {
        if sheet.name.eq_ignore_ascii_case(&change.sheet) {
            guard_legacy_array_structure(sheet, change)?;
        }
    }

    let mut package = OpcPackage::open(original)?;
    crate::pivots::after_structure(&mut package, workbook, change)?;
    if change.inserted {
        let sheet = workbook
            .sheets
            .iter()
            .find(|sheet| sheet.name.eq_ignore_ascii_case(&change.sheet))
            .expect("sheet checked above");
        if sheet
            .rows
            .iter()
            .flat_map(|row| row.cells.iter())
            .any(|cell| {
                let index = match change.axis {
                    Axis::Rows => cell.reference.row,
                    Axis::Columns => cell.reference.column,
                };
                index >= change.at
                    && change.map_index(index).is_none()
                    && (!cell.value.is_empty()
                        || cell.formula.is_some()
                        || cell.style_index.is_some_and(|s| s != 0))
            })
        {
            return Err(WriteError::InsertionWouldDiscardCells);
        }
    }
    for sheet in &workbook.sheets {
        let xml = package
            .part_str(&sheet.part_name)?
            .ok_or_else(|| WriteError::MissingPart(sheet.part_name.clone()))?;
        let changed = sheet.name.eq_ignore_ascii_case(&change.sheet);
        let mut patched = shift_sheet(&xml, sheet, changed, change)?;
        if changed {
            patched = follow_sheet_parts(&mut package, sheet, patched, change)?;
        }
        if patched != xml {
            package.replace(&sheet.part_name, patched.into_bytes());
        }
    }

    let workbook_part = crate::workbook_part_name(&package)?;
    shift_charts(&mut package, &workbook_part, change)?;
    let workbook_xml = package
        .part_str(&workbook_part)?
        .ok_or_else(|| WriteError::MissingPart(workbook_part.clone()))?;
    let patched = shift_defined_names(&workbook_xml, change)?;
    let patched = crate::request_full_recalculation(&patched);
    package.replace(&workbook_part, patched.into_bytes());

    drop_calc_chain(&mut package, &workbook_part)?;
    crate::table_calculation::after_structure(&mut package, workbook, change)?;
    crate::chart_cache::refresh_package(&mut package, &crate::VerifiedChartCells::new())?;
    Ok(package.write()?)
}

/// Refuses a structural edit that splits a legacy CSE area or moves an
/// unstored member beyond the worksheet edge. Whole areas may move or be
/// deleted. Only declared bounds are inspected, without expanding members.
pub fn guard_legacy_array_structure(sheet: &Sheet, change: &StructureChange) -> Result<()> {
    if change.count == 0 {
        return Ok(());
    }
    for array in sheet
        .array_formulas
        .iter()
        .filter(|array| array.kind == jade_xlsx_reader::ArrayFormulaKind::Legacy)
    {
        let (start, end) = match change.axis {
            Axis::Rows => (array.range.start.row, array.range.end.row),
            Axis::Columns => (array.range.start.column, array.range.end.column),
        };
        let splits = if change.inserted {
            (start < change.at && change.at <= end)
                || (change.at <= start && change.map_index(end).is_none())
        } else {
            let last = change.at.saturating_add(change.count - 1);
            change.at <= end && start <= last && !(change.at <= start && end <= last)
        };
        if splits {
            return Err(WriteError::PartialLegacyArray {
                sheet: sheet.name.clone(),
                range: range_text(array.range),
            });
        }
    }
    Ok(())
}

/// A worksheet part with `change` applied. `changed` says whether this is
/// the sheet whose grid moves; on any other sheet only formulas that point
/// at it are rewritten.
pub fn shift_sheet(
    xml: &str,
    sheet: &Sheet,
    changed: bool,
    change: &StructureChange,
) -> Result<String> {
    if changed {
        guard_legacy_array_structure(sheet, change)?;
    }
    let feature_formulas =
        if xml.contains("conditionalFormatting") || xml.contains("sparklineGroup") {
            Some(crate::worksheet_formulas::rewrite_structural_features(
                xml,
                &|formula, _| shift_formula(formula, &sheet.name, change),
                changed.then_some(change),
            )?)
        } else {
            None
        };
    let xml = feature_formulas.as_deref().unwrap_or(xml);
    if let Some(rows) = shift_plain_rows(xml, sheet, changed, change)? {
        if let Some(around) = WithoutRows::of(xml) {
            let around = shift_whole(&around.text, sheet, changed, change)?;
            if let Some(moved) = WithoutRows::with_rows(&around, &rows) {
                debug_assert_eq!(
                    read_back(sheet, &moved),
                    read_back(sheet, &shift_whole(xml, sheet, changed, change)?),
                    "rows moved in one scan read as the walk leaves them"
                );
                return Ok(moved);
            }
        }
    }
    shift_whole(xml, sheet, changed, change)
}

#[cfg(debug_assertions)]
fn read_back(sheet: &Sheet, xml: &str) -> Option<Sheet> {
    jade_xlsx_reader::sheet::parse_sheet(&sheet.name, &sheet.part_name, xml, &[]).ok()
}
#[cfg(not(debug_assertions))]
fn read_back(_: &Sheet, _: &str) -> Option<Sheet> {
    None
}

/// Where the first `<f` of a cell's text is. Cells are too short to repay
/// setting up a string search for each.
pub(crate) fn formula_at(cell: &str) -> Option<usize> {
    cell.as_bytes().windows(2).position(|pair| pair == b"<f")
}

/// The rows of a sheet as [`shift_whole`] would leave them, when one scan
/// finds them and no shared formula has to be written out in full. `None`
/// otherwise.
fn shift_plain_rows(
    xml: &str,
    sheet: &Sheet,
    changed: bool,
    change: &StructureChange,
) -> Result<Option<String>> {
    let Some(grid) = jade_xlsx_reader::cell_content::plain_spans(xml)? else {
        return Ok(None);
    };
    let mut out = String::with_capacity(grid.range.len() + grid.range.len() / 16);
    let mut copied = grid.range.start;
    let mut cells = grid.cells.iter().peekable();
    let mut reference = String::new();
    for (position, &(start, index)) in grid.rows.iter().enumerate() {
        let end = grid
            .rows
            .get(position + 1)
            .map_or(grid.range.end, |(next, _)| *next);
        let Some(head_end) = tag_end(&xml[start..end]).map(|length| start + length) else {
            return Ok(None);
        };
        let mut mapped_row = index;
        if changed && change.axis == Axis::Rows {
            let Some(mapped) = change.map_index(index) else {
                out.push_str(&xml[copied..start]);
                copied = end;
                while cells.next_if(|cell| cell.at.row == index).is_some() {}
                continue;
            };
            mapped_row = mapped;
            if mapped != index {
                out.push_str(&xml[copied..start]);
                push_head(
                    &mut out,
                    &xml[start..head_end],
                    &mut [(" r=\"", &(mapped + 1).to_string())],
                );
                copied = head_end;
            }
        } else if changed {
            // The column span hint no longer fits, and is optional.
            if let Some(at) = xml[start..head_end].find(" spans=\"") {
                let value = start + at + " spans=\"".len();
                out.push_str(&xml[copied..start + at]);
                copied = value + xml[value..head_end].find('"').unwrap_or(0) + 1;
            }
        }
        while let Some(cell) = cells.next_if(|cell| cell.at.row == index) {
            let mapped = match (changed, change.axis) {
                (false, _) => Some(cell.at),
                (true, Axis::Rows) => Some(CellRef::new(cell.at.column, mapped_row)),
                (true, Axis::Columns) => change.map_cell(cell.at),
            };
            let Some(mapped) = mapped else {
                out.push_str(&xml[copied..cell.start]);
                copied = cell.end;
                continue;
            };
            let Some(cell_head) = tag_end(&xml[cell.start..cell.end]).map(|end| cell.start + end)
            else {
                return Ok(None);
            };
            if mapped != cell.at {
                out.push_str(&xml[copied..cell.start]);
                reference.clear();
                push_reference(&mut reference, mapped);
                push_head(
                    &mut out,
                    &xml[cell.start..cell_head],
                    &mut [(" r=\"", &reference)],
                );
                copied = cell_head;
            }
            let content = &xml[cell_head..cell.end];
            let Some(formula) = formula_at(content).map(|at| cell_head + at) else {
                continue;
            };
            // One formula to a cell, with nothing of its own to follow.
            let Some(formula_head) = tag_end(&xml[formula..cell.end]).map(|end| formula + end)
            else {
                return Ok(None);
            };
            if formula_at(&xml[formula_head..cell.end]).is_some() {
                return Ok(None);
            }
            let head = &xml[formula..formula_head];
            // Its master may be going away: written out in full instead.
            if changed && !change.inserted && head.contains("shared") {
                return Ok(None);
            }
            if let Some(at) = head.find(" ref=\"").filter(|_| changed) {
                let value = &head[at + " ref=\"".len()..];
                let range = value.split('"').next().map(CellRange::parse);
                let Some(moved) = range.and_then(|range| change.map_range(range.ok()?)) else {
                    return Ok(None);
                };
                out.push_str(&xml[copied..formula]);
                push_head(&mut out, head, &mut [(" ref=\"", &range_text(moved))]);
                copied = formula_head;
            }
            if head.ends_with("/>") {
                continue;
            }
            let Some(close) = xml[formula_head..cell.end].find("</f>") else {
                return Ok(None);
            };
            if let Some(splice) = shifted_content(
                xml,
                formula_head,
                formula_head + close,
                &sheet.name,
                change,
                None,
            )? {
                out.push_str(&xml[copied..splice.start]);
                out.push_str(&splice.text);
                copied = splice.end;
            }
        }
    }
    out.push_str(&xml[copied..grid.range.end]);
    Ok(Some(out))
}

/// [`shift_sheet`] by walking the whole sheet, the formulas of its features
/// already rewritten.
fn shift_whole(
    xml: &str,
    sheet: &Sheet,
    changed: bool,
    change: &StructureChange,
) -> Result<String> {
    let grid = jade_xlsx_reader::cell_content::compatible_worksheet_source(xml)?;
    let processed = jade_xlsx_reader::process_content::processed_elements(xml)?;
    let extensions = jade_xlsx_reader::worksheet_extensions::sources(xml)?;
    let mut reader = Reader::from_str(xml);
    reader.config_mut().trim_text(false);
    let mut buf = Vec::new();
    let mut splices: Vec<Splice> = Vec::new();
    let mut validations =
        crate::validation_structure::containers(xml, &sheet.name, changed, change)?;
    let mut protected_ranges =
        crate::protected_ranges::structure_containers(xml, changed, &|range| {
            crate::validation_structure::map_range(range, change)
                .into_iter()
                .collect()
        })?;

    // Where we are.
    let mut in_sheet_data = false;
    let mut next_row_index = 0u32;
    // The row being walked: its original index, where it lands, and the
    // column the next reference-less cell would take.
    let mut row: Option<(u32, u32, u32)> = None;
    // The cell being walked: its original reference.
    let mut cell: Option<CellRef> = None;
    // Inside `<f>`, `<formula>` (conditional formatting) or `<formula1>` /
    // `<formula2>` (data validation): where the element's content starts.
    // The content is taken whole at the closing tag, since an entity such
    // as `&amp;` arrives as an event of its own.
    let mut formula_content: Option<usize> = None;
    // Elements whose count attribute has to follow the entries kept.
    let mut list: Option<(usize, usize, usize, Vec<u8>)> = None; // start, head end, kept, name
                                                                 // Inside `<rowBreaks>` / `<colBreaks>`: which axis, and how many breaks
                                                                 // were kept, manual ones counted separately.
    let mut breaks: Option<(Axis, usize, usize, usize, usize)> = None; // axis, start, head end, kept, manual
                                                                       // Inside `<extLst>`: the x14 conditional formats, validations and
                                                                       // sparklines, whose `xm:sqref` is an element rather than an attribute.
                                                                       // Each entry is (start, local name, doomed): an element whose every
                                                                       // range went is removed whole.
    let mut ext_containers: Vec<(usize, Vec<u8>, bool)> = Vec::new();
    let mut sqref_content: Option<usize> = None;

    loop {
        let start = reader.buffer_position() as usize;
        let event = reader.read_event_into(&mut buf)?;
        match event {
            Event::Start(ref element) | Event::Empty(ref element) => {
                let empty = matches!(event, Event::Empty(_));
                let name = element.name().as_ref().to_vec();
                let head_end = reader.buffer_position() as usize;
                let whole_end = |reader: &mut Reader<&[u8]>| -> Result<usize> {
                    if !empty {
                        reader.read_to_end_into(QName(&name), &mut Vec::new())?;
                    }
                    Ok(reader.buffer_position() as usize)
                };
                // A processed foreign wrapper contributes children, but its
                // own name/attributes never participate in feature dispatch.
                if extensions.opaque_at(start) {
                    whole_end(&mut reader)?;
                    continue;
                }
                if processed.processes_content_at(start) {
                    continue;
                }
                if matches!(local(&name), b"sheetData" | b"row" | b"c" | b"f")
                    && !grid.owns_start(start)
                {
                    whole_end(&mut reader)?;
                    continue;
                }
                if matches!(local(&name), b"protectedRanges" | b"protectedRange") {
                    let end = whole_end(&mut reader)?;
                    if let Some(text) = protected_ranges.remove(&start) {
                        if text != xml[start..end] {
                            splices.push(Splice { start, end, text });
                        }
                    }
                    continue;
                }
                if matches!(local(&name), b"dataValidations" | b"dataValidation") {
                    let end = whole_end(&mut reader)?;
                    if let Some(text) = validations.remove(&start) {
                        if text != xml[start..end] {
                            splices.push(Splice { start, end, text });
                        }
                    }
                    // Preserve unrecognized containers/records whole. Their
                    // descendants must not enter the generic formula pass.
                    continue;
                }
                match local(&name) {
                    b"sheetData" => in_sheet_data = !empty,
                    b"dimension" if changed => {
                        if let Some(range) = attribute(element, b"ref")?
                            .and_then(|value| CellRange::parse(&value).ok())
                        {
                            let mapped = change
                                .map_range(range)
                                .map(range_text)
                                .unwrap_or_else(|| "A1".to_string());
                            splices.push(Splice {
                                start,
                                end: head_end,
                                text: rewrite(element, &[("ref", Some(mapped))], empty)?,
                            });
                        }
                    }
                    b"col" if changed && change.axis == Axis::Columns => {
                        let min = attribute(element, b"min")?
                            .and_then(|value| value.parse::<u32>().ok())
                            .filter(|value| *value > 0);
                        let max = attribute(element, b"max")?
                            .and_then(|value| value.parse::<u32>().ok())
                            .filter(|value| *value > 0);
                        if let (Some(min), Some(max)) = (min, max) {
                            let end = whole_end(&mut reader)?;
                            match change.map_span(min - 1, max - 1) {
                                Some((first, last)) => splices.push(Splice {
                                    start,
                                    end,
                                    text: rewrite(
                                        element,
                                        &[
                                            ("min", Some((first + 1).to_string())),
                                            ("max", Some((last + 1).to_string())),
                                        ],
                                        true,
                                    )?,
                                }),
                                None => splices.push(Splice {
                                    start,
                                    end,
                                    text: String::new(),
                                }),
                            }
                        }
                    }
                    b"row" if in_sheet_data => {
                        let index = grid.row_index_at(start).unwrap_or(next_row_index);
                        next_row_index = index.saturating_add(1);
                        if changed && change.axis == Axis::Rows {
                            match change.map_index(index) {
                                None => {
                                    let end = whole_end(&mut reader)?;
                                    splices.push(Splice {
                                        start,
                                        end,
                                        text: String::new(),
                                    });
                                    continue;
                                }
                                Some(mapped) => {
                                    splices.push(Splice {
                                        start,
                                        end: head_end,
                                        text: rewrite(
                                            element,
                                            &[("r", Some((mapped + 1).to_string()))],
                                            empty,
                                        )?,
                                    });
                                    if !empty {
                                        row = Some((index, mapped, 0));
                                    }
                                }
                            }
                        } else {
                            if changed && change.axis == Axis::Columns {
                                // The column span hint no longer fits; it is
                                // optional, so drop it rather than guess.
                                if attribute(element, b"spans")?.is_some() {
                                    splices.push(Splice {
                                        start,
                                        end: head_end,
                                        text: rewrite(element, &[("spans", None)], empty)?,
                                    });
                                }
                            }
                            if !empty {
                                row = Some((index, index, 0));
                            }
                        }
                    }
                    b"c" if row.is_some() => {
                        let (row_index, mapped_row, next_column) = row.expect("a row");
                        let reference = grid
                            .cell_reference_at(start)
                            .unwrap_or(CellRef::new(next_column, row_index));
                        row = Some((row_index, mapped_row, reference.column.saturating_add(1)));
                        if changed {
                            let mapped = match change.axis {
                                Axis::Rows => Some(CellRef::new(reference.column, mapped_row)),
                                Axis::Columns => change.map_cell(reference),
                            };
                            match mapped {
                                None => {
                                    let end = whole_end(&mut reader)?;
                                    splices.push(Splice {
                                        start,
                                        end,
                                        text: String::new(),
                                    });
                                    continue;
                                }
                                Some(mapped) => splices.push(Splice {
                                    start,
                                    end: head_end,
                                    text: rewrite(
                                        element,
                                        &[("r", Some(reference_text(mapped)))],
                                        empty,
                                    )?,
                                }),
                            }
                        }
                        if !empty {
                            cell = Some(reference);
                        }
                    }
                    b"brk" if changed => {
                        if let Some((axis, _, _, kept, manual)) = breaks.as_mut() {
                            let mine = *axis == change.axis;
                            let before = attribute(element, b"id")?
                                .and_then(|value| value.parse::<u32>().ok());
                            let is_manual = attribute(element, b"man")?
                                .is_some_and(|value| value != "0" && value != "false");
                            match (mine, before) {
                                (true, Some(before)) => match change.map_index(before) {
                                    Some(mapped) => {
                                        *kept += 1;
                                        *manual += usize::from(is_manual);
                                        if mapped != before {
                                            splices.push(Splice {
                                                start,
                                                end: head_end,
                                                text: rewrite(
                                                    element,
                                                    &[("id", Some(mapped.to_string()))],
                                                    empty,
                                                )?,
                                            });
                                        }
                                    }
                                    None => {
                                        let end = whole_end(&mut reader)?;
                                        splices.push(Splice {
                                            start,
                                            end,
                                            text: String::new(),
                                        });
                                        continue;
                                    }
                                },
                                _ => {
                                    *kept += 1;
                                    *manual += usize::from(is_manual);
                                }
                            }
                        }
                    }
                    b"rowBreaks" | b"colBreaks" if changed && !empty => {
                        let axis = if local(&name) == b"rowBreaks" {
                            Axis::Rows
                        } else {
                            Axis::Columns
                        };
                        breaks = Some((axis, start, head_end, 0, 0));
                    }
                    b"sparkline" if changed && !empty => {
                        ext_containers.push((start, local(&name).to_vec(), false));
                    }
                    b"sqref" if changed && !empty => {
                        sqref_content = Some(head_end);
                    }
                    b"f" if cell.is_some() => {
                        let shared = attribute(element, b"t")?.as_deref() == Some("shared");
                        if changed && !change.inserted && shared {
                            // Write the formula out in full: its master may
                            // be going away.
                            let end = whole_end(&mut reader)?;
                            let at = cell.expect("a cell");
                            if let Some(formula) = model_formula(sheet, at) {
                                let prefix = namespace_prefix(&name);
                                splices.push(Splice {
                                    start,
                                    end,
                                    text: format!(
                                        "<{prefix}f>{}</{prefix}f>",
                                        escape(&shift_formula(formula, &sheet.name, change))
                                    ),
                                });
                            }
                            continue;
                        }
                        if changed {
                            if let Some(range) = attribute(element, b"ref")?
                                .and_then(|value| CellRange::parse(&value).ok())
                            {
                                let mapped = change.map_range(range).map(range_text);
                                splices.push(Splice {
                                    start,
                                    end: head_end,
                                    text: rewrite(element, &[("ref", mapped)], empty)?,
                                });
                            }
                        }
                        if !empty {
                            formula_content = Some(head_end);
                        }
                    }
                    // `xm:f` in an extension: a sparkline's data, an x14
                    // rule's or validation's formula.
                    b"f" if !empty => {
                        formula_content = Some(head_end);
                    }
                    b"mergeCell" if changed => {
                        if let Some(range) = attribute(element, b"ref")?
                            .and_then(|value| CellRange::parse(&value).ok())
                        {
                            let end = whole_end(&mut reader)?;
                            match change
                                .map_range(range)
                                .filter(|range| range.start != range.end)
                            {
                                Some(mapped) => {
                                    splices.push(Splice {
                                        start,
                                        end,
                                        text: rewrite(
                                            element,
                                            &[("ref", Some(range_text(mapped)))],
                                            true,
                                        )?,
                                    });
                                    if let Some(list) = list.as_mut() {
                                        list.2 += 1;
                                    }
                                }
                                None => splices.push(Splice {
                                    start,
                                    end,
                                    text: String::new(),
                                }),
                            }
                        }
                    }
                    b"hyperlink" if changed => {
                        if let Some(range) = attribute(element, b"ref")?
                            .and_then(|value| CellRange::parse(&value).ok())
                        {
                            let end = whole_end(&mut reader)?;
                            match change.map_range(range) {
                                Some(mapped) => {
                                    splices.push(Splice {
                                        start,
                                        end,
                                        text: rewrite(
                                            element,
                                            &[("ref", Some(range_text(mapped)))],
                                            true,
                                        )?,
                                    });
                                    if let Some(list) = list.as_mut() {
                                        list.2 += 1;
                                    }
                                }
                                None => splices.push(Splice {
                                    start,
                                    end,
                                    text: String::new(),
                                }),
                            }
                        }
                    }
                    b"autoFilter" if changed => {
                        if let Some(range) = crate::filter::attribute(element, b"ref")?
                            .and_then(|value| CellRange::parse(&value).ok())
                        {
                            let end = whole_end(&mut reader)?;
                            match change.map_range(range) {
                                Some(mapped) => splices.push(Splice {
                                    start,
                                    end,
                                    text: {
                                        let context =
                                            crate::xml_edit_ns::fragment(xml, start..end)?;
                                        context.finish(&crate::filter::shift_auto_filter(
                                            &context.text,
                                            change,
                                            mapped,
                                        )?)?
                                    },
                                }),
                                None => splices.push(Splice {
                                    start,
                                    end,
                                    text: String::new(),
                                }),
                            }
                        }
                    }
                    b"sortState" if changed => {
                        let end = whole_end(&mut reader)?;
                        splices.push(Splice {
                            start,
                            end,
                            text: {
                                let context = crate::xml_edit_ns::fragment(xml, start..end)?;
                                match crate::filter::shift_sort_state(&context.text, change)? {
                                    Some(moved) => context.finish(&moved)?,
                                    None => String::new(),
                                }
                            },
                        });
                    }
                    b"conditionalFormatting" if changed => {
                        if attribute(element, b"sqref")?.is_none() && !empty {
                            // The x14 form: its ranges come as an `xm:sqref`
                            // child, mapped when it is reached.
                            ext_containers.push((start, local(&name).to_vec(), false));
                        }
                        if let Some(sqref) = attribute(element, b"sqref")? {
                            let kept = sqref
                                .split_whitespace()
                                .filter_map(|text| CellRange::parse(text).ok())
                                .filter_map(|range| {
                                    crate::validation_structure::map_range(range, change)
                                })
                                .map(range_text)
                                .collect::<Vec<_>>();
                            if kept.is_empty() {
                                let end = whole_end(&mut reader)?;
                                splices.push(Splice {
                                    start,
                                    end,
                                    text: String::new(),
                                });
                                continue;
                            }
                            splices.push(Splice {
                                start,
                                end: head_end,
                                text: rewrite(element, &[("sqref", Some(kept.join(" ")))], empty)?,
                            });
                            if let Some(list) = list.as_mut() {
                                list.2 += 1;
                            }
                        }
                    }
                    b"ignoredError" if changed => {
                        if let Some(sqref) = attribute(element, b"sqref")? {
                            let kept = sqref
                                .split_whitespace()
                                .filter_map(|text| CellRange::parse(text).ok())
                                .filter_map(|range| change.map_range(range))
                                .map(range_text)
                                .collect::<Vec<_>>();
                            let end = whole_end(&mut reader)?;
                            let text = if kept.is_empty() {
                                String::new()
                            } else {
                                if let Some(list) = list.as_mut() {
                                    list.2 += 1;
                                }
                                rewrite(element, &[("sqref", Some(kept.join(" ")))], true)?
                            };
                            splices.push(Splice { start, end, text });
                        }
                    }
                    b"mergeCells" | b"hyperlinks" | b"ignoredErrors" if changed && !empty => {
                        list = Some((start, head_end, 0, name.clone()));
                    }
                    b"formula1" | b"formula2" => {
                        if !empty {
                            formula_content = Some(head_end);
                        }
                    }
                    b"selection" if changed => {
                        let active = attribute(element, b"activeCell")?
                            .and_then(|value| CellRef::parse(&value).ok())
                            .map(|at| {
                                change
                                    .map_cell(at)
                                    .map(reference_text)
                                    .unwrap_or_else(|| "A1".to_string())
                            });
                        let sqref = attribute(element, b"sqref")?.map(|value| {
                            let kept = value
                                .split_whitespace()
                                .filter_map(|text| CellRange::parse(text).ok())
                                .filter_map(|range| change.map_range(range))
                                .map(range_text)
                                .collect::<Vec<_>>();
                            if kept.is_empty() {
                                "A1".to_string()
                            } else {
                                kept.join(" ")
                            }
                        });
                        if active.is_some() || sqref.is_some() {
                            let mut updates = Vec::new();
                            if let Some(active) = active {
                                updates.push(("activeCell", Some(active)));
                            }
                            if let Some(sqref) = sqref {
                                updates.push(("sqref", Some(sqref)));
                            }
                            splices.push(Splice {
                                start,
                                end: head_end,
                                text: rewrite(element, &updates, empty)?,
                            });
                        }
                    }
                    b"pane" if changed => {
                        if let Some(at) = attribute(element, b"topLeftCell")?
                            .and_then(|value| CellRef::parse(&value).ok())
                        {
                            let mapped = change
                                .map_cell(at)
                                .map(reference_text)
                                .unwrap_or_else(|| "A1".to_string());
                            splices.push(Splice {
                                start,
                                end: head_end,
                                text: rewrite(element, &[("topLeftCell", Some(mapped))], empty)?,
                            });
                        }
                    }
                    _ => {}
                }
            }
            Event::End(_) if processed.processes_content_end_at(start) => {}
            Event::End(ref element)
                if matches!(
                    local(element.name().as_ref()),
                    b"sheetData" | b"row" | b"c" | b"f"
                ) && !grid.owns_end(start) => {}
            Event::End(ref element) => match local(element.name().as_ref()) {
                b"sheetData" => in_sheet_data = false,
                b"row" => row = None,
                b"c" => cell = None,
                b"f" | b"formula" | b"formula1" | b"formula2" => {
                    if let Some(content_start) = formula_content.take() {
                        if let Some(splice) = shifted_content(
                            xml,
                            content_start,
                            start,
                            &sheet.name,
                            change,
                            grid.owns_end(start).then_some(&grid),
                        )? {
                            splices.push(splice);
                        }
                    }
                }
                b"sqref" => {
                    if let Some(content_start) = sqref_content.take() {
                        let conditional = ext_containers.last().is_some_and(|(_, name, _)| {
                            name.as_slice() == b"conditionalFormatting"
                        });
                        let kept = xml[content_start..start]
                            .split_whitespace()
                            .filter_map(|text| CellRange::parse(text).ok())
                            .filter_map(|range| {
                                if conditional {
                                    crate::validation_structure::map_range(range, change)
                                } else {
                                    change.map_range(range)
                                }
                            })
                            .map(range_text)
                            .collect::<Vec<_>>();
                        if kept.is_empty() {
                            if let Some(container) = ext_containers.last_mut() {
                                container.2 = true;
                            }
                        } else {
                            let joined = kept.join(" ");
                            if joined != xml[content_start..start] {
                                splices.push(Splice {
                                    start: content_start,
                                    end: start,
                                    text: joined,
                                });
                            }
                        }
                    }
                }
                b"conditionalFormatting" | b"sparkline" => {
                    let is_top = ext_containers.last().is_some_and(|(_, name, _)| {
                        name.as_slice() == local(element.name().as_ref())
                    });
                    if is_top {
                        if let Some((container_start, _, doomed)) = ext_containers.pop() {
                            if doomed {
                                let end = reader.buffer_position() as usize;
                                splices.push(Splice {
                                    start: container_start,
                                    end,
                                    text: String::new(),
                                });
                            }
                        }
                    }
                }
                b"rowBreaks" | b"colBreaks" => {
                    if let Some((axis, breaks_start, head_end, kept, manual)) = breaks.take() {
                        if axis == change.axis {
                            let end = reader.buffer_position() as usize;
                            if kept == 0 {
                                splices.push(Splice {
                                    start: breaks_start,
                                    end,
                                    text: String::new(),
                                });
                            } else {
                                let head = &xml[breaks_start..head_end];
                                let mut rewritten = head.to_string();
                                if head.contains("count=") {
                                    rewritten =
                                        rewrite_head_text(&rewritten, "count", &kept.to_string())?;
                                }
                                if head.contains("manualBreakCount=") {
                                    rewritten = rewrite_head_text(
                                        &rewritten,
                                        "manualBreakCount",
                                        &manual.to_string(),
                                    )?;
                                }
                                if rewritten != head {
                                    splices.push(Splice {
                                        start: breaks_start,
                                        end: head_end,
                                        text: rewritten,
                                    });
                                }
                            }
                        }
                    }
                }
                b"mergeCells" | b"hyperlinks" | b"ignoredErrors" => {
                    if let Some((list_start, head_end, kept, name)) = list.take() {
                        let end = reader.buffer_position() as usize;
                        if kept == 0 && name != b"hyperlinks" {
                            splices.push(Splice {
                                start: list_start,
                                end,
                                text: String::new(),
                            });
                        } else {
                            let head = &xml[list_start..head_end];
                            if head.contains("count=") {
                                let rewritten =
                                    rewrite_head_text(head, "count", &kept.to_string())?;
                                let _ = name;
                                splices.push(Splice {
                                    start: list_start,
                                    end: head_end,
                                    text: rewritten,
                                });
                            }
                        }
                    }
                }
                _ => {}
            },
            Event::Eof => break,
            _ => {}
        }
        buf.clear();
    }
    let moved = apply(xml, splices);
    if changed {
        let moved = crate::hyperlinks::after_structure(xml, &moved)?;
        crate::protected_ranges::cleanup(&crate::conditional_cleanup::after_structure(xml, &moved)?)
    } else {
        Ok(moved)
    }
}

/// The parts hung off the changed sheet — tables, the drawing, comments and
/// their VML — moved with it. Returns the sheet part, which changes when a
/// table went (its `<tablePart>` goes too) or a table needs header cells
/// written.
fn follow_sheet_parts(
    package: &mut OpcPackage,
    sheet: &Sheet,
    mut sheet_xml: String,
    change: &StructureChange,
) -> Result<String> {
    let rels_name = jade_opc::rels_part_name(&sheet.part_name);
    let Some(rels_xml) = package.part_str(&rels_name)? else {
        return Ok(sheet_xml);
    };
    let relationships = jade_opc::parse_relationships(&rels_xml)?;

    let mut header_cells = Vec::new();
    let mut removed_table_ids = Vec::new();
    let mut shifted_tables = std::collections::BTreeSet::new();
    let mut removed_tables = std::collections::BTreeSet::new();
    for relationship in relationships.by_type_suffix("/table") {
        let part = jade_opc::resolve_target(&sheet.part_name, &relationship.target);
        if relationship.external || !sheet.tables.iter().any(|t| t.part_name == part) {
            continue;
        }
        if removed_tables.contains(&part) {
            drop_part(package, &part, &rels_name, &relationship.id)?;
            removed_table_ids.push(relationship.id.clone());
            continue;
        }
        if !shifted_tables.insert(part.clone()) {
            continue;
        }

        let Some(xml) = package.part_str(&part)? else {
            continue;
        };
        let shifted = crate::table::shift_table(&xml, &sheet.name, change)?;
        header_cells.extend(shifted.header_cells);
        match shifted.xml {
            Some(patched) => {
                if patched != xml {
                    package.replace(&part, patched.into_bytes());
                }
            }
            None => {
                removed_tables.insert(part.clone());
                drop_part(package, &part, &rels_name, &relationship.id)?;
                removed_table_ids.push(relationship.id.clone());
            }
        }
    }
    if !removed_table_ids.is_empty() {
        sheet_xml = crate::table::remove_table_parts(&sheet_xml, &removed_table_ids)?;
    }
    if !header_cells.is_empty() {
        sheet_xml = crate::patch_sheet(&sheet_xml, &header_cells)?;
    }

    for relationship in relationships.by_type_suffix("/comments") {
        let part = jade_opc::resolve_target(&sheet.part_name, &relationship.target);
        let Some(xml) = package.part_str(&part)? else {
            continue;
        };
        match crate::drawing::shift_comments(&xml, change)? {
            Some(patched) => {
                if patched != xml {
                    package.replace(&part, patched.into_bytes());
                }
            }
            None => drop_part(package, &part, &rels_name, &relationship.id)?,
        }
    }
    for relationship in relationships.by_type_suffix("/vmlDrawing") {
        let part = jade_opc::resolve_target(&sheet.part_name, &relationship.target);
        let Some(xml) = package.part_str(&part)? else {
            continue;
        };
        let patched = crate::drawing::shift_vml(&xml, change);
        if patched != xml {
            package.replace(&part, patched.into_bytes());
        }
    }
    for relationship in relationships.by_type_suffix("/drawing") {
        let part = jade_opc::resolve_target(&sheet.part_name, &relationship.target);
        let Some(xml) = package.part_str(&part)? else {
            continue;
        };
        let patched = crate::drawing::shift_drawing(&xml, change)?;
        if patched != xml {
            package.replace(&part, patched.into_bytes());
        }
    }
    Ok(sheet_xml)
}

/// Every chart in the workbook — reached through each sheet's drawing —
/// with its series references into the changed sheet moved. A chart's
/// references are sheet-qualified, so this cannot depend on which sheet
/// the chart is drawn on.
fn shift_charts(
    package: &mut OpcPackage,
    workbook_part: &str,
    change: &StructureChange,
) -> Result<()> {
    let Some(workbook_rels) = package.part_str(&jade_opc::rels_part_name(workbook_part))? else {
        return Ok(());
    };
    let workbook_rels = jade_opc::parse_relationships(&workbook_rels)?;
    let mut charts: Vec<String> = Vec::new();
    for suffix in ["/worksheet", "/chartsheet"] {
        for sheet in workbook_rels.by_type_suffix(suffix) {
            let sheet_part = jade_opc::resolve_target(workbook_part, &sheet.target);
            let Some(sheet_rels) = package.part_str(&jade_opc::rels_part_name(&sheet_part))? else {
                continue;
            };
            let sheet_rels = jade_opc::parse_relationships(&sheet_rels)?;
            for drawing in sheet_rels.by_type_suffix("/drawing") {
                let drawing_part = jade_opc::resolve_target(&sheet_part, &drawing.target);
                let Some(drawing_rels) =
                    package.part_str(&jade_opc::rels_part_name(&drawing_part))?
                else {
                    continue;
                };
                let drawing_rels = jade_opc::parse_relationships(&drawing_rels)?;
                for chart_suffix in ["/chart", "/chartEx"] {
                    for chart in drawing_rels.by_type_suffix(chart_suffix) {
                        let part = jade_opc::resolve_target(&drawing_part, &chart.target);
                        if !charts.contains(&part) {
                            charts.push(part);
                        }
                    }
                }
            }
        }
    }
    for part in charts {
        let Some(xml) = package.part_str(&part)? else {
            continue;
        };
        let patched = crate::drawing::shift_chart(&xml, change)?;
        if patched != xml {
            package.replace(&part, patched.into_bytes());
        }
    }
    Ok(())
}

/// Removes `part` — with its own `.rels`, the relationship `rel_id` in
/// `owner_rels_name` that pointed at it, and its content type override.
pub(crate) fn drop_part(
    package: &mut OpcPackage,
    part: &str,
    owner_rels_name: &str,
    rel_id: &str,
) -> Result<()> {
    package.remove(part);
    package.remove(&jade_opc::rels_part_name(part));
    if let Some(rels_xml) = package.part_str(owner_rels_name)? {
        let rels_xml = remove_elements(&rels_xml, |element| {
            attribute(element, b"Id")
                .ok()
                .flatten()
                .is_some_and(|id| id == rel_id)
        })?;
        package.replace(owner_rels_name, rels_xml.into_bytes());
    }
    if let Some(types) = package.part_str("[Content_Types].xml")? {
        let wanted = format!("/{part}");
        let types = remove_elements(&types, |element| {
            local(element.name().as_ref()) == b"Override"
                && attribute(element, b"PartName")
                    .ok()
                    .flatten()
                    .is_some_and(|name| name == wanted)
        })?;
        package.replace("[Content_Types].xml", types.into_bytes());
    }
    Ok(())
}

/// `workbook.xml` with every defined name that points at the changed sheet
/// moved.
pub fn shift_defined_names(xml: &str, change: &StructureChange) -> Result<String> {
    let mut reader = Reader::from_str(xml);
    reader.config_mut().trim_text(false);
    let mut buf = Vec::new();
    let mut splices = Vec::new();
    let mut content: Option<usize> = None;
    loop {
        let start = reader.buffer_position() as usize;
        match reader.read_event_into(&mut buf)? {
            Event::Start(ref element) if local(element.name().as_ref()) == b"definedName" => {
                content = Some(reader.buffer_position() as usize);
            }
            Event::End(ref element) if local(element.name().as_ref()) == b"definedName" => {
                if let Some(content_start) = content.take() {
                    // A name has no sheet of its own: only qualified
                    // references can point at the changed sheet.
                    if let Some(splice) =
                        shifted_content(xml, content_start, start, "", change, None)?
                    {
                        splices.push(splice);
                    }
                }
            }
            Event::Eof => break,
            _ => {}
        }
        buf.clear();
    }
    Ok(apply(xml, splices))
}

/// The formula written between `content_start` and `content_end` moved, as
/// a splice — or nothing when it does not change.
fn shifted_content(
    xml: &str,
    content_start: usize,
    content_end: usize,
    formula_sheet: &str,
    change: &StructureChange,
    grid: Option<&jade_xlsx_reader::cell_content::WorksheetSource>,
) -> Result<Option<Splice>> {
    let raw = &xml[content_start..content_end];
    if raw.contains('<') {
        if let Some(source) =
            grid.filter(|source| source.has_alternate_content_between(content_start, content_end))
        {
            let next =
                crate::formula_text::rewrite(raw, content_start, source, formula_sheet, change)?;
            return Ok((next != raw).then_some(Splice {
                start: content_start,
                end: content_end,
                text: next,
            }));
        }
        // Decode actual XML text, including CDATA and character references.
        // Comments/PIs and nominated wrappers retain their original bytes.
        let framed = format!("<f>{raw}</f>");
        let next = crate::validation_sources::map_text_leaf_with_elements(
            &framed,
            &|at| {
                use crate::validation_sources::TextElement;
                let (Some(offset), Some(source)) = (at.checked_sub(3), grid) else {
                    return TextElement::Opaque;
                };
                let offset = content_start + offset;
                if source.has_alternate_content_at(offset) {
                    TextElement::Opaque
                } else if source.processes_content_at(offset) {
                    TextElement::Process
                } else {
                    TextElement::Ignore
                }
            },
            &|formula| shift_formula(formula, formula_sheet, change),
        )?;
        return Ok((next != framed).then(|| Splice {
            start: content_start,
            end: content_end,
            text: next[3..next.len() - 4].to_string(),
        }));
    }
    let formula = quick_xml::escape::unescape(raw).map_err(quick_xml::Error::from)?;
    let shifted = shift_formula(&formula, formula_sheet, change);
    if shifted == formula {
        return Ok(None);
    }
    Ok(Some(Splice {
        start: content_start,
        end: content_end,
        text: escape(&shifted),
    }))
}

/// Removes the calculation chain — the part, its relationship and its
/// content type — when the workbook has one.
pub(crate) fn drop_calc_chain(package: &mut OpcPackage, workbook_part: &str) -> Result<()> {
    let rels_name = jade_opc::rels_part_name(workbook_part);
    let Some(rels_xml) = package.part_str(&rels_name)? else {
        return Ok(());
    };
    let relationships = jade_opc::parse_relationships(&rels_xml)?;
    let Some(target) = relationships.target_by_type_suffix("/calcChain") else {
        return Ok(());
    };
    let part = jade_opc::resolve_target(workbook_part, target);
    package.remove(&part);
    let rels_xml = remove_elements(&rels_xml, |element| {
        attribute(element, b"Type")
            .ok()
            .flatten()
            .is_some_and(|kind| kind.ends_with("/calcChain"))
    })?;
    package.replace(&rels_name, rels_xml.into_bytes());
    if let Some(types) = package.part_str("[Content_Types].xml")? {
        let wanted = format!("/{part}");
        let types = remove_elements(&types, |element| {
            local(element.name().as_ref()) == b"Override"
                && attribute(element, b"PartName")
                    .ok()
                    .flatten()
                    .is_some_and(|name| name == wanted)
        })?;
        package.replace("[Content_Types].xml", types.into_bytes());
    }
    Ok(())
}

/// `xml` without the elements `matches` picks (each removed whole).
pub(crate) fn remove_elements(
    xml: &str,
    matches: impl Fn(&quick_xml::events::BytesStart<'_>) -> bool,
) -> Result<String> {
    let mut reader = Reader::from_str(xml);
    reader.config_mut().trim_text(false);
    let mut buf = Vec::new();
    let mut splices = Vec::new();
    loop {
        let start = reader.buffer_position() as usize;
        let event = reader.read_event_into(&mut buf)?;
        match event {
            Event::Start(ref element) | Event::Empty(ref element) if matches(element) => {
                let name = element.name().as_ref().to_vec();
                if matches!(event, Event::Start(_)) {
                    reader.read_to_end_into(QName(&name), &mut Vec::new())?;
                }
                let end = reader.buffer_position() as usize;
                splices.push(Splice {
                    start,
                    end,
                    text: String::new(),
                });
            }
            Event::Eof => break,
            _ => {}
        }
        buf.clear();
    }
    Ok(apply(xml, splices))
}

fn model_formula(sheet: &Sheet, at: CellRef) -> Option<&str> {
    sheet.cell_at(at).and_then(|cell| cell.formula.as_deref())
}

/// The opening tag of `element` with `updates` applied: `Some` sets an
/// attribute (replacing it where it exists), `None` removes it.
pub(crate) fn rewrite(
    element: &quick_xml::events::BytesStart<'_>,
    updates: &[(&str, Option<String>)],
    empty: bool,
) -> Result<String> {
    let mut head = String::from("<");
    head.push_str(&String::from_utf8_lossy(element.name().as_ref()));
    let mut seen = Vec::new();
    for attribute in element.attributes() {
        let attribute = attribute?;
        let key = local(attribute.key.as_ref()).to_vec();
        let update = updates
            .iter()
            .find(|(name, _)| name.as_bytes() == key.as_slice());
        match update {
            Some((name, None)) => {
                seen.push(*name);
                continue;
            }
            Some((name, Some(value))) => {
                seen.push(*name);
                head.push(' ');
                head.push_str(&String::from_utf8_lossy(attribute.key.as_ref()));
                head.push_str("=\"");
                head.push_str(&escape(value));
                head.push('"');
            }
            None => {
                head.push(' ');
                head.push_str(&String::from_utf8_lossy(attribute.key.as_ref()));
                head.push_str("=\"");
                head.push_str(&escape(&attribute.unescape_value()?));
                head.push('"');
            }
        }
    }
    for (name, value) in updates {
        if let Some(value) = value {
            if !seen.contains(name) {
                head.push(' ');
                head.push_str(name);
                head.push_str("=\"");
                head.push_str(&escape(value));
                head.push('"');
            }
        }
    }
    head.push_str(if empty { "/>" } else { ">" });
    Ok(head)
}

/// `head` — an opening tag as text — with one attribute set.
pub(crate) fn rewrite_head_text(head: &str, key: &str, value: &str) -> Result<String> {
    let mut reader = Reader::from_str(head);
    reader.config_mut().trim_text(false);
    let mut buf = Vec::new();
    loop {
        match reader.read_event_into(&mut buf)? {
            Event::Start(ref element) => {
                return rewrite(element, &[(key, Some(value.to_string()))], false);
            }
            Event::Empty(ref element) => {
                return rewrite(element, &[(key, Some(value.to_string()))], true);
            }
            Event::Eof => return Ok(head.to_string()),
            _ => {}
        }
    }
}

fn namespace_prefix(name: &[u8]) -> String {
    match name.iter().position(|byte| *byte == b':') {
        Some(index) => String::from_utf8_lossy(&name[..=index]).into_owned(),
        None => String::new(),
    }
}

pub(crate) fn reference_text(at: CellRef) -> String {
    let mut text = String::new();
    push_reference(&mut text, at);
    text
}

/// Adds [`reference_text`] of `at` to `out`.
pub(crate) fn push_reference(out: &mut String, at: CellRef) {
    // Filled from its end: seven letters and ten digits at the most.
    let mut text = [0u8; 17];
    let mut start = text.len();
    let mut row = u64::from(at.row) + 1;
    while row > 0 {
        start -= 1;
        text[start] = b'0' + (row % 10) as u8;
        row /= 10;
    }
    let mut column = u64::from(at.column) + 1;
    while column > 0 {
        start -= 1;
        text[start] = b'A' + ((column - 1) % 26) as u8;
        column = (column - 1) / 26;
    }
    out.extend(text[start..].iter().map(|byte| char::from(*byte)));
}

pub(crate) fn range_text(range: CellRange) -> String {
    if range.start == range.end {
        reference_text(range.start)
    } else {
        format!(
            "{}:{}",
            reference_text(range.start),
            reference_text(range.end)
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn references_are_written_as_they_are_read() {
        for text in ["A1", "Z9", "AA10", "AZ99", "BA100", "ZZ1000", "XFD1048576"] {
            assert_eq!(reference_text(CellRef::parse(text).unwrap()), text);
        }
        // The largest a `CellRef` holds still fits.
        let largest = reference_text(CellRef::new(u32::MAX, u32::MAX));
        assert!(largest.ends_with("4294967296"), "{largest}");
    }

    const SHEET: &str = concat!(
        "<worksheet xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\">",
        "<dimension ref=\"A1:C6\"/><sheetData>",
        "<row r=\"1\" spans=\"1:3\"><c r=\"A1\"><v>1</v></c><c r=\"B1\" s=\"2\"><f>A3*2</f><v>6</v></c></row>\n",
        "<row r=\"3\" ht=\"20\" customHeight=\"1\" spans=\"1:3\"><c r=\"A3\" t=\"str\"><v>r=</v></c><c r=\"C3\"/></row>",
        "<row r=\"4\"/><row r=\"5\"><c r=\"A5\"><f>IF(A1&lt;2,\"x\",Other!A9)</f><v>1</v></c>",
        "<c r=\"B5\"><f>SUM(A1:A4)</f></c><c r=\"C5\"><f/></c></row></sheetData>",
        "<mergeCells count=\"1\"><mergeCell ref=\"A5:B6\"/></mergeCells></worksheet>",
    );
    const SHARED: &str = concat!(
        "<worksheet xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\"><sheetData>",
        "<row r=\"2\"><c r=\"A2\"><f t=\"shared\" ref=\"A2:A3\" si=\"0\">B2+1</f><v>1</v></c></row>",
        "<row r=\"3\"><c r=\"A3\"><f t=\"shared\" si=\"0\"/><v>1</v></c></row></sheetData></worksheet>",
    );

    fn change(axis: Axis, at: u32, count: u32, inserted: bool) -> StructureChange {
        StructureChange {
            sheet: "Sheet1".into(),
            axis,
            at,
            count,
            inserted,
        }
    }

    #[test]
    fn rows_moved_in_one_scan_are_written_as_the_walk_writes_them() {
        let mut changes = vec![];
        for axis in [Axis::Rows, Axis::Columns] {
            for at in 0..6 {
                for count in 1..3 {
                    changes.push(change(axis, at, count, true));
                    changes.push(change(axis, at, count, false));
                }
            }
        }
        for xml in [SHEET, SHARED] {
            let sheet =
                jade_xlsx_reader::sheet::parse_sheet("Sheet1", "sheet1.xml", xml, &[]).unwrap();
            for change in &changes {
                for changed in [true, false] {
                    let Some(rows) = shift_plain_rows(xml, &sheet, changed, change).unwrap() else {
                        assert!(xml == SHARED && changed && !change.inserted, "{change:?}");
                        continue;
                    };
                    let around = WithoutRows::of(xml).unwrap().text;
                    let around = shift_whole(&around, &sheet, changed, change).unwrap();
                    // Only what separates a removed row from the next may differ.
                    let walked = shift_whole(xml, &sheet, changed, change).unwrap();
                    assert_eq!(
                        WithoutRows::with_rows(&around, &rows)
                            .unwrap()
                            .replace('\n', ""),
                        walked.replace('\n', ""),
                        "{change:?} {changed}"
                    );
                }
            }
        }
    }
}
