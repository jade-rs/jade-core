//! How large Word makes a drop cap.
//!
//! Derived from the one sample written by Word for Windows 16.0.19127 this
//! repository records (`jade-docx-native-render/tests/drop_cap_frames.rs`):
//! three lines beside 12pt Times New Roman, whose lines are 276 twips apart,
//! give `w:line="827"`, `w:sz="117"` and `w:position="-10"`. That fits
//!
//! - a line of exact height, one twip short of the `n` body lines
//!   (3 × 276 − 1);
//! - a letter whose capitals reach from the top of the first body line to the
//!   baseline of the `n`-th: 2 × 13.8 + 10.69 = 38.29pt over Times New Roman's
//!   cap height of 0.6548em is 58.5pt;
//! - a position that moves the letter from where Word puts the baseline of an
//!   exact line, 80% down it, onto that body baseline:
//!   2 × (0.8 × 41.35 − 38.29) = −10 half-points.
//!
//! Other faces, line spacings and grids follow the same rule by extension;
//! no Word output for them has been compared.

//! The faces' line boxes are repeated here from
//! `jade_docx_layout::line_metrics`, because the document core builds without
//! the layout engine; a test holds the two together.

use crate::document::{DocGrid, RunProperties, Spacing};

/// Where Word puts the baseline of a line of exact height.
const EXACT_LINE_BASELINE_SHARE: f64 = 0.8;
const DEFAULT_FONT_SIZE_PT: f32 = 10.0;
/// An ideograph is taller than a capital: it reaches the top of its em box,
/// 0.86em above the baseline. Sized by a cap height it would stand well above
/// the first line.
const IDEOGRAPH_HEIGHT_EM: f64 = 0.86;

/// A face's vertical metrics, in em.
#[derive(Clone, Copy)]
struct Face {
    ascent: f64,
    descent: f64,
    /// The external leading, which Word adds above a line's text.
    leading: f64,
    /// `OS/2.sCapHeight`.
    cap_height: f64,
}

/// A face that is not in [`latin_face`] or [`east_asian_face`].
const UNKNOWN_FACE: Face = Face {
    ascent: 0.92,
    descent: 0.23,
    leading: 0.0,
    cap_height: 0.7,
};

/// The body paragraph's formatting that decides the size of its drop cap.
pub(super) struct BodyText<'a> {
    pub text: &'a str,
    pub run: &'a RunProperties,
    pub spacing: Option<&'a Spacing>,
    pub snap_to_grid: Option<bool>,
    pub grid: Option<&'a DocGrid>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct DropCapSize {
    /// `w:spacing/@w:line` (exact), in twips.
    pub line_twips: u32,
    /// `w:sz`.
    pub half_points: u32,
    /// `w:position`.
    pub position_half_points: i32,
}

impl DropCapSize {
    /// The size of `letter`, set like `letter_run`, `lines` lines of `body`
    /// tall.
    pub(super) fn new(
        body: &BodyText<'_>,
        letter: &str,
        letter_run: &RunProperties,
        lines: u8,
    ) -> Self {
        let (pitch_pt, first_baseline_pt) = body_line_pt(body);
        let lines = f64::from(lines.clamp(1, 10));
        let line_twips = ((lines * pitch_pt * 20.0).round() - 1.0).max(1.0);
        let baseline_pt = (lines - 1.0) * pitch_pt + first_baseline_pt;
        let letter_height_em = if letter.chars().any(is_east_asian) {
            IDEOGRAPH_HEIGHT_EM
        } else {
            latin_face(letter_run).unwrap_or(UNKNOWN_FACE).cap_height
        };
        let line_baseline_pt = EXACT_LINE_BASELINE_SHARE * line_twips / 20.0;
        Self {
            line_twips: line_twips as u32,
            // `w:sz` ends at 3276, 1638pt.
            half_points: (2.0 * baseline_pt / letter_height_em)
                .round()
                .clamp(2.0, 3276.0) as u32,
            position_half_points: (2.0 * (line_baseline_pt - baseline_pt)).round() as i32,
        }
    }
}

