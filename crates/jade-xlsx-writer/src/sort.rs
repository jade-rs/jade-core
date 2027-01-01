//! Permute a rectangular row range while preserving the original cell XML.
use crate::{
    auto_filter::{children, head_attribute},
    patch::{
        apply, attribute, detach_edited_shared_formulas, escape, namespace_prefix, push_head,
        Splice,
    },
    shift::{formula_at, push_reference, range_text, reference_text},
    CellEdit, NewValue, Result, WriteError,
};
use jade_opc::OpcPackage;
use jade_xlsx_reader::{Axis, CellRange, CellRef, Sheet};
use quick_xml::{
    events::Event,
    name::{QName, ResolveResult},
    NsReader,
};
use std::collections::{BTreeMap, BTreeSet};

pub const SORT_ROW_LIMIT: u32 = 100_000;
pub const SORT_CELL_LIMIT: u64 = 1_000_000;
fn error(message: impl Into<String>) -> WriteError {
    WriteError::Sort(message.into())
}
pub fn intersects(a: CellRange, b: CellRange) -> bool {
    a.start.row <= b.end.row
        && b.start.row <= a.end.row
        && a.start.column <= b.end.column
        && b.start.column <= a.end.column
}
fn namespace(ns: ResolveResult<'_>) -> Option<Vec<u8>> {
    match ns {
        ResolveResult::Unbound => Some(vec![]),
        ResolveResult::Bound(ns) => Some(ns.as_ref().to_vec()),
        _ => None,
    }
}
#[derive(Clone)]
struct RawCell {
    at: CellRef,
    start: usize,
    end: usize,
    xml: String,
}
/// The owned cells of `range`, with their XML when `text` asks for it.
fn cells(xml: &str, range: CellRange, text: bool) -> Result<Vec<RawCell>> {
    // What the sheet itself declares holds wherever a cell goes. Only when
    // some row declares a namespace can a cell lose, or change, a prefix by
    // moving, and then it takes along all it could see.
    let rows_declare = text
        && xml
            .find("sheetData")
            .zip(xml.rfind("sheetData"))
            .is_some_and(|(start, end)| xml[start..end].contains("xmlns"));
    let mut reader = NsReader::from_str(xml);
    let mut stack = Vec::<(String, Option<Vec<u8>>, BTreeMap<String, String>)>::new();
    let mut root_ns = None;
    let mut row = 0;
    let mut next_row = 0;
    let mut next_column = 0;
    let mut cells = vec![];
    loop {
        let start = reader.buffer_position() as usize;
        let event = reader.read_event()?;
        match event {
            Event::Start(ref element) | Event::Empty(ref element) => {
                let empty = matches!(event, Event::Empty(_));
                let name = element.name();
                let (ns, local) = reader.resolver().resolve_element(name);
                let ns = namespace(ns);
                let local = String::from_utf8_lossy(local.as_ref()).into_owned();
                let mut declarations = stack
                    .last()
                    .map(|(_, _, attrs)| attrs.clone())
                    .unwrap_or_default();
                for attr in element.attributes().filter(|_| rows_declare) {
                    let attr = attr?;
                    let key = String::from_utf8_lossy(attr.key.as_ref()).into_owned();
                    if key == "xmlns" || key.starts_with("xmlns:") {
                        declarations.insert(key, attr.unescape_value()?.into_owned());
                    }
                }
                if stack.is_empty() && local == "worksheet" {
                    root_ns = ns.clone();
                }
                let owned = ns == root_ns && root_ns.is_some();
                if matches!(local.as_str(), "row" | "c")
                    && !owned
                    && stack.iter().any(|(local, _, _)| local == "sheetData")
                {
                    return Err(error("foreign cell/row elements cannot yet be sorted"));
                }
                if local == "row"
                    && owned
                    && attribute(element, b"outlineLevel")?.is_some_and(|v| v != "0")
                {
                    return Err(error("outlined sheets cannot yet be sorted"));
                }

                if stack.len() == 2 && stack[1].0 == "sheetData" && owned && local == "row" {
                    row = attribute(element, b"r")?
                        .and_then(|v| v.parse::<u32>().ok())
                        .and_then(|v| v.checked_sub(1))
                        .unwrap_or(next_row);
                    next_row = row + 1;
                    next_column = 0;
                }
                if stack.len() == 3
                    && stack[1].0 == "sheetData"
                    && stack[2].0 == "row"
                    && owned
                    && local == "c"
                {
                    let at = attribute(element, b"r")?
                        .and_then(|v| CellRef::parse(&v).ok())
                        .unwrap_or(CellRef::new(next_column, row));
                    next_column = at.column + 1;
                    let head = reader.buffer_position() as usize;
                    if !empty {
                        reader.read_to_end(QName(name.as_ref()))?;
                    }
                    let end = reader.buffer_position() as usize;
                    if range.contains(at) {
                        let mut moved = String::new();
                        if text {
                            moved.push_str(&xml[start..head]);
                            // A row can supply aliases absent at the
                            // destination row.
                            for (key, value) in &declarations {
                                moved = head_attribute(&moved, key, value)?;
                            }
                            moved.push_str(&xml[head..end]);
                        }
                        cells.push(RawCell {
                            at,
                            start,
                            end,
                            xml: moved,
                        });
                    }
                    continue;
                }
                if !empty {
                    stack.push((local, ns, declarations));
                }
            }
            Event::End(_) => {
                stack.pop();
            }
            Event::Eof => break,
            _ => {}
        }
    }
    Ok(cells)
}
fn relocate_cell(raw: &str, to: CellRef, style: u32, formula: Option<&str>) -> Result<String> {
    // Without a formula only the tag changes.
    if !raw.contains("<f") && !raw.contains(":f") {
        if let Some(head) = tag_end(raw) {
            let tag = head_attribute(&raw[..head], "r", &reference_text(to))?;
            return Ok(head_attribute(&tag, "s", &style.to_string())? + &raw[head..]);
        }
    }
    let mut reader = NsReader::from_str(raw);
    let mut root_ns = None;
    let mut depth = 0;
    let mut splices = vec![];
    loop {
        let start = reader.buffer_position() as usize;
        let event = reader.read_event()?;
        match event {
            Event::Start(ref element) | Event::Empty(ref element) => {
                let empty = matches!(event, Event::Empty(_));
                let name = element.name();
                let (ns, local) = reader.resolver().resolve_element(name);
                let ns = namespace(ns);
                if depth == 0 {
                    root_ns = ns;
                    let head = reader.buffer_position() as usize;
                    let rewritten = head_attribute(
                        &head_attribute(&raw[start..head], "r", &reference_text(to))?,
                        "s",
                        &style.to_string(),
                    )?;
                    splices.push(Splice {
                        start,
                        end: head,
                        text: rewritten,
                    });
                } else if depth == 1 && ns == root_ns && local.as_ref() == b"f" {
                    if attribute(element, b"t")?.is_some_and(|kind| kind != "normal") {
                        return Err(error("array/data-table formulas cannot yet be sorted"));
                    }
                    let prefix = namespace_prefix(name.as_ref());
                    if !empty {
                        reader.read_to_end(QName(name.as_ref()))?;
                    }
                    let end = reader.buffer_position() as usize;
                    if let Some(formula) = formula {
                        splices.push(Splice {
                            start,
                            end,
                            text: format!("<{prefix}f>{}</{prefix}f>", escape(formula)),
                        });
                    }
                    continue;
                }
                depth += usize::from(!empty);
            }
            Event::End(_) => {
                depth -= 1;
            }
            Event::Eof => break,
            _ => {}
        }
    }
    Ok(apply(raw, splices))
}

