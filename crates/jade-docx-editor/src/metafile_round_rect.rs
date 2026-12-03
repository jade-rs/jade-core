//! Represent a standalone EMF rounded rectangle as a paintable path.

use emf_core::parser::RecordType;
use std::borrow::Cow;

const MAX_EXPANDED_BYTES: usize = 64 * 1024 * 1024;

pub(crate) fn expand_emf_round_rects(source: &[u8]) -> Cow<'_, [u8]> {
    expand(source).map_or(Cow::Borrowed(source), Cow::Owned)
}

fn expand(source: &[u8]) -> Option<Vec<u8>> {
    use RecordType::*;
    let read_u32 = |offset| {
        Some(u32::from_le_bytes(
            source.get(offset..offset + 4)?.try_into().ok()?,
        ))
    };
    if read_u32(0)? != EMR_HEADER as u32 || read_u32(40)? != 0x464d4520 {
        return None;
    }
    let mut offset = read_u32(4)? as usize;
    if offset < 88 || offset > source.len() || source.len() > MAX_EXPANDED_BYTES {
        return None;
    }
    let mut output = None;
    let mut added_records = 0u32;
    let mut has_path = false;
    while offset < source.len() {
        let kind = read_u32(offset)?;
        let size = read_u32(offset + 4)? as usize;
        let record = source.get(offset..offset.checked_add(size)?)?;
        if size < 8 {
            return None;
        }
        match kind {
            kind if kind == EMR_BEGINPATH as u32 => has_path = true,
            kind if [
                EMR_ABORTPATH,
                EMR_FILLPATH,
                EMR_STROKEPATH,
                EMR_STROKEANDFILLPATH,
                EMR_SELECTCLIPPATH,
            ]
            .iter()
            .any(|record| kind == *record as u32) =>
            {
                has_path = false;
            }
            _ => {}
        }
        if kind == EMR_ROUNDRECT as u32 && !has_path {
            let payload = record.get(8..32)?;
            let fields = std::array::from_fn(|index| {
                let at = index * 4;
                i32::from_le_bytes(payload[at..at + 4].try_into().unwrap())
            });
            let rounded_path = append_rounded_rectangle(
                output.get_or_insert_with(|| source[..offset].to_vec()),
                fields,
            );
            if rounded_path {
                added_records = added_records.checked_add(14)?;
            } else {
                output.as_mut()?.extend_from_slice(record);
            }
        } else if let Some(output) = &mut output {
            output.extend_from_slice(record);
        }
        if output
            .as_ref()
            .is_some_and(|bytes| bytes.len() > MAX_EXPANDED_BYTES)
        {
            return None;
        }
        offset += size;
    }
    if added_records == 0 {
        return None;
    }
    let mut output = output?;
    let length = u32::try_from(output.len()).ok()?;
    let count = read_u32(52)?.checked_add(added_records)?;
    output
        .get_mut(48..52)?
        .copy_from_slice(&length.to_le_bytes());
    output
        .get_mut(52..56)?
        .copy_from_slice(&count.to_le_bytes());
    Some(output)
}

fn append_rounded_rectangle(
    output: &mut Vec<u8>,
    [left, top, right, bottom, width, height]: [i32; 6],
) -> bool {
    use RecordType::*;
    let bounds = [left, top, right, bottom];
    let [left, top, right, bottom] = bounds.map(f64::from);
    let width = f64::from(width);
    let height = f64::from(height);
    if width <= 0.0 || height <= 0.0 || width > right - left || height > bottom - top {
        return false;
    }
    let rx = width * 0.5;
    let ry = height * 0.5;
    // Cubic approximation of a quarter ellipse.
    let dx = 0.5522847498307936 * rx;
    let dy = 0.5522847498307936 * ry;
    let emit = |output: &mut Vec<u8>, kind: RecordType, words: &[i32]| {
        output.extend_from_slice(&(kind as u32).to_le_bytes());
        output.extend_from_slice(&(8 + 4 * words.len() as u32).to_le_bytes());
        for word in words {
            output.extend_from_slice(&word.to_le_bytes());
        }
    };
    let point = |output: &mut Vec<u8>, kind, x: f64, y: f64| {
        emit(output, kind, &[x.round() as i32, y.round() as i32]);
    };
    let curve = |output: &mut Vec<u8>, points: [f64; 6]| {
        let [x1, y1, x2, y2, x3, y3] = points.map(|value| value.round() as i32);
        let [l, t, r, b] = bounds;
        emit(
            output,
            EMR_POLYBEZIERTO,
            &[l, t, r, b, 3, x1, y1, x2, y2, x3, y3],
        );
    };
    emit(output, EMR_SAVEDC, &[]);
    emit(output, EMR_BEGINPATH, &[]);
    point(output, EMR_MOVETOEX, left + rx, top);
    point(output, EMR_LINETO, right - rx, top);
    curve(
        output,
        [right - rx + dx, top, right, top + ry - dy, right, top + ry],
    );
    point(output, EMR_LINETO, right, bottom - ry);
    curve(
        output,
        [
            right,
            bottom - ry + dy,
            right - rx + dx,
            bottom,
            right - rx,
            bottom,
        ],
    );
    point(output, EMR_LINETO, left + rx, bottom);
    curve(
        output,
        [
            left + rx - dx,
            bottom,
            left,
            bottom - ry + dy,
            left,
            bottom - ry,
        ],
    );
    point(output, EMR_LINETO, left, top + ry);
    curve(
        output,
        [left, top + ry - dy, left + rx - dx, top, left + rx, top],
    );
    emit(output, EMR_CLOSEFIGURE, &[]);
    emit(output, EMR_ENDPATH, &[]);
    emit(output, EMR_STROKEANDFILLPATH, &bounds);
    emit(output, EMR_RESTOREDC, &[-1]);
    true
}
