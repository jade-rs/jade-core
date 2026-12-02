//! Device mapping for simple Windows metafiles.

#[cfg(windows)]
use std::ffi::c_void;
#[cfg(windows)]
use std::ptr::{null, null_mut};
use wmf_core::parser::{MetafileHeader, RecordSize, RecordType};

#[cfg(windows)]
type Handle = *mut c_void;

const PLACEABLE_HEADER_BYTES: usize = 22;
const DEFAULT_UNITS_PER_INCH: u16 = 1440;
const STANDARD_UNITS_PER_INCH: u16 = 128;
const MIN_PHYSICAL_PIXELS: i32 = 21;
const REPLAY_PIXELS: i32 = 12_000;
/// GDI rounds the converted viewport to whole pixels of the display it runs
/// on. A frame this large makes that rounding negligible, so Word's rounding
/// on its own reference device can be applied instead.
#[cfg(windows)]
const GDI_FRAME: i32 = 1_000_000;
#[cfg(windows)]
const MAX_REPLAY_BYTES: u32 = 64 * 1024 * 1024;
const MM_ANISOTROPIC: i32 = 8;
/// Word converts metafiles against a 1470 x 923 pixel, 290 x 188 mm reference
/// device. The Windows captures record it in every converted picture, and it
/// does not change with the host display.
const REFERENCE_PIXELS: [f64; 2] = [1470.0, 923.0];
const REFERENCE_MILLIMETERS: [f64; 2] = [290.0, 188.0];

#[cfg(windows)]
#[repr(C)]
struct MetafilePicture {
    mode: i32,
    width: i32,
    height: i32,
    metafile: Handle,
}

#[cfg(windows)]
#[repr(C)]
struct Rect {
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
}

#[cfg(windows)]
#[link(name = "gdi32")]
extern "system" {
    fn SetWinMetaFileBits(
        len: u32,
        bytes: *const u8,
        dc: Handle,
        picture: *const MetafilePicture,
    ) -> Handle;
    fn CreateEnhMetaFileW(
        dc: Handle,
        filename: *const u16,
        frame: *const Rect,
        description: *const u16,
    ) -> Handle;
    fn PlayEnhMetaFile(dc: Handle, metafile: Handle, bounds: *const Rect) -> i32;
    fn CloseEnhMetaFile(dc: Handle) -> Handle;
    fn DeleteEnhMetaFile(metafile: Handle) -> i32;
    fn GetEnhMetaFileBits(metafile: Handle, len: u32, bytes: *mut u8) -> u32;
}

#[cfg(windows)]
struct EnhancedMetafile(Handle);

#[cfg(windows)]
impl Drop for EnhancedMetafile {
    fn drop(&mut self) {
        // Both GDI constructors used here transfer ownership to the caller.
        unsafe { DeleteEnhMetaFile(self.0) };
    }
}

fn reference_pixels_per_hundredth_mm() -> [f64; 2] {
    std::array::from_fn(|i| REFERENCE_PIXELS[i] / (100.0 * REFERENCE_MILLIMETERS[i]))
}

/// Reads an explicit, positive window from an anisotropic vector metafile.
fn vector_window(mut records: &[u8]) -> Option<[i16; 2]> {
    use RecordType::*;

    let mut anisotropic = false;
    let mut window = None;
    while !records.is_empty() {
        let mut payload = records;
        let size = RecordSize::parse(&mut payload).ok()?;
        let (record, rest) = records.split_at_checked(size.byte_count())?;
        records = rest;
        let kind = u16::from_le_bytes(record.get(4..6)?.try_into().ok()?);
        let argument = |at| Some(i16::from_le_bytes(record.get(at..at + 2)?.try_into().ok()?));
        match RecordType::from_repr(kind)? {
            META_SETMAPMODE if argument(6)? == MM_ANISOTROPIC as i16 => anisotropic = true,
            META_SETWINDOWORG if argument(6)? == 0 && argument(8)? == 0 => {}
            META_SETWINDOWEXT => {
                let size = [argument(8)?, argument(6)?];
                if size.into_iter().any(|extent| extent <= 0)
                    || window.is_some_and(|previous| previous != size)
                {
                    return None;
                }
                window = Some(size);
            }
            META_CREATEPENINDIRECT
            | META_CREATEBRUSHINDIRECT
            | META_SELECTOBJECT
            | META_DELETEOBJECT
            | META_RECTANGLE
            | META_ROUNDRECT
            | META_ELLIPSE
            | META_POLYGON => {}
            META_EOF if records.is_empty() && anisotropic => return window,
            _ => return None,
        }
    }
    None
}