/// Where the tag opening `xml` ends, `>` in an attribute's value aside.
pub(crate) fn tag_end(xml: &str) -> Option<usize> {
    let mut quote = None;
    for (at, byte) in xml.bytes().enumerate() {
        match (quote, byte) {
            (Some(open), _) if open == byte => quote = None,
            (Some(_), _) => {}
            (None, b'"' | b'\'') => quote = Some(byte),
            (None, b'>') => return Some(at + 1),
            _ => {}
        }
    }
    None
}

/// `contains`, for the few words looked for through a whole sheet.
fn mentions(xml: &str, word: &str) -> bool {
    memchr::memmem::find(xml.as_bytes(), word.as_bytes()).is_some()
}

fn check_formula_regions(xml: &str, range: CellRange) -> Result<()> {
    if !mentions(xml, "array") && !mentions(xml, "dataTable") {
        return Ok(());
    }
    let mut reader = NsReader::from_str(xml);
    let mut root_ns = None;
    let mut stack = Vec::<(String, Option<Vec<u8>>)>::new();
    loop {
        let event = reader.read_event()?;
        match event {
            Event::Start(ref element) | Event::Empty(ref element) => {
                let empty = matches!(event, Event::Empty(_));
                let (ns, local) = reader.resolver().resolve_element(element.name());
                let ns = namespace(ns);
                let local = String::from_utf8_lossy(local.as_ref()).into_owned();
                if stack.is_empty() {
                    root_ns = ns.clone();
                }
                if local == "f"
                    && ns == root_ns
                    && stack.len() == 4
                    && stack[1].0 == "sheetData"
                    && stack[2].0 == "row"
                    && stack[3].0 == "c"
                    && stack[1..].iter().all(|(_, ns)| ns == &root_ns)
                    && attribute(element, b"t")?
                        .is_some_and(|kind| matches!(kind.as_str(), "array" | "dataTable"))
                    && attribute(element, b"ref")?
                        .and_then(|v| CellRange::parse(&v).ok())
                        .is_some_and(|r| intersects(r, range))
                {
                    return Err(error(
                        "array/data-table formula regions cannot yet be sorted",
                    ));
                }
                if !empty {
                    stack.push((local, ns));
                }
            }
            Event::End(_) => {
                stack.pop();
            }
            Event::Eof => break,
            _ => {}
        }
    }
    Ok(())
}
/// Sorts `range`: its lines along `axis` are put in the given order, and what
/// `state` says is saved as the way to sort them again — nothing, dropping
/// what was saved, when `None`. `table` names the table whose rows they are.
///
/// `order[destination - first]` is the source line, `first` being where
/// `range` starts along `axis`. Row sizes and row defaults stay at their
/// worksheet positions; cell formats become explicit where necessary so
/// inherited source formatting moves too.
pub fn sort(
    original: &[u8],
    sheet: &Sheet,
    table: Option<&str>,
    range: CellRange,
    axis: Axis,
    order: &[u32],
    state: Option<&SortState>,
) -> Result<Vec<u8>> {
    let mut package = OpcPackage::open(original)?;
    permute(&mut package, original, sheet, range, axis, order)?;
    match state {
        Some(state) => write_sort_state(&mut package, sheet, table, range, state)?,
        None => clear_sort_state(&mut package, sheet, table, range)?,
    }
    Ok(package.write()?)
}

/// How a sort by value is saved, for the file to sort the same way again.
pub struct SortState {
    /// Each key's column, whether it descends, and the custom list it follows,
    /// its entries joined by commas.
    pub keys: Vec<(u32, bool, Option<String>)>,
    pub case_sensitive: bool,
}

