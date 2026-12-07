use crate::{
    constants::{LAST_COLUMN, LAST_ROW},
    expressions::types::CellReferenceIndex,
};

#[derive(Clone, Copy)]
enum Endpoint {
    Cell(i32, i32),
    Row(i32),
    Column(i32),
}

fn coordinate(text: &str, current: i32, limit: i32) -> Option<i32> {
    if text.is_empty() {
        return Some(current);
    }
    if let Some(offset) = text
        .strip_prefix('[')
        .and_then(|text| text.strip_suffix(']'))
    {
        let delta = if matches!(offset, "" | "+" | "-") {
            0
        } else {
            offset.parse::<i32>().ok()?
        };
        // An in-bounds relative offset may cross the edge of the current sheet.
        return (1 - limit..limit)
            .contains(&delta)
            .then(|| (current - 1 + delta).rem_euclid(limit) + 1);
    }
    if !text.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    let absolute = text.parse::<i32>().ok()?;
    (1..=limit).contains(&absolute).then_some(absolute)
}

fn endpoint(text: &str, current: CellReferenceIndex) -> Option<Endpoint> {
    if let Some(row) = text.strip_prefix(['R', 'r']) {
        if let Some((row, column)) = row.split_once(['C', 'c']) {
            Some(Endpoint::Cell(
                coordinate(row, current.row, LAST_ROW)?,
                coordinate(column, current.column, LAST_COLUMN)?,
            ))
        } else {
            Some(Endpoint::Row(coordinate(row, current.row, LAST_ROW)?))
        }
    } else {
        let column = text.strip_prefix(['C', 'c'])?;
        Some(Endpoint::Column(coordinate(
            column,
            current.column,
            LAST_COLUMN,
        )?))
    }
}

pub(super) fn r1c1_range(
    text: &str,
    current: CellReferenceIndex,
    find_sheet: impl FnOnce(&str) -> Option<u32>,
) -> Option<(CellReferenceIndex, CellReferenceIndex)> {
    let text = text.trim_end();
    let (sheet, text) = if let Some((qualifier, local)) = text.rsplit_once('!') {
        let sheet = if let Some(quoted) = qualifier.strip_prefix('\'') {
            let quoted = quoted.strip_suffix('\'')?;
            if quoted.split("''").any(|part| part.contains('\'')) {
                return None;
            }
            find_sheet(&quoted.replace("''", "'"))?
        } else {
            if qualifier.is_empty()
                || qualifier.contains(['\'', '[', ']', ':', '!'])
                || qualifier.chars().any(char::is_whitespace)
            {
                return None;
            }
            find_sheet(qualifier)?
        };
        (sheet, local.trim_start_matches(' '))
    } else {
        (current.sheet, text)
    };
    let (start, end) = text.split_once(':').unwrap_or((text, text));
    let (r1, c1, r2, c2) = if let Some((middle, end)) = end.split_once(':') {
        match (
            endpoint(start, current)?,
            endpoint(middle, current)?,
            endpoint(end, current)?,
        ) {
            (Endpoint::Row(r1), Endpoint::Cell(r2, c1), Endpoint::Column(c2)) => (r1, c1, r2, c2),
            _ => return None,
        }
    } else {
        match (endpoint(start, current)?, endpoint(end, current)?) {
            (Endpoint::Cell(r1, c1), Endpoint::Cell(r2, c2)) => (r1, c1, r2, c2),
            (Endpoint::Row(r1), Endpoint::Row(r2)) => (r1, 1, r2, LAST_COLUMN),
            (Endpoint::Column(c1), Endpoint::Column(c2)) => (1, c1, LAST_ROW, c2),
            (Endpoint::Row(r1), Endpoint::Cell(r2, column)) => (r1, column, r2, column),
            (Endpoint::Cell(row, c1), Endpoint::Column(c2)) => (row, c1, row, c2),
            _ => return None,
        }
    };
    Some((
        CellReferenceIndex {
            sheet,
            row: r1.min(r2),
            column: c1.min(c2),
        },
        CellReferenceIndex {
            sheet,
            row: r1.max(r2),
            column: c1.max(c2),
        },
    ))
}
