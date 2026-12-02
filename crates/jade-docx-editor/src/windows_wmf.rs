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
#[cfg(windows)]
const MAX_REPLAY_BYTES: u32 = 64 * 1024 * 1024;
const MM_ANISOTROPIC: i32 = 8;
#[cfg(windows)]
const HORZSIZE: i32 = 4;
#[cfg(windows)]
const VERTSIZE: i32 = 6;
#[cfg(windows)]
const HORZRES: i32 = 8;
#[cfg(windows)]
const VERTRES: i32 = 10;
/// The display of the machine that captured the Windows Word oracle.
///
/// Word converts a WMF against the host display, so its output depends on
/// that display. The metafile-shapes, wmf-placeable-frame and
/// emf-picture-frame captures (Word 16.0.19127.20936 on Windows 10.0.26200)
/// record 1470 x 923 pixels over 290 x 188 mm in all 168 nested EMF headers.
/// JADE pins this device instead of reading the host display, so its output
/// is deterministic and matches the oracle on any runner.
/// scripts/word-oracle/generate_windows_emf_frame_cases.py writes the same
/// device into its EMF fixtures.
const CAPTURE_DISPLAY_PIXELS: [f64; 2] = [1470.0, 923.0];
const CAPTURE_DISPLAY_MILLIMETERS: [f64; 2] = [290.0, 188.0];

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
#[link(name = "user32")]
extern "system" {
    fn GetDC(window: Handle) -> Handle;
    fn ReleaseDC(window: Handle, dc: Handle) -> i32;
}

#[cfg(windows)]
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

#[cfg(windows)]
struct EnhancedMetafile(Handle);

#[cfg(windows)]
impl Drop for EnhancedMetafile {
    fn drop(&mut self) {
        // Both GDI constructors used here transfer ownership to the caller.
        unsafe { DeleteEnhMetaFile(self.0) };
    }
}

/// The display GDI converts metafiles against on this host.
#[cfg(windows)]
fn host_pixels_per_hundredth_mm() -> Option<[f64; 2]> {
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

fn capture_pixels_per_hundredth_mm() -> [f64; 2] {
    std::array::from_fn(|i| CAPTURE_DISPLAY_PIXELS[i] / (100.0 * CAPTURE_DISPLAY_MILLIMETERS[i]))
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
    /// The logical window.
    window: [u16; 2],
    /// The unrounded frame in hundredths of a millimeter.
    frame: [f64; 2],
}

/// One axis of a converted metafile on the capture display.
struct DisplayAxis {
    /// The frame's last coordinate in whole hundredths of a millimeter. The
    /// frame excludes the last display pixel.
    last: f64,
    /// Display pixels per hundredth of a millimeter.
    density: f64,
}

impl DisplayAxis {
    /// The frame with its last pixel, which playback maps onto the image.
    fn pixels(&self) -> f64 {
        self.last * self.density + 1.0
    }

    /// The whole display pixels the converted drawing fills.
    fn viewport(&self) -> f64 {
        self.pixels().round()
    }
}

impl VectorPicture<'_> {
    fn display_axes(&self) -> [DisplayAxis; 2] {
        let density = capture_pixels_per_hundredth_mm();
        std::array::from_fn(|i| DisplayAxis {
            last: (self.frame[i] - 1.0 / density[i]).round(),
            density: density[i],
        })
    }

    /// The viewBox that maps the replay onto the image. `window` is where
    /// the replay puts the far corner of the logical window.
    fn view_box(&self, window: [f64; 2]) -> Option<[f64; 2]> {
        let [x, y] = self.display_axes();
        let size = |axis: DisplayAxis, window: f64| {
            let viewport = axis.viewport();
            (viewport >= 1.0).then(|| window * axis.pixels() / viewport)
        };
        Some([size(x, window[0])?, size(y, window[1])?])
    }

    /// The frame at which the host display converts the drawing into the
    /// capture display's whole-pixel viewport. GDI's pixel rounding, such as
    /// the right and bottom edges it leaves out of filled shapes, then
    /// matches Word's.
    fn host_frame(&self, host: [f64; 2]) -> [i32; 2] {
        let axes = self.display_axes();
        std::array::from_fn(|i| (axes[i].viewport() / host[i]).round() as i32)
    }
}

fn vector_picture(bytes: &[u8]) -> Option<VectorPicture<'_>> {
    let mut records = bytes;
    let (header, _) = MetafileHeader::parse(&mut records).ok()?;
    let window = vector_window(records)?;
    let density = capture_pixels_per_hundredth_mm();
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
            // If either physical axis is too small for the display,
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
    let window = window.map(|extent| extent as u16);
    Some(VectorPicture { wmf, window, frame })
}