fn permute(
    package: &mut OpcPackage,
    original: &[u8],
    sheet: &Sheet,
    range: CellRange,
    axis: Axis,
    order: &[u32],
) -> Result<()> {
    let lines = match axis {
        Axis::Rows => range.start.row..=range.end.row,
        Axis::Columns => range.start.column..=range.end.column,
    };
    let first = *lines.start();
    let height = range
        .end
        .row
        .checked_sub(range.start.row)
        .and_then(|n| n.checked_add(1))
        .ok_or_else(|| error("invalid sort range"))?;
    let width = range
        .end
        .column
        .checked_sub(range.start.column)
        .and_then(|n| n.checked_add(1))
        .ok_or_else(|| error("invalid sort range"))?;
    if height > SORT_ROW_LIMIT || u64::from(height) * u64::from(width) > SORT_CELL_LIMIT {
        return Err(error("sort row/cell limit exceeded"));
    }
    if order.len() != lines.clone().count()
        || order.iter().copied().collect::<BTreeSet<_>>() != lines.clone().collect()
    {
        return Err(error("invalid row permutation"));
    }
    if sheet.merges.iter().any(|merge| intersects(*merge, range)) {
        return Err(error("merged sort ranges are not supported yet"));
    }
    if sheet
        .data_validations
        .iter()
        .any(|rule| rule.ranges.iter().any(|r| intersects(*r, range)))
    {
        return Err(error(
            "sorting ranges with data validation is not supported yet",
        ));
    }
    if sheet.shapes.iter().any(|shape| {
        intersects(
            CellRange {
                start: shape.from,
                end: shape.to.unwrap_or(shape.from),
            },
            range,
        )
    }) {
        return Err(error("sorting anchored drawings is not supported yet"));
    }
    let (styles_part, styles) = crate::styles_part(original)?;
    if package.part(&styles_part).is_none() {
        crate::styles::install_styles_relationship(package, &styles_part)?;
        package.replace(&styles_part, styles.into_bytes());
    }
    let xml = package
        .part_str(&sheet.part_name)?
        .ok_or_else(|| WriteError::MissingPart(sheet.part_name.clone()))?;
    let (_, nodes) = children(&xml, "worksheet")?;
    check_formula_regions(&xml, range)?;
    if nodes.iter().any(|node| {
        matches!(
            node.local.as_str(),
            "sheetProtection" | "protectedRanges" | "pivotTableParts"
        )
    }) {
        return Err(error("protected/pivot sheets cannot yet be sorted"));
    }
    let expanded = if mentions(&xml, "shared") {
        let touched: Vec<_> = cells(&xml, range, false)?
            .iter()
            .map(|cell| CellEdit {
                reference: cell.at,
                value: NewValue::Blank,
                style_index: None,
            })
            .collect();
        detach_edited_shared_formulas(&xml, &touched)?
    } else {
        xml
    };
    let written = match permuted_in_place(&expanded, sheet, range, axis, order)? {
        Some(written) => {
            debug_assert_eq!(
                Some(&written),
                permuted(&expanded, sheet, range, axis, order).ok().as_ref(),
                "cells put straight in their places are where patching puts them"
            );
            written
        }
        None => permuted(&expanded, sheet, range, axis, order)?,
    };
    let inverse: BTreeMap<_, _> = order
        .iter()
        .enumerate()
        .map(|(offset, line)| (*line, first + offset as u32))
        .collect();
    let moved_to = Moved { axis, to: &inverse };
    let written = relocate_hyperlinks(&written, range, &moved_to)?;
    package.replace(&sheet.part_name, written.into_bytes());
    let rels = package
        .part_str(&jade_opc::rels_part_name(&sheet.part_name))?
        .map(|xml| jade_opc::parse_relationships(&xml))
        .transpose()?
        .unwrap_or_default();
    if rels.target_by_type_suffix("/threadedComment").is_some()
        || rels.target_by_type_suffix("/threadedComments").is_some()
    {
        return Err(error("threaded comments cannot yet be sorted"));
    }
    if let Some(target) = rels.target_by_type_suffix("/comments") {
        let part = jade_opc::resolve_target(&sheet.part_name, target);
        let xml = package
            .part_str(&part)?
            .ok_or_else(|| WriteError::MissingPart(part.clone()))?;
        package.replace(
            &part,
            relocate_comments(&xml, range, &moved_to)?.into_bytes(),
        );
    }
    if let Some(target) = rels.target_by_type_suffix("/vmlDrawing") {
        let part = jade_opc::resolve_target(&sheet.part_name, target);
        let xml = package
            .part_str(&part)?
            .ok_or_else(|| WriteError::MissingPart(part.clone()))?;
        package.replace(&part, relocate_vml(&xml, range, &moved_to)?.into_bytes());
    }
    crate::mark_package_for_recalculation(package)?;
    Ok(())
}
/// Each cell of `range` a permutation fills, as `(from, to)`.
fn moves(
    range: CellRange,
    axis: Axis,
    order: &[u32],
) -> impl Iterator<Item = (CellRef, CellRef)> + '_ {
    let (first, across) = match axis {
        Axis::Rows => (range.start.row, range.start.column..=range.end.column),
        Axis::Columns => (range.start.column, range.start.row..=range.end.row),
    };
    // The cell `along` the axis and `across` it.
    let at = move |along: u32, across: u32| match axis {
        Axis::Rows => CellRef::new(across, along),
        Axis::Columns => CellRef::new(along, across),
    };
    order.iter().enumerate().flat_map(move |(offset, source)| {
        across
            .clone()
            .map(move |cross| (at(*source, cross), at(first + offset as u32, cross)))
    })
}