/// A vector WMF and the picture frame Word gives it.
struct VectorPicture<'a> {
    /// The records after any placeable header.
    wmf: &'a [u8],
    /// The unrounded frame in hundredths of a millimeter.
    frame: [f64; 2],
}

impl VectorPicture<'_> {
    /// The viewBox that maps a replay at `REPLAY_PIXELS` onto the image.
    ///
    /// The metafile frame excludes the last reference pixel and is stored in
    /// whole hundredths of a millimeter. Playback maps the frame and that
    /// pixel onto the image, while the converted drawing fills a viewport
    /// rounded to whole reference pixels.
    fn view_box(&self) -> Option<[f64; 2]> {
        let density = reference_pixels_per_hundredth_mm();
        let mut view_box = [0.0; 2];
        for (i, size) in view_box.iter_mut().enumerate() {
            let last = (self.frame[i] - 1.0 / density[i]).round();
            let frame = last * density[i] + 1.0;
            let viewport = frame.round();
            if viewport < 1.0 {
                return None;
            }
            *size = f64::from(REPLAY_PIXELS) * frame / viewport;
        }
        Some(view_box)
    }
}

fn vector_picture(bytes: &[u8]) -> Option<VectorPicture<'_>> {
    let mut records = bytes;
    let (header, _) = MetafileHeader::parse(&mut records).ok()?;
    let window = vector_window(records)?;
    let density = reference_pixels_per_hundredth_mm();
    let logical = window.map(f64::from);
    let physical = |units| logical.map(|extent| 2540.0 * extent / f64::from(units));
    let logical_frame = || std::array::from_fn(|i| logical[i] / density[i]);
    let (wmf, frame) = match header {
        MetafileHeader::StartsWithPlaceable(placeable, _) => {
            let bounds = placeable.bounding_box;
            if bounds.left != 0
                || bounds.top != 0
                || window != [bounds.right, bounds.bottom]
                || placeable.inch == 0
            {
                return None;
            }
            // If either physical axis is too small for the reference device,
            // Word retries with the default units and then the logical window.
            let frame = [placeable.inch, DEFAULT_UNITS_PER_INCH]
                .into_iter()
                .map(physical)
                .find(|frame| {
                    (0..2).all(|i| {
                        (frame[i].round() * density[i]).round() as i32 >= MIN_PHYSICAL_PIXELS
                    })
                })
                .unwrap_or_else(logical_frame);
            (bytes.get(PLACEABLE_HEADER_BYTES..)?, frame)
        }
        MetafileHeader::StartsWithHeader(_) => {
            // With no placeable header, Word uses the original window for
            // small images and a 128-unit inch for the physical frame.
            let frame = if window
                .into_iter()
                .all(|extent| i32::from(extent) >= MIN_PHYSICAL_PIXELS)
            {
                physical(STANDARD_UNITS_PER_INCH)
            } else {
                logical_frame()
            };
            (bytes, frame)
        }
    };
    Some(VectorPicture { wmf, frame })
}

/// Replays a vector WMF through GDI. Returns the replay and its viewBox.
#[cfg(windows)]
pub(super) fn replay_vector(bytes: &[u8]) -> Option<(Vec<u8>, [f64; 2])> {
    let picture = vector_picture(bytes)?;
    let view_box = picture.view_box()?;
    let wmf = picture.wmf;
    let scale = (f64::from(GDI_FRAME) / picture.frame[0].max(picture.frame[1]))
        .floor()
        .max(1.0);
    let [width, height] = picture.frame.map(|extent| (extent * scale).round() as i32);
    let picture = MetafilePicture {
        mode: MM_ANISOTROPIC,
        width,
        height,
        metafile: null_mut(),
    };
    let wmf_len = u32::try_from(wmf.len()).ok()?;
    // The source and ABI structures remain live throughout these synchronous
    // calls. Every acquired handle is released, including after a failed play.
    unsafe {
        let original = SetWinMetaFileBits(wmf_len, wmf.as_ptr(), null_mut(), &picture);
        if original.is_null() {
            return None;
        }
        let original = EnhancedMetafile(original);
        // Conversion to SVG uses integer device coordinates. Replay at a larger
        // extent to keep the fractional coordinates of the original frame.
        let frame = Rect {
            left: 0,
            top: 0,
            right: REPLAY_PIXELS * 10,
            bottom: REPLAY_PIXELS * 10,
        };
        let target = CreateEnhMetaFileW(null_mut(), null(), &frame, null());
        if target.is_null() {
            return None;
        }
        let bounds = Rect {
            left: 0,
            top: 0,
            right: REPLAY_PIXELS,
            bottom: REPLAY_PIXELS,
        };
        let played = PlayEnhMetaFile(target, original.0, &bounds) != 0;
        let replay = CloseEnhMetaFile(target);
        if replay.is_null() {
            return None;
        }
        let replay = EnhancedMetafile(replay);
        if !played {
            return None;
        }
        let len = GetEnhMetaFileBits(replay.0, 0, null_mut());
        if len == 0 || len > MAX_REPLAY_BYTES {
            return None;
        }
        let mut bytes = vec![0; len as usize];
        (GetEnhMetaFileBits(replay.0, len, bytes.as_mut_ptr()) == len).then_some((bytes, view_box))
    }
}

