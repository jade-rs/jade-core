//! Device mapping for simple Windows metafiles.

use std::ffi::c_void;
use std::ptr::{null, null_mut};
use wmf_core::parser::{MetafileHeader, RecordSize, RecordType};

type Handle = *mut c_void;

const PLACEABLE_HEADER_BYTES: usize = 22;
const DEFAULT_UNITS_PER_INCH: u16 = 1440;
const STANDARD_UNITS_PER_INCH: u16 = 128;
const MIN_PHYSICAL_PIXELS: i32 = 21;
const REPLAY_PIXELS: i32 = 12_000;
const MAX_REPLAY_BYTES: u32 = 64 * 1024 * 1024;
const MM_ANISOTROPIC: i32 = 8;
const HORZSIZE: i32 = 4;
const VERTSIZE: i32 = 6;
const HORZRES: i32 = 8;
const VERTRES: i32 = 10;

#[repr(C)]
struct MetafilePicture {
    mode: i32,
    width: i32,
    height: i32,
    metafile: Handle,
}

#[repr(C)]
struct Rect {
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
}

#[link(name = "user32")]
extern "system" {
    fn GetDC(window: Handle) -> Handle;
    fn ReleaseDC(window: Handle, dc: Handle) -> i32;
}

#[link(name = "gdi32")]
extern "system" {
    fn GetDeviceCaps(dc: Handle, index: i32) -> i32;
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

struct EnhancedMetafile(Handle);

impl Drop for EnhancedMetafile {
    fn drop(&mut self) {
        // Both GDI constructors used here transfer ownership to the caller.
        unsafe { DeleteEnhMetaFile(self.0) };
    }
}

fn screen_pixels_per_hundredth_mm() -> Option<[f64; 2]> {
    // Match the display reference device used by the GDI conversion below.
    let dc = unsafe { GetDC(null_mut()) };
    if dc.is_null() {
        return None;
    }
    let (pixels, millimeters) = unsafe {
        let pixels = [GetDeviceCaps(dc, HORZRES), GetDeviceCaps(dc, VERTRES)];
        let millimeters = [GetDeviceCaps(dc, HORZSIZE), GetDeviceCaps(dc, VERTSIZE)];
        ReleaseDC(null_mut(), dc);
        (pixels, millimeters)
    };
    if pixels.into_iter().chain(millimeters).any(|n| n <= 0) {
        return None;
    }
    Some(std::array::from_fn(|i| {
        f64::from(pixels[i]) / (100.0 * f64::from(millimeters[i]))
    }))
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

pub(super) fn replay_vector(bytes: &[u8]) -> Option<Vec<u8>> {
    let mut records = bytes;
    let (header, _) = MetafileHeader::parse(&mut records).ok()?;
    let window = vector_window(records)?;
    let density = screen_pixels_per_hundredth_mm()?;
    let logical = window.map(f64::from);
    let physical =
        |units| logical.map(|extent| (2540.0 * extent / f64::from(units)).round() as i32);
    let logical_frame = || std::array::from_fn(|i| (logical[i] / density[i]).round() as i32);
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
            // If either physical axis is too small for the display device,
            // Word retries with the default units and then the logical window.
            let frame = [placeable.inch, DEFAULT_UNITS_PER_INCH]
                .into_iter()
                .map(physical)
                .find(|frame| {
                    (0..2).all(|i| {
                        (f64::from(frame[i]) * density[i]).round() as i32 >= MIN_PHYSICAL_PIXELS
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
    let [width, height] = frame;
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
        (GetEnhMetaFileBits(replay.0, len, bytes.as_mut_ptr()) == len).then_some(bytes)
    }
}

pub(super) fn with_replay_frame(svg: &[u8]) -> Option<String> {
    let (before, rest) = std::str::from_utf8(svg).ok()?.split_once(" viewBox=\"")?;
    let (_, after) = rest.split_once('"')?;
    Some(format!(
        "{before} viewBox=\"0 0 {REPLAY_PIXELS} {REPLAY_PIXELS}\" preserveAspectRatio=\"none\" overflow=\"visible\"{after}"
    ))
}