/// [`permuted`] for a sheet whose cells one scan finds, and a move that only
/// exchanges cells the sheet has: each goes straight to its new place.
/// `None` when that does not describe this sort.
fn permuted_in_place(
    xml: &str,
    sheet: &Sheet,
    range: CellRange,
    axis: Axis,
    order: &[u32],
) -> Result<Option<String>> {
    // Outlined sheets are refused by the full path.
    if mentions(xml, "outlineLevel") {
        return Ok(None);
    }
    let Some(grid) = jade_xlsx_reader::cell_content::plain_spans(xml)? else {
        return Ok(None);
    };
    let spans = grid.cells;
    let mut rows = Vec::<(u32, std::ops::Range<usize>)>::new();
    for (index, span) in spans.iter().enumerate() {
        match rows.last_mut() {
            Some((row, cells)) if *row == span.at.row => cells.end = index + 1,
            _ => rows.push((span.at.row, index..index + 1)),
        }
    }
    // The cells of the row last asked for are kept: a move of rows asks for a
    // whole row at a time, mostly one cell after the other.
    type Kept = Option<(u32, std::ops::Range<usize>, usize)>;
    let find = |kept: &mut Kept, at: CellRef| {
        if kept.as_ref().is_none_or(|(row, ..)| *row != at.row) {
            let row = rows.binary_search_by_key(&at.row, |(row, _)| *row).ok()?;
            let (row, cells) = rows[row].clone();
            *kept = Some((row, cells.clone(), cells.start));
        }
        let (_, cells, next) = kept.as_mut()?;
        if cells.contains(next) && spans[*next].at == at {
            *next += 1;
            return Some(*next - 1);
        }
        spans[cells.clone()]
            .binary_search_by_key(&at.column, |span| span.at.column)
            .ok()
            .map(|index| {
                *next = cells.start + index + 1;
                *next - 1
            })
    };
    let (mut from_row, mut to_row) = (None, None);
    let mut placed = Vec::with_capacity(spans.len());
    for (from, to) in moves(range, axis, order) {
        // A cell on one side only is made, or leaves a format behind.
        let (Some(source), Some(target)) = (find(&mut from_row, from), find(&mut to_row, to))
        else {
            return Ok(None);
        };
        placed.push((target, source, from, to));
    }
    placed.sort_unstable_by_key(|(target, ..)| *target);
    let mut written = String::with_capacity(xml.len() + xml.len() / 16);
    let mut copied = 0;
    let (mut reference, mut style_text) = (String::new(), String::new());
    let mut styled = None;
    // The row last read from, and where its next cell is.
    let (mut read, mut next) = (None::<&jade_xlsx_reader::Row>, 0);
    for (target, source, from, to) in placed {
        written.push_str(&xml[copied..spans[target].start]);
        copied = spans[target].end;
        if read.is_none_or(|row| row.index != from.row) {
            (read, next) = (sheet.row(from.row), 0);
        }
        let cell = read.and_then(|row| {
            let beside = row.cells.get(next).filter(|cell| cell.reference == from);
            beside.or_else(|| row.cell(from.column))
        });
        next += 1;
        let style = sheet
            .effective_style_index_in_row(from, cell.and_then(|cell| cell.style_index), read)
            .unwrap_or(0);
        let formula = cell
            .and_then(|cell| cell.formula.as_ref())
            .map(|formula| jade_xlsx_reader::translate_formula(formula, from, to));
        let raw = &xml[spans[source].start..spans[source].end];
        let head = tag_end(raw);
        // Where the formula is, when the cell has one: a plain `<f>`, alone.
        let inside = head.unwrap_or(0);
        let found = formula_at(&raw[inside..]).map(|at| inside + at);
        let formula_range = match (found, &formula) {
            (None, None) => Some(raw.len()..raw.len()),
            (Some(at), Some(_)) if raw[at..].starts_with("<f>") => raw[at..]
                .find("</f>")
                .map(|end| at..at + end + "</f>".len())
                .filter(|range| formula_at(&raw[range.end..]).is_none()),
            _ => None,
        };
        let (Some(head), Some(formula_range)) = (head, formula_range) else {
            written.push_str(&relocate_cell(raw, to, style, formula.as_deref())?);
            continue;
        };
        reference.clear();
        push_reference(&mut reference, to);
        if styled != Some(style) {
            styled = Some(style);
            style_text = style.to_string();
        }
        match after_place_and_style(&raw[..head]) {
            Some(rest) => {
                written.push_str("<c r=\"");
                written.push_str(&reference);
                written.push_str("\" s=\"");
                written.push_str(&style_text);
                written.push_str(rest);
            }
            None => match after_place_unstyled(&raw[..head]) {
                Some((rest, close)) => {
                    let parts = [
                        "<c r=\"",
                        &reference,
                        rest,
                        " s=\"",
                        &style_text,
                        "\"",
                        close,
                    ];
                    parts.iter().for_each(|part| written.push_str(part));
                }
                None => push_head(
                    &mut written,
                    &raw[..head],
                    [(" r=\"", &reference), (" s=\"", &style_text)],
                ),
            },
        }
        written.push_str(&raw[head..formula_range.start]);
        if let Some(formula) = &formula {
            written.push_str("<f>");
            written.push_str(&escape(formula));
            written.push_str("</f>");
        }
        written.push_str(&raw[formula_range.end..]);
    }
    written.push_str(&xml[copied..]);
    Ok(Some(written))
}

/// What follows the style of a cell's tag written `<c r="…" s="…`, as Excel
/// writes them; `None` for any other.
fn after_place_and_style(head: &str) -> Option<&str> {
    let (_, rest) = head.strip_prefix("<c r=\"")?.split_once('"')?;
    let rest = rest.strip_prefix(" s=\"")?;
    rest.find('"').map(|at| &rest[at..])
}

/// What follows the place of a cell's tag written `<c r="…"` and without a
/// style, from the quote on, and how the tag closes; `None` for any other.
fn after_place_unstyled(head: &str) -> Option<(&str, &str)> {
    let from = head.strip_prefix("<c r=\"")?;
    let rest = &from[from.find('"')?..];
    if rest.as_bytes().windows(3).any(|part| part == b" s=") {
        return None;
    }
    let close = if rest.ends_with("/>") { 2 } else { 1 };
    Some(rest.split_at(rest.len() - close))
}