/// Replays a vector WMF through GDI. Returns the replay and its viewBox.
#[cfg(windows)]
pub(super) fn replay_vector(bytes: &[u8]) -> Option<(Vec<u8>, [f64; 2])> {
    let picture = vector_picture(bytes)?;
    let frame = picture.host_frame(host_pixels_per_hundredth_mm()?);
    if frame.into_iter().any(|extent| extent <= 0) {
        return None;
    }
    let drawing = replay(picture.wmf, frame)?;
    // Playback maps the host display's frame onto the replay box. A polygon,
    // which keeps its edges, measures where the window ends up.
    let [width, height] = picture.window;
    let corners = [0, 0, width, 0, width, height, 0, height];
    let polygon = metafile(
        picture.window,
        None,
        &[
            record(0x2fa, &[5, 1, 0, 0, 0]), // Null pen.
            record(0x12d, &[0]),
            record(0x324, &[&[4][..], &corners].concat()),
        ],
    );
    let [left, top, right, bottom] = replay_bounds(&replay(&polygon[..], frame)?)?;
    if left != 0 || top != 0 {
        return None;
    }
    let view_box = picture.view_box([f64::from(right), f64::from(bottom)])?;
    Some((drawing, view_box))
}

/// The bounds in EMR_HEADER, after its type and size.
#[cfg(windows)]
fn replay_bounds(emf: &[u8]) -> Option<[i32; 4]> {
    let bounds = emf.get(8..24)?;
    Some(std::array::from_fn(|i| {
        i32::from_le_bytes(bounds[4 * i..4 * i + 4].try_into().unwrap())
    }))
}