/// The distance between the body's lines and the depth of the baseline within
/// one, in points.
fn body_line_pt(body: &BodyText<'_>) -> (f64, f64) {
    let size = body
        .run
        .font_size
        .filter(|size| size.is_finite() && *size > 0.0)
        .unwrap_or(DEFAULT_FONT_SIZE_PT);
    let size = f64::from(size);
    let mut visible = body
        .text
        .chars()
        .filter(|character| !character.is_whitespace() && !character.is_control());
    let east_asian = visible.clone().any(is_east_asian);
    let latin = !east_asian || visible.any(|character| !is_east_asian(character));
    // The line holds the taller ascent and the deeper descent of its faces.
    let face = [
        latin.then(|| latin_face(body.run)),
        east_asian.then(|| east_asian_face(body.run)),
    ]
    .into_iter()
    .flatten()
    .map(|face| face.unwrap_or(UNKNOWN_FACE))
    .reduce(|left, right| {
        let above = (left.ascent + left.leading).max(right.ascent + right.leading);
        let ascent = left.ascent.max(right.ascent);
        Face {
            ascent,
            descent: left.descent.max(right.descent),
            leading: above - ascent,
            cap_height: left.cap_height,
        }
    })
    .unwrap_or(UNKNOWN_FACE);
    let ascent = face.ascent * size;
    let single = (face.ascent + face.descent + face.leading) * size;

    let rule = body
        .spacing
        .and_then(|spacing| spacing.line_rule.as_deref())
        .unwrap_or("auto");
    let line = body
        .spacing
        .and_then(|spacing| spacing.line)
        .map(f64::from)
        .filter(|line| line.is_finite() && *line > 0.0);
    let (exact, at_least, multiple) = match (rule, line) {
        ("exact" | "exactly", Some(line)) => (Some(line), 0.0, 1.0),
        ("atLeast", Some(line)) => (None, line, 1.0),
        (_, line) => (None, 0.0, line.unwrap_or(1.0)),
    };
    if let Some(line) = exact {
        return (line, EXACT_LINE_BASELINE_SHARE * line);
    }
    // What an at-least line adds goes above the text; what a grid adds, on
    // both sides of it; what a multiple of single spacing adds, below it.
    if let Some(grid_pitch) = active_grid_pitch(body) {
        let grid_line = (single / grid_pitch).ceil().max(multiple) * grid_pitch;
        let pitch = grid_line.max(at_least);
        return (
            pitch,
            pitch - grid_line + (grid_line - single).max(0.0) / 2.0 + ascent,
        );
    }
    let pitch = (single * multiple).max(at_least);
    let above = if at_least > 0.0 { pitch - single } else { 0.0 };
    (pitch, above + ascent)
}

/// The distance between the lines of the section's grid, when the paragraph
/// is set on it.
fn active_grid_pitch(body: &BodyText<'_>) -> Option<f64> {
    let grid = body.grid.filter(|_| body.snap_to_grid != Some(false))?;
    let has_lines = match grid.grid_type.as_deref() {
        Some(kind) => !kind.eq_ignore_ascii_case("default") && kind != "none",
        None => grid.char_space.is_some(),
    };
    grid.line_pitch
        .filter(|pitch| has_lines && pitch.is_finite() && *pitch > 0.0)
        .map(f64::from)
}

fn is_east_asian(character: char) -> bool {
    matches!(
        character,
        '\u{1100}'..='\u{11ff}'
            | '\u{2e80}'..='\u{9fff}'
            | '\u{ac00}'..='\u{d7ff}'
            | '\u{f900}'..='\u{faff}'
            | '\u{ff00}'..='\u{ffef}'
            | '\u{20000}'..='\u{3ffff}'
    )
}