/// The sheet with the cells of `range` in the places `order` gives them.
fn permuted(
    xml: &str,
    sheet: &Sheet,
    range: CellRange,
    axis: Axis,
    order: &[u32],
) -> Result<String> {
    let raw: BTreeMap<_, _> = cells(xml, range, true)?
        .into_iter()
        .map(|cell| (cell.at, cell.xml))
        .collect();
    let model: BTreeMap<_, _> = sheet
        .rows
        .iter()
        .flat_map(|row| &row.cells)
        .filter(|cell| range.contains(cell.reference))
        .map(|cell| (cell.reference, cell))
        .collect();
    let mut edits = vec![];
    let mut moved = BTreeMap::new();
    for (from, to) in moves(range, axis, order) {
        let cell = model.get(&from);
        let style = sheet
            .effective_style_index(from, cell.and_then(|cell| cell.style_index))
            .unwrap_or(0);
        if let Some(raw) = raw.get(&from) {
            let formula = cell
                .and_then(|cell| cell.formula.as_ref())
                .map(|formula| jade_xlsx_reader::translate_formula(formula, from, to));
            moved.insert(to, relocate_cell(raw, to, style, formula.as_deref())?);
            edits.push(CellEdit {
                reference: to,
                value: NewValue::Blank,
                style_index: Some(style),
            });
        } else {
            let default = sheet.effective_style_index(to, None).unwrap_or(0);
            edits.push(CellEdit {
                reference: to,
                value: if style == default {
                    NewValue::Remove
                } else {
                    NewValue::Blank
                },
                style_index: Some(style),
            });
        }
    }
    let skeleton = crate::patch_sheet(xml, &edits)?;
    let splices = cells(&skeleton, range, false)?
        .into_iter()
        .filter_map(|cell| {
            moved.remove(&cell.at).map(|text| Splice {
                start: cell.start,
                end: cell.end,
                text,
            })
        })
        .collect();
    Ok(apply(&skeleton, splices))
}

/// Where a permutation moves the rows (or columns) it moves.
struct Moved<'a> {
    axis: Axis,
    to: &'a BTreeMap<u32, u32>,
}

impl Moved<'_> {
    fn cell(&self, at: CellRef) -> CellRef {
        match self.axis {
            Axis::Rows => CellRef::new(at.column, self.to[&at.row]),
            Axis::Columns => CellRef::new(self.to[&at.column], at.row),
        }
    }
}