#[cfg(windows)]
pub(super) fn with_replay_frame(svg: &[u8], [width, height]: [f64; 2]) -> Option<String> {
    let (before, rest) = std::str::from_utf8(svg).ok()?.split_once(" viewBox=\"")?;
    let (_, after) = rest.split_once('"')?;
    Some(format!(
        "{before} viewBox=\"0 0 {width} {height}\" preserveAspectRatio=\"none\" overflow=\"visible\"{after}"
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(kind: u16, fields: &[u16]) -> Vec<u8> {
        let words = u32::try_from(3 + fields.len()).unwrap();
        let mut record = words.to_le_bytes().to_vec();
        record.extend(kind.to_le_bytes());
        record.extend(fields.iter().flat_map(|field| field.to_le_bytes()));
        record
    }

    /// A headerless WMF with an anisotropic window and one rectangle.
    fn headerless(width: u16, height: u16) -> Vec<u8> {
        let records = [
            record(0x103, &[MM_ANISOTROPIC as u16]),
            record(0x20b, &[0, 0]),
            record(0x20c, &[height, width]),
            record(0x41b, &[height / 2, width / 2, 1, 1]),
            record(0, &[]),
        ];
        let words: usize = 9 + records.iter().map(|record| record.len() / 2).sum::<usize>();
        let largest = records.iter().map(|record| record.len() / 2).max().unwrap();
        let mut wmf = Vec::new();
        for field in [1u16, 9, 0x300] {
            wmf.extend(field.to_le_bytes());
        }
        wmf.extend(u32::try_from(words).unwrap().to_le_bytes());
        wmf.extend(0u16.to_le_bytes());
        wmf.extend(u32::try_from(largest).unwrap().to_le_bytes());
        wmf.extend(0u16.to_le_bytes());
        wmf.extend(records.concat());
        wmf
    }

    /// Points per logical unit on each axis of an image with `extent`.
    fn scale(window: [u16; 2], extent: [f64; 2]) -> [f64; 2] {
        let wmf = headerless(window[0], window[1]);
        let picture = vector_picture(&wmf).unwrap();
        // Without a placeable header GDI replays every byte.
        assert_eq!(picture.wmf, wmf.as_slice());
        let view_box = picture.view_box().unwrap();
        std::array::from_fn(|i| {
            f64::from(REPLAY_PIXELS) / view_box[i] * extent[i] / f64::from(window[i])
        })
    }

    fn assert_spans(scale: [f64; 2], spans: &[(usize, f64, f64)]) {
        for &(axis, units, word) in spans {
            let jade = units * scale[axis];
            assert!(
                (jade - word).abs() < 0.05,
                "axis {axis}: Word {word}, JADE {jade}"
            );
        }
    }

    // Spans between the printed edges of the filled shapes in Windows Word
    // 16.0.19127.20936 (tests/word-oracle/windows/metafile-shapes). The
    // reference device rounds a 60-unit window to 58 pixels of 58.47.
    #[test]
    fn wide_headerless_window_rounds_to_reference_pixels() {
        let scale = scale([200, 60], [90.0, 126.0]);
        assert_spans(
            scale,
            &[
                (0, 123.0, 149.3447 - 94.0426),
                (0, 70.0, 125.5155 - 94.0426),
                (1, 23.0, 163.8561 - 115.9223),
                (1, 27.0, 172.1934 - 115.9223),
            ],
        );
    }

    #[test]
    fn large_headerless_window_keeps_word_scale() {
        let scale = scale([720, 1440], [150.0, 70.0]);
        assert_spans(
            scale,
            &[
                (0, 445.0, 192.7215 - 100.0449),
                (0, 252.0, 152.5267 - 100.0449),
                (1, 560.0, 137.294 - 110.0707),
                (1, 648.0, 141.5714 - 110.0707),
            ],
        );
    }

    #[test]
    fn small_headerless_window_keeps_word_scale() {
        let scale = scale([12, 19], [120.0, 72.0]);
        assert_spans(
            scale,
            &[
                (0, 7.0, 165.052 - 95.0502),
                (0, 4.0, 135.051 - 95.0502),
                (1, 6.0, 133.3229 - 110.6076),
                (1, 8.0, 140.8946 - 110.6076),
            ],
        );
    }
}