fn latin_face(run: &RunProperties) -> Option<Face> {
    let family = run
        .fonts
        .as_ref()
        .and_then(|fonts| fonts.ascii.as_deref().or(fonts.h_ansi.as_deref()))
        .or(run.font_family.as_deref())
        .unwrap_or("Times New Roman");
    let (ascent, descent, leading, cap_height) = match &*family.trim().to_ascii_lowercase() {
        "times new roman" => (1825.0, 443.0, 87.0, 1341.0),
        "arial" => (1854.0, 434.0, 67.0, 1467.0),
        "aptos" | "aptos display" => (1923.0, 577.0, 0.0, 1346.0),
        "calibri" | "calibri light" => (1950.0, 550.0, 0.0, 1294.0),
        "cambria" => (1946.0, 455.0, 0.0, 1365.0),
        "courier new" => (1705.0, 615.0, 0.0, 1170.0),
        "verdana" => (2059.0, 430.0, 0.0, 1489.0),
        _ => return east_asian_family(family),
    };
    let em = 2048.0;
    Some(Face {
        ascent: ascent / em,
        descent: descent / em,
        leading: leading / em,
        cap_height: cap_height / em,
    })
}

fn east_asian_face(run: &RunProperties) -> Option<Face> {
    run.fonts
        .as_ref()
        .and_then(|fonts| fonts.east_asia.as_deref())
        .or(run.font_family.as_deref())
        .map_or_else(|| east_asian_family("MS Mincho"), east_asian_family)
}