fn relocate_comments(xml: &str, range: CellRange, order: &Moved<'_>) -> Result<String> {
    let mut reader = NsReader::from_str(xml);
    let mut root_ns = None;
    let mut depth = 0;
    let mut in_list = false;
    let mut splices = vec![];
    loop {
        let start = reader.buffer_position() as usize;
        let event = reader.read_event()?;
        match event {
            Event::Start(ref element) | Event::Empty(ref element) => {
                let empty = matches!(event, Event::Empty(_));
                let (ns, local) = reader.resolver().resolve_element(element.name());
                let ns = namespace(ns);
                if depth == 0 {
                    root_ns = ns.clone();
                }
                if depth == 1 && ns == root_ns && local.as_ref() == b"commentList" {
                    in_list = !empty;
                }
                if depth == 2 && in_list && ns == root_ns && local.as_ref() == b"comment" {
                    if let Some(at) = attribute(element, b"ref")?
                        .and_then(|v| CellRef::parse(&v).ok())
                        .filter(|at| range.contains(*at))
                    {
                        let to = order.cell(at);
                        splices.push(Splice {
                            start,
                            end: reader.buffer_position() as usize,
                            text: head_attribute(
                                &xml[start..reader.buffer_position() as usize],
                                "ref",
                                &reference_text(to),
                            )?,
                        });
                    }
                }
                depth += usize::from(!empty);
            }
            Event::End(_) => {
                depth -= 1;
                if depth == 1 {
                    in_list = false;
                }
            }
            Event::Eof => break,
            _ => {}
        }
    }
    Ok(apply(xml, splices))
}
fn relocate_hyperlinks(xml: &str, range: CellRange, order: &Moved<'_>) -> Result<String> {
    if !mentions(xml, "hyperlink") {
        return Ok(xml.into());
    }
    let mut reader = NsReader::from_str(xml);
    let mut root_ns = None;
    let mut depth = 0;
    let mut inside = false;
    let mut splices = vec![];
    loop {
        let start = reader.buffer_position() as usize;
        let event = reader.read_event()?;
        match event {
            Event::Start(ref element) | Event::Empty(ref element) => {
                let empty = matches!(event, Event::Empty(_));
                let (ns, local) = reader.resolver().resolve_element(element.name());
                let ns = namespace(ns);
                if depth == 0 {
                    root_ns = ns.clone();
                }
                if depth == 1 && ns == root_ns && local.as_ref() == b"hyperlinks" {
                    inside = !empty;
                }
                if depth == 2 && inside && ns == root_ns && local.as_ref() == b"hyperlink" {
                    if let Some(at) = attribute(element, b"ref")?
                        .and_then(|v| CellRange::parse(&v).ok())
                        .filter(|at| intersects(*at, range))
                    {
                        if at.start != at.end {
                            return Err(error("range hyperlinks cannot yet be sorted"));
                        }
                        let to = order.cell(at.start);
                        splices.push(Splice {
                            start,
                            end: reader.buffer_position() as usize,
                            text: head_attribute(
                                &xml[start..reader.buffer_position() as usize],
                                "ref",
                                &reference_text(to),
                            )?,
                        });
                    }
                }
                depth += usize::from(!empty);
            }
            Event::End(_) => {
                depth -= 1;
                if depth == 1 {
                    inside = false;
                }
            }
            Event::Eof => break,
            _ => {}
        }
    }
    Ok(apply(xml, splices))
}
fn relocate_vml(xml: &str, range: CellRange, order: &Moved<'_>) -> Result<String> {
    const EXCEL_NS: &[u8] = b"urn:schemas-microsoft-com:office:excel";
    let mut reader = NsReader::from_str(xml);
    let mut declarations = Vec::<BTreeMap<String, String>>::new();
    let mut splices = vec![];
    loop {
        let start = reader.buffer_position() as usize;
        let event = reader.read_event()?;
        match event {
            Event::Start(ref element) | Event::Empty(ref element) => {
                let empty = matches!(event, Event::Empty(_));
                let (ns, local) = reader.resolver().resolve_element(element.name());
                let excel = matches!(ns,ResolveResult::Bound(ns) if ns.as_ref()==EXCEL_NS);
                let mut scope = declarations.last().cloned().unwrap_or_default();
                for attr in element.attributes() {
                    let attr = attr?;
                    let key = String::from_utf8_lossy(attr.key.as_ref()).into_owned();
                    if key == "xmlns" || key.starts_with("xmlns:") {
                        scope.insert(key, attr.unescape_value()?.into_owned());
                    }
                }
                if !empty
                    && excel
                    && local.as_ref() == b"ClientData"
                    && attribute(element, b"ObjectType")?.as_deref() == Some("Note")
                {
                    let head = reader.buffer_position() as usize;
                    let name = element.name().as_ref().to_vec();
                    reader.read_to_end(QName(&name))?;
                    let end = reader.buffer_position() as usize;
                    let close = xml[..end].rfind("</").unwrap_or(head);
                    let raw = &xml[head..close];
                    let mut bound_head = xml[start..head].to_string();
                    for (key, value) in scope {
                        bound_head = head_attribute(&bound_head, &key, &value)?;
                    }
                    let shift = bound_head.len();
                    let bound = format!("{bound_head}{}", &xml[head..end]);
                    let mut child = NsReader::from_str(&bound);
                    let mut depth = 0;
                    let mut fields = vec![];
                    loop {
                        let event = child.read_event()?;
                        match event {
                            Event::Start(ref field) | Event::Empty(ref field) => {
                                let empty = matches!(event, Event::Empty(_));
                                let (ns, local) = child.resolver().resolve_element(field.name());
                                if !empty
                                    && depth == 1
                                    && matches!(ns,ResolveResult::Bound(ns) if ns.as_ref()==EXCEL_NS)
                                    && matches!(local.as_ref(), b"Row" | b"Column" | b"Anchor")
                                {
                                    let key = String::from_utf8_lossy(local.as_ref()).into_owned();
                                    let a = child.buffer_position() as usize;
                                    child.read_to_end(field.name())?;
                                    let end = child.buffer_position() as usize;
                                    let b = bound[..end].rfind("</").unwrap_or(a);
                                    fields.push((key, a - shift, b - shift));
                                    continue;
                                }
                                depth += usize::from(!empty);
                            }
                            Event::End(_) => {
                                depth -= 1;
                            }
                            Event::Eof => break,
                            _ => {}
                        }
                    }
                    let value = |key: &str| {
                        fields
                            .iter()
                            .find(|(k, _, _)| k == key)
                            .and_then(|(_, a, b)| raw[*a..*b].trim().parse::<u32>().ok())
                    };
                    if let (Some(row), Some(column)) = (value("Row"), value("Column")) {
                        if range.contains(CellRef::new(column, row)) {
                            // The note's row (or column) moves with its cell,
                            // and its box the same distance.
                            let (field, from, anchors, last) = match order.axis {
                                Axis::Rows => ("Row", row, [2, 6], 1_048_575),
                                Axis::Columns => ("Column", column, [0, 4], 16_383),
                            };
                            let to = order.to[&from];
                            let delta = i64::from(to) - i64::from(from);
                            let mut changes = vec![];
                            for (key, a, b) in fields {
                                if key == field {
                                    changes.push(Splice {
                                        start: a,
                                        end: b,
                                        text: to.to_string(),
                                    });
                                } else if key == "Anchor" {
                                    let mut parts: Vec<_> = raw[a..b]
                                        .split(',')
                                        .map(|v| v.trim().to_string())
                                        .collect();
                                    if parts.len() == 8 {
                                        for index in anchors {
                                            if let Ok(value) = parts[index].parse::<i64>() {
                                                parts[index] =
                                                    (value + delta).clamp(0, last).to_string();
                                            }
                                        }
                                        changes.push(Splice {
                                            start: a,
                                            end: b,
                                            text: parts.join(", "),
                                        });
                                    }
                                }
                            }
                            splices.push(Splice {
                                start: head,
                                end: close,
                                text: apply(raw, changes),
                            });
                        }
                    }
                    continue;
                }
                if !empty {
                    declarations.push(scope);
                }
            }
            Event::End(_) => {
                declarations.pop();
            }
            Event::Eof => break,
            _ => {}
        }
    }
    Ok(apply(xml, splices))
}