#[cfg(windows)]
fn replay(wmf: &[u8], [width, height]: [i32; 2]) -> Option<Vec<u8>> {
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

fn record(kind: u16, fields: &[u16]) -> Vec<u8> {
    let words = 3 + fields.len() as u32;
    let mut record = words.to_le_bytes().to_vec();
    record.extend(kind.to_le_bytes());
    record.extend(fields.iter().flat_map(|field| field.to_le_bytes()));
    record
}

/// A WMF with an anisotropic `window`. `units` adds a placeable header.
fn metafile(window: [u16; 2], units: Option<u16>, shapes: &[Vec<u8>]) -> Vec<u8> {
    let [width, height] = window;
    let mut records = vec![
        record(0x103, &[MM_ANISOTROPIC as u16]),
        record(0x20b, &[0, 0]),
        record(0x20c, &[height, width]),
    ];
    records.extend_from_slice(shapes);
    records.push(record(0, &[]));
    let words: usize = 9 + records.iter().map(|record| record.len() / 2).sum::<usize>();
    let largest = records
        .iter()
        .map(|record| record.len() / 2)
        .max()
        .unwrap_or(0);
    let mut wmf = Vec::new();
    if let Some(units) = units {
        let header = [0xcdd7, 0x9ac6, 0, 0, 0, width, height, units, 0, 0];
        let checksum = header.iter().fold(0, |sum, word| sum ^ word);
        wmf.extend(
            header
                .iter()
                .chain([&checksum])
                .flat_map(|w| w.to_le_bytes()),
        );
    }
    for field in [1u16, 9, 0x300] {
        wmf.extend(field.to_le_bytes());
    }
    wmf.extend(u32::try_from(words).unwrap_or(u32::MAX).to_le_bytes());
    wmf.extend(0u16.to_le_bytes());
    wmf.extend(u32::try_from(largest).unwrap_or(u32::MAX).to_le_bytes());
    wmf.extend(0u16.to_le_bytes());
    wmf.extend(records.concat());
    wmf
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

    /// A picture printed by Windows Word 16.0.19127.20936 from
    /// scripts/word-oracle/generate_windows_metafile_shape_cases.py or
    /// generate_windows_wmf_frame_cases.py.
    struct Capture {
        name: &'static str,
        window: [u16; 2],
        /// Placeable units per inch, if any.
        units: Option<u16>,
        /// The image extent in points.
        extent: [f64; 2],
        /// The frame's last coordinate and the viewport of the nested EMF
        /// that Word wrote into the printed page.
        last: [f64; 2],
        viewport: [f64; 2],
        /// The printed left and top of the first rectangle, then its right
        /// and bottom.
        first: [f64; 4],
        /// The printed left and top of the second rectangle.
        second: [f64; 2],
    }

    impl Capture {
        /// The generators draw rectangles at 10-72% x 14-53% and at
        /// 45-90% x 59-84% of the window, rounding to whole units.
        fn at(&self, percent: f64, axis: usize) -> f64 {
            (percent * f64::from(self.window[axis]) / 100.0).round()
        }

        fn first(&self) -> [f64; 4] {
            [
                self.at(10.0, 0),
                self.at(14.0, 1),
                self.at(72.0, 0),
                self.at(53.0, 1),
            ]
        }

        fn wmf(&self, shapes: &[Vec<u8>]) -> Vec<u8> {
            metafile(self.window, self.units, shapes)
        }
    }

    // tests/word-oracle/windows/metafile-shapes and wmf-placeable-frame.
    const CAPTURES: [Capture; 10] = [
        // A 60-unit window at 128 units per inch is 58.47 display pixels,
        // which the conversion rounds to 58, and the image stretches 2.1x.
        Capture {
            name: "headerless wide",
            window: [200, 60],
            units: None,
            extent: [90.0, 126.0],
            last: [3949.0, 1170.0],
            viewport: [201.0, 58.0],
            first: [94.0426, 115.9223, 149.3447, 163.8561],
            second: [125.5155, 172.1934],
        },
        Capture {
            name: "headerless large",
            window: [720, 1440],
            units: None,
            extent: [150.0, 70.0],
            last: [14268.0, 28555.0],
            viewport: [724.0, 1403.0],
            first: [100.0449, 110.0707, 192.7215, 137.294],
            second: [152.5267, 141.5714],
        },
        // Windows under 21 units keep their logical size.
        Capture {
            name: "headerless small",
            window: [12, 19],
            units: None,
            extent: [120.0, 72.0],
            last: [217.0, 367.0],
            viewport: [12.0, 19.0],
            first: [95.0502, 110.6076, 165.052, 133.3229],
            second: [135.051, 140.8946],
        },
        Capture {
            name: "placeable wide physical",
            window: [1440, 720],
            units: Some(96),
            extent: [90.0, 126.0],
            last: [38080.0, 19030.0],
            viewport: [1931.0, 935.0],
            first: [94.0491, 116.918, 149.792, 165.9034],
            second: [125.5451, 173.6016],
        },
        Capture {
            name: "placeable tall physical",
            window: [720, 1440],
            units: Some(96),
            extent: [150.0, 70.0],
            last: [19030.0, 38080.0],
            viewport: [966.0, 1871.0],
            first: [100.0553, 110.0715, 192.7959, 137.2999],
            second: [152.5731, 141.5787],
        },
        Capture {
            name: "placeable square physical",
            window: [1080, 1080],
            units: Some(96),
            extent: [144.0, 72.0],
            last: [28555.0, 28555.0],
            viewport: [1448.0, 1403.0],
            first: [99.4456, 109.3173, 188.6189, 137.3184],
            second: [149.8294, 141.719],
        },
        // Too few display pixels at 60000 units per inch: Word retries at
        // 1440.
        Capture {
            name: "placeable wide default units",
            window: [7200, 3600],
            units: Some(60000),
            extent: [45.0, 63.0],
            last: [12680.0, 6330.0],
            viewport: [644.0, 312.0],
            first: [89.5518, 112.5759, 117.3934, 136.9712],
            second: [105.3082, 140.9466],
        },
        Capture {
            name: "placeable tall default units",
            window: [3600, 7200],
            units: Some(60000),
            extent: [75.0, 35.0],
            last: [6330.0, 12680.0],
            viewport: [322.0, 624.0],
            first: [92.5534, 104.6534, 138.8461, 118.2604],
            second: [118.8151, 120.4154],
        },
        Capture {
            name: "placeable square default units",
            window: [5400, 5400],
            units: Some(60000),
            extent: [72.0, 36.0],
            last: [9505.0, 9505.0],
            viewport: [483.0, 468.0],
            first: [92.2529, 104.2938, 136.7641, 118.2704],
            second: [117.4628, 120.5058],
        },
        // Still too few pixels at 1440 units per inch: Word uses the window.
        Capture {
            name: "placeable logical window",
            window: [144, 72],
            units: Some(60000),
            extent: [120.0, 72.0],
            last: [2821.0, 1446.0],
            viewport: [144.0, 72.0],
            first: [96.7173, 109.2502, 170.8871, 136.2531],
            second: [139.2193, 141.2542],
        },
    ];

    fn assert_close(capture: &Capture, what: &str, jade: f64, word: f64, tolerance: f64) {
        assert!(
            (jade - word).abs() < tolerance,
            "{} {what}: Word {word}, JADE {jade}",
            capture.name
        );
    }

    #[test]
    fn frames_match_word_on_the_capture_display() {
        for capture in &CAPTURES {
            let wmf = capture.wmf(&[]);
            let picture = vector_picture(&wmf).unwrap();
            let header = if capture.units.is_some() {
                PLACEABLE_HEADER_BYTES
            } else {
                0
            };
            assert_eq!(picture.wmf, &wmf[header..], "{}", capture.name);
            assert_eq!(picture.window, capture.window, "{}", capture.name);
            let axes = picture.display_axes();
            for (i, axis) in axes.iter().enumerate() {
                assert_eq!(axis.last, capture.last[i], "{} frame", capture.name);
                assert_eq!(
                    axis.viewport(),
                    capture.viewport[i],
                    "{} viewport",
                    capture.name
                );
            }
            // Map a replay that puts the window at the full replay box.
            let replay = f64::from(REPLAY_PIXELS);
            let view_box = picture.view_box([replay; 2]).unwrap();
            let points_per_unit: [f64; 2] = std::array::from_fn(|i| {
                replay / view_box[i] * capture.extent[i] / f64::from(capture.window[i])
            });
            // Units in one display pixel of the converted drawing.
            let pixel: [f64; 2] =
                std::array::from_fn(|i| f64::from(capture.window[i]) / axes[i].viewport());
            let first = capture.first();
            let second = [capture.at(45.0, 0), capture.at(59.0, 1)];
            for axis in 0..2 {
                // Right minus left, less one display pixel: GDI leaves the
                // right and bottom edges out of a filled rectangle. The 600
                // DPI printer snaps those edges, so the spans match to within
                // one printer pixel (0.12pt).
                assert_close(
                    capture,
                    &format!("size on axis {axis}"),
                    (first[axis + 2] - pixel[axis] - first[axis]) * points_per_unit[axis],
                    capture.first[axis + 2] - capture.first[axis],
                    0.12,
                );
                // Left-to-left and top-to-top spans have no exclusive edge.
                assert_close(
                    capture,
                    &format!("offset on axis {axis}"),
                    (second[axis] - first[axis]) * points_per_unit[axis],
                    capture.second[axis] - capture.first[axis],
                    0.01,
                );
            }
        }
    }

    // GDI rounds the viewport against the host display, so the frame it is
    // given must land on the capture display's viewport on any display.
    #[test]
    fn host_frames_reproduce_the_capture_viewport() {
        let displays = [
            ([1024.0, 768.0], [271.0, 203.0]),
            ([1920.0, 1080.0], [508.0, 286.0]),
            ([3840.0, 2160.0], [600.0, 340.0]),
            ([1470.0, 923.0], [290.0, 188.0]),
        ];
        for (pixels, millimeters) in displays {
            let host: [f64; 2] = std::array::from_fn(|i| pixels[i] / (100.0 * millimeters[i]));
            for capture in &CAPTURES {
                let wmf = capture.wmf(&[]);
                let frame = vector_picture(&wmf).unwrap().host_frame(host);
                for i in 0..2 {
                    assert_eq!(
                        (f64::from(frame[i]) * host[i]).round(),
                        capture.viewport[i],
                        "{} on {pixels:?}",
                        capture.name
                    );
                }
            }
        }
    }

    // The whole native path: GDI conversion on this host plus the returned
    // viewBox reproduce Word's printed rectangle sizes. Run on Windows.
    #[cfg(windows)]
    #[test]
    fn replay_matches_word_rectangle_sizes() {
        for capture in &CAPTURES {
            let [left, top, right, bottom] = capture.first().map(|n| n as u16);
            let wmf = capture.wmf(&[
                record(0x2fa, &[5, 1, 0, 0, 0]), // Null pen.
                record(0x12d, &[0]),
                record(0x41b, &[bottom, right, top, left]),
            ]);
            let (replay, view_box) = replay_vector(&wmf).unwrap();
            let bounds = replay_bounds(&replay).unwrap();
            for axis in 0..2 {
                // EMF bounds include their last pixel.
                let size = f64::from(bounds[axis + 2] - bounds[axis] + 1);
                assert_close(
                    capture,
                    &format!("size on axis {axis}"),
                    size / view_box[axis] * capture.extent[axis],
                    capture.first[axis + 2] - capture.first[axis],
                    0.12,
                );
            }
        }
    }
}