/// The box of an East Asian face with the leading Word adds above and below
/// it, 15% of its height each.
fn east_asian_family(family: &str) -> Option<Face> {
    let (ascent, descent, em): (f64, f64, f64) = match family.trim() {
        "游明朝" | "Yu Mincho" | "YuMincho" | "游明朝 Light" | "Yu Mincho Light"
        | "游明朝 Demibold" | "Yu Mincho Demibold" => (2038.0, 598.0, 2048.0),
        "游ゴシック" | "Yu Gothic" | "YuGothic" => (2017.0, 619.0, 2048.0),
        "游ゴシック Light" | "Yu Gothic Light" => (2026.0, 610.0, 2048.0),
        "游ゴシック Medium" | "Yu Gothic Medium" => (2028.0, 608.0, 2048.0),
        "Malgun Gothic" => (2229.0, 495.0, 2048.0),
        "ＭＳ 明朝"
        | "MS 明朝"
        | "MS Mincho"
        | "ＭＳ明朝"
        | "ＭＳ Ｐ明朝"
        | "MS P明朝"
        | "MS PMincho"
        | "ＭＳ ゴシック"
        | "MS ゴシック"
        | "MS Gothic"
        | "ＭＳゴシック"
        | "ＭＳ Ｐゴシック"
        | "MS PGothic" => (220.0, 36.0, 256.0),
        _ => return None,
    };
    let leading = ((ascent + descent) * 0.15).round();
    Some(Face {
        ascent: (ascent + leading) / em,
        descent: (descent + leading) / em,
        ..UNKNOWN_FACE
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn times(size: f32) -> RunProperties {
        RunProperties {
            font_size: Some(size),
            font_family: Some("Times New Roman".into()),
            ..RunProperties::default()
        }
    }

    fn size(
        run: &RunProperties,
        spacing: Option<&Spacing>,
        grid: Option<&DocGrid>,
        lines: u8,
    ) -> DropCapSize {
        let body = BodyText {
            text: "Alpha",
            run,
            spacing,
            snap_to_grid: None,
            grid,
        };
        DropCapSize::new(&body, "A", run, lines)
    }

    #[test]
    fn three_lines_of_times_new_roman_are_sized_as_word_writes_them() {
        assert_eq!(
            size(&times(12.0), None, None, 3),
            DropCapSize {
                line_twips: 827,
                half_points: 117,
                position_half_points: -10,
            }
        );
    }

    #[test]
    fn the_cap_spans_the_paragraphs_own_line_spacing_and_grid() {
        let exact = Spacing {
            line: Some(20.0),
            line_rule: Some("exact".to_string()),
            ..Spacing::default()
        };
        // An exact line of 20pt has its baseline at 16pt, and so does the
        // letter's line at 4/5 of its 59.95pt.
        let cap = size(&times(12.0), Some(&exact), None, 3);
        assert_eq!(cap.line_twips, 1199);
        assert_eq!(cap.half_points, 171);

        let grid = DocGrid {
            grid_type: Some("lines".to_string()),
            line_pitch: Some(18.0),
            char_space: None,
        };
        assert_eq!(size(&times(12.0), None, Some(&grid), 2).line_twips, 719);
        let double = Spacing {
            line: Some(2.0),
            line_rule: Some("auto".to_string()),
            ..Spacing::default()
        };
        assert_eq!(size(&times(12.0), Some(&double), None, 2).line_twips, 1103);
    }

    #[test]
    fn an_unknown_face_still_gets_a_size() {
        let unknown = RunProperties {
            font_size: Some(11.0),
            font_family: Some("No Such Face".into()),
            ..RunProperties::default()
        };
        for lines in 1..=10 {
            let cap = size(&unknown, None, None, lines);
            assert!(cap.half_points > 22, "{cap:?}");
            assert!(cap.line_twips >= 200 * u32::from(lines), "{cap:?}");
        }
    }

    #[test]
    fn body_lines_are_as_tall_as_the_layout_engine_makes_them() {
        use jade_docx_layout::line_metrics::{WordGridLineSizing, WordRunFaces};
        let grid = DocGrid {
            grid_type: Some("lines".to_string()),
            line_pitch: Some(18.0),
            char_space: None,
        };
        for latin in [
            "Times New Roman",
            "Arial",
            "Aptos",
            "Calibri",
            "Cambria",
            "Courier New",
            "Verdana",
            "MS Mincho",
        ] {
            for east_asian in [
                "MS Mincho",
                "ＭＳ ゴシック",
                "Yu Mincho",
                "游ゴシック",
                "Yu Gothic Light",
                "Yu Gothic Medium",
                "Malgun Gothic",
            ] {
                for (text, slots) in [
                    ("Alpha", (true, false)),
                    ("漢字", (false, true)),
                    ("漢字 Alpha", (true, true)),
                ] {
                    let run = RunProperties {
                        font_size: Some(12.0),
                        fonts: Some(crate::document::RunFonts {
                            ascii: Some(latin.into()),
                            east_asia: Some(east_asian.into()),
                            ..Default::default()
                        }),
                        ..RunProperties::default()
                    };
                    let descriptor = |family: &str| format!("12pt '{family}'");
                    let faces =
                        WordRunFaces::new(&descriptor(latin), &descriptor(east_asian), true);
                    let (ascent, descent) =
                        faces.run_vertical_extent_pt(slots, 0.0).unwrap().unwrap();
                    let single = f64::from(ascent + descent);
                    for multiple in [1.0, 1.5] {
                        let spacing = Spacing {
                            line: Some(multiple),
                            line_rule: Some("auto".to_string()),
                            ..Spacing::default()
                        };
                        let mut body = BodyText {
                            text,
                            run: &run,
                            spacing: Some(&spacing),
                            snap_to_grid: None,
                            grid: None,
                        };
                        let context = format!("{latin} {east_asian} {text} {multiple}");
                        let (pitch, _) = body_line_pt(&body);
                        let expected = single * f64::from(multiple);
                        assert!((pitch - expected).abs() < 0.001, "{context}: {pitch}");

                        body.grid = Some(&grid);
                        let (pitch, _) = body_line_pt(&body);
                        let sizing =
                            WordGridLineSizing::new(Some(&spacing), true, Some(&grid), None, 12.0)
                                .unwrap();
                        let expected = sizing.line_height_px(Some(single / 0.75), 0.0) * 0.75;
                        assert!((pitch - expected).abs() < 0.001, "{context}: {pitch}");
                    }
                }
            }
        }
    }
}