struct SavedSort {
    start: usize,
    end: usize,
    direct: bool,
    range: Option<CellRange>,
    xml: String,
}
fn saved_sorts(xml: &str) -> Result<Vec<SavedSort>> {
    if !mentions(xml, "sortState") {
        return Ok(Vec::new());
    }
    let mut reader = NsReader::from_str(xml);
    let mut root_ns = None;
    let mut stack = Vec::<(String, BTreeMap<String, String>, bool)>::new();
    let mut sorts = vec![];
    loop {
        let start = reader.buffer_position() as usize;
        let event = reader.read_event()?;
        match event {
            Event::Start(ref element) | Event::Empty(ref element) => {
                let empty = matches!(event, Event::Empty(_));
                let name = element.name();
                let (ns, local) = reader.resolver().resolve_element(name);
                let ns = namespace(ns);
                if stack.is_empty() {
                    root_ns = ns.clone();
                }
                let mut declarations = stack
                    .last()
                    .map(|(_, attrs, _)| attrs.clone())
                    .unwrap_or_default();
                for attr in element.attributes() {
                    let attr = attr?;
                    let key = String::from_utf8_lossy(attr.key.as_ref()).into_owned();
                    if key == "xmlns" || key.starts_with("xmlns:") {
                        declarations.insert(key, attr.unescape_value()?.into_owned());
                    }
                }
                let local = String::from_utf8_lossy(local.as_ref()).into_owned();
                if ns == root_ns
                    && local == "sortState"
                    && (stack.len() == 1
                        || stack.len() == 2 && stack[1].0 == "autoFilter" && stack[1].2)
                {
                    let head = reader.buffer_position() as usize;
                    let mut text = xml[start..head].to_string();
                    for (key, value) in declarations {
                        text = head_attribute(&text, &key, &value)?;
                    }
                    let range = attribute(element, b"ref")?.and_then(|v| CellRange::parse(&v).ok());
                    if !empty {
                        reader.read_to_end(QName(name.as_ref()))?;
                    }
                    let end = reader.buffer_position() as usize;
                    text.push_str(&xml[head..end]);
                    sorts.push(SavedSort {
                        start,
                        end,
                        direct: stack.len() == 1,
                        range,
                        xml: text,
                    });
                    continue;
                }
                if !empty {
                    let owned = ns == root_ns;
                    stack.push((local, declarations, owned));
                }
            }
            Event::End(_) => {
                stack.pop();
            }
            Event::Eof => break,
            _ => {}
        }
    }
    Ok(sorts)
}
/// Discard saved value-sort instructions for an unsupported sort kind.
/// Keep unrelated auto-filter ranges and foreign-namespace metadata intact.
fn clear_sort_state(
    package: &mut OpcPackage,
    sheet: &Sheet,
    table: Option<&str>,
    range: CellRange,
) -> Result<()> {
    let part = match table {
        Some(name) => sheet
            .tables
            .iter()
            .find(|table| table.name == name)
            .ok_or_else(|| error("table is unavailable"))?
            .part_name
            .as_str(),
        None => sheet.part_name.as_str(),
    };
    let xml = package
        .part_str(part)?
        .ok_or_else(|| WriteError::MissingPart(part.into()))?;
    let splices = saved_sorts(&xml)?
        .into_iter()
        .filter(|sort| sort.direct || sort.range.is_some_and(|r| intersects(r, range)))
        .map(|sort| Splice {
            start: sort.start,
            end: sort.end,
            text: String::new(),
        })
        .collect();
    package.replace(part, apply(&xml, splices).into_bytes());
    Ok(())
}

/// Record standard value-sort keys without serializing unrelated metadata.
fn write_sort_state(
    package: &mut OpcPackage,
    sheet: &Sheet,
    table: Option<&str>,
    range: CellRange,
    state: &SortState,
) -> Result<()> {
    let SortState {
        keys,
        case_sensitive,
    } = state;
    if range.start.row > range.end.row
        || range.start.column > range.end.column
        || keys.is_empty()
        || keys.len() > 64
        || keys
            .iter()
            .any(|(column, _, _)| *column < range.start.column || *column > range.end.column)
    {
        return Err(error("invalid sort state"));
    }
    let table = table
        .map(|name| {
            sheet
                .tables
                .iter()
                .find(|t| t.name == name)
                .ok_or_else(|| error("table is unavailable"))
        })
        .transpose()?;
    let part = table
        .map(|table| table.part_name.as_str())
        .unwrap_or(&sheet.part_name);
    let root_name = if table.is_some() {
        "table"
    } else {
        "worksheet"
    };
    let xml = package
        .part_str(part)?
        .ok_or_else(|| WriteError::MissingPart(part.into()))?;
    let (root, nodes) = children(&xml, root_name)?;
    let saved = saved_sorts(&xml)?;
    let chosen = saved.iter().find(|sort| sort.direct).or_else(|| {
        saved
            .iter()
            .find(|sort| sort.range.is_some_and(|r| intersects(r, range)))
    });
    let prefix = chosen
        .map(|sort| {
            children(&sort.xml, "sortState").map(|(node, _)| namespace_prefix(node.name.as_bytes()))
        })
        .transpose()?
        .unwrap_or_else(|| namespace_prefix(root.name.as_bytes()));
    let mut conditions = String::new();
    for (column, descending, list) in keys {
        let key = CellRange {
            start: CellRef::new(*column, range.start.row),
            end: CellRef::new(*column, range.end.row),
        };
        // A custom list's order, as Excel saves it: its entries, by commas.
        let list = list
            .as_ref()
            .map(|list| format!(" customList=\"{}\"", escape(list)))
            .unwrap_or_default();
        conditions.push_str(&format!(
            "<{prefix}sortCondition ref=\"{}\" descending=\"{}\"{list}/>",
            range_text(key),
            u8::from(*descending)
        ));
    }
    let text = if let Some(old) = chosen {
        let (node, children) = children(&old.xml, "sortState")?;
        let head = head_attribute(
            &head_attribute(
                &head_attribute(&old.xml[node.start..node.head], "ref", &range_text(range))?,
                "caseSensitive",
                &u8::from(*case_sensitive).to_string(),
            )?,
            "columnSort",
            "0",
        )?;
        if node.empty {
            format!(
                "{}>{conditions}</{}>",
                head.trim_end_matches("/>"),
                node.name
            )
        } else {
            let insertion = children
                .iter()
                .find(|child| matches!(child.local.as_str(), "sortCondition" | "extLst"))
                .map(|child| child.start)
                .unwrap_or(node.close);
            let mut changes = vec![
                Splice {
                    start: node.start,
                    end: node.head,
                    text: head,
                },
                Splice {
                    start: insertion,
                    end: insertion,
                    text: conditions,
                },
            ];
            for child in children
                .iter()
                .filter(|child| child.local == "sortCondition")
            {
                changes.push(Splice {
                    start: child.start,
                    end: child.end,
                    text: String::new(),
                });
            }
            apply(&old.xml, changes)
        }
    } else {
        format!(
            "<{prefix}sortState ref=\"{}\" caseSensitive=\"{}\">{conditions}</{prefix}sortState>",
            range_text(range),
            u8::from(*case_sensitive)
        )
    };
    let insertion = chosen.map(|sort| sort.start).unwrap_or_else(|| {
        nodes
            .iter()
            .find(|node| {
                if root_name == "table" {
                    matches!(
                        node.local.as_str(),
                        "tableColumns" | "tableStyleInfo" | "extLst"
                    )
                } else {
                    matches!(
                        node.local.as_str(),
                        "dataConsolidate"
                            | "customSheetViews"
                            | "mergeCells"
                            | "phoneticPr"
                            | "conditionalFormatting"
                            | "dataValidations"
                            | "hyperlinks"
                            | "printOptions"
                            | "pageMargins"
                            | "pageSetup"
                            | "headerFooter"
                            | "rowBreaks"
                            | "colBreaks"
                            | "customProperties"
                            | "cellWatches"
                            | "ignoredErrors"
                            | "smartTags"
                            | "drawing"
                            | "legacyDrawing"
                            | "legacyDrawingHF"
                            | "picture"
                            | "oleObjects"
                            | "controls"
                            | "webPublishItems"
                            | "tableParts"
                            | "extLst"
                    )
                }
            })
            .map(|node| node.start)
            .unwrap_or(root.close)
    });
    let mut splices = vec![Splice {
        start: insertion,
        end: insertion,
        text,
    }];
    for sort in saved
        .iter()
        .filter(|sort| sort.direct || sort.range.is_some_and(|r| intersects(r, range)))
    {
        splices.push(Splice {
            start: sort.start,
            end: sort.end,
            text: String::new(),
        });
    }
    package.replace(part, apply(&xml, splices).into_bytes());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(xml: &str) -> Sheet {
        jade_xlsx_reader::sheet::parse_sheet("Sheet1", "xl/worksheets/sheet1.xml", xml, &[])
            .unwrap()
    }

    fn sheet(grid: &str) -> String {
        format!(
            concat!(
                "<worksheet xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\">",
                "<cols><col min=\"2\" max=\"2\" style=\"4\"/></cols>",
                "<sheetData>{}</sheetData></worksheet>"
            ),
            grid
        )
    }

    fn range(reference: &str) -> CellRange {
        CellRange::parse(reference).unwrap()
    }

    #[test]
    fn cells_put_straight_in_their_places_are_where_patching_puts_them() {
        let xml = sheet(concat!(
            "<row r=\"1\"><c r=\"A1\" t=\"str\"><v>head</v></c><c r=\"B1\"/></row>\n",
            "<row r=\"2\" s=\"7\" customFormat=\"1\"><c r=\"A2\"><v>3</v></c><c r=\"B2\"><f>A2*2</f><v>6</v></c><c r=\"C2\"/></row>",
            "<row r=\"3\"> <c r=\"A3\" t=\"inlineStr\" s=\"2\"><is><t>a &lt; b</t></is></c><c s=\"1\" r=\"B3\"/></row>",
            "<row r=\"4\"><c r=\"A4\"><v>1</v></c><c r=\"B4\" s=\"3\"><f>SUM(A$4:A4)</f><v>1</v></c></row>",
        ));
        let model = read(&xml);
        for (reference, axis, order) in [
            ("A2:B4", Axis::Rows, vec![3, 1, 2]),
            ("A2:B4", Axis::Rows, vec![1, 2, 3]),
            ("A2:B3", Axis::Columns, vec![1, 0]),
        ] {
            let straight = permuted_in_place(&xml, &model, range(reference), axis, &order)
                .unwrap()
                .expect("an ordinary, filled range");
            assert_eq!(
                straight,
                permuted(&xml, &model, range(reference), axis, &order).unwrap()
            );
        }
        // C3 and C4 do not exist: patching decides what the gap becomes.
        assert!(
            permuted_in_place(&xml, &model, range("A2:C4"), Axis::Rows, &[3, 1, 2])
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn formulas_are_moved_as_patching_moves_them() {
        let xml = sheet(concat!(
            "<row r=\"1\"><c r=\"A1\"><f>B1&amp;\"&lt;\"</f><v>1</v></c><c r=\"B1\"><v>1</v></c></row>",
            "<row r=\"2\"><c r=\"A2\"><f ca=\"1\">NOW()</f><v>2</v></c><c r=\"B2\"><v>2</v></c></row>",
            "<row r=\"3\"><c r=\"A3\" s=\"5\"/><c s=\"2\" r=\"B3\"><f>A3*2</f></c></row>",
        ));
        let model = read(&xml);
        for order in [[2, 0, 1], [1, 2, 0], [0, 1, 2]] {
            assert_eq!(
                permuted_in_place(&xml, &model, range("A1:B3"), Axis::Rows, &order)
                    .unwrap()
                    .expect("an ordinary, filled range"),
                permuted(&xml, &model, range("A1:B3"), Axis::Rows, &order).unwrap()
            );
        }
    }

    #[test]
    fn a_grid_that_needs_interpreting_is_not_moved_straight() {
        for grid in [
            "<row r=\"1\" outlineLevel=\"1\"><c r=\"A1\"/></row><row r=\"2\"><c r=\"A2\"/></row>",
            "<row><c r=\"A1\"/></row><row r=\"2\"><c r=\"A2\"/></row>",
            "<row r=\"1\"><c r=\"A1\"/></row><row r=\"2\" xmlns:x=\"urn:x\"><c r=\"A2\"/></row>",
        ] {
            let xml = sheet(grid);
            let moved = permuted_in_place(&xml, &read(&xml), range("A1:A2"), Axis::Rows, &[1, 0]);
            assert!(moved.unwrap().is_none(), "{grid}");
        }
    }
}
