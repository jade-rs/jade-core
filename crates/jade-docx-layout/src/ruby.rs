//! Ruby (phonetic guide, `w:ruby`, ECMA-376 Part 1 §17.3.3.25) geometry.
//!
//! Word for Mac 16.114 (probes `ruby-20261018`, `ruby2-20261018`) lays a ruby
//! out as one box as wide as the wider of its base and its guide. The narrower
//! of the two is spread over that width by `w:rubyAlign`, the guide baseline
//! sits `w:hpsRaise` above the base baseline in whole points, and the line's
//! ascent grows to hold the guide.

use jade_docx_reader::document::{RubyAnnotation, RunProperties};

/// Space before the first character and between characters when `count`
/// characters are spread over `slack` extra width by `w:rubyAlign`
/// (§17.3.3.27). Word applies the same rule to whichever of the base and the
/// guide is narrower. Unknown or missing alignments centre. `justify` is not
/// a `w:rubyAlign` but an `EQ \o\ad` overstrike's: Word for Mac 16.118 sets a
/// single character of one at the left edge.
pub fn ruby_distribution(align: Option<&str>, count: usize, slack: f64) -> (f64, f64) {
    if count == 0 || !slack.is_finite() || slack <= 0.0 {
        return (0.0, 0.0);
    }
    match align {
        Some("left") => (0.0, 0.0),
        Some("right") => (slack, 0.0),
        Some("justify") => (0.0, slack / (count - 1).max(1) as f64),
        Some("distributeletter") if count > 1 => (0.0, slack / (count - 1) as f64),
        Some("distributespace") => {
            let gap = slack / count as f64;
            (gap / 2.0, gap)
        }
        _ => (slack / 2.0, 0.0),
    }
}

/// Guide baseline raise in points. Word drops the half point of an odd
/// `w:hpsRaise` (17 → 8pt, 21 → 10pt, 23 → 11pt).
pub fn ruby_raise_pt(raise_half_points: u32) -> f32 {
    (raise_half_points / 2) as f32
}

/// Guide baseline raise of an annotation in points. `None` stacks the guide on
/// the base's font box.
pub fn ruby_annotation_raise_pt(ruby: &RubyAnnotation) -> Option<f32> {
    ruby.overstrike
        .map(|half_points| half_points as f32 / 2.0)
        .or_else(|| ruby.raise_half_points.map(ruby_raise_pt))
}

/// Guide font size (`w:rt` run size, else `w:rubyPr/w:hps`); without one,
/// half the base size. Degenerate sizes fall back to that default, and the
/// result never goes below 1pt.
pub fn ruby_font_size_pt(base_font_size_pt: f32, explicit_pt: Option<f32>) -> f32 {
    explicit_pt
        .filter(|size| size.is_finite() && *size > 0.0)
        .unwrap_or(base_font_size_pt * 0.5)
        .max(1.0)
}

/// Formatting the guide is measured and drawn with: the base run's faces and
/// language at the guide size, with the faces the guide run names itself.
pub fn ruby_run_properties(
    base: Option<&RunProperties>,
    base_font_size_pt: f32,
    ruby: &RubyAnnotation,
) -> RunProperties {
    let mut properties = RunProperties {
        font_size: Some(ruby_font_size_pt(base_font_size_pt, ruby.size_pt)),
        ..RunProperties::default()
    };
    if let Some(base) = base {
        properties.font_family = base.font_family.clone();
        properties.fonts = base.fonts.clone();
        properties.language = base.language.clone();
        properties.east_asia_language = base.east_asia_language.clone();
        properties.color = base.color.clone();
    }
    if let Some(guide) = ruby.fonts.as_ref() {
        let fonts = properties.fonts.get_or_insert_with(Default::default);
        fonts.merge_from(guide);
    }
    properties
}

/// Canvas-coordinate baseline shift of a guide interval, before ruby raise.
/// Script sizing is resolved separately by the ordinary run style resolver.
/// Unlike ordinary text, Word ignores explicit w:position in ruby guides.
pub fn ruby_guide_baseline_shift_px(properties: &RunProperties) -> f64 {
    let size = properties.font_size.unwrap_or(1.0);
    let script_shift = match properties.baseline.as_deref() {
        Some("superscript" | "super" | "subscript" | "sub") => {
            let superscript = matches!(
                properties.baseline.as_deref(),
                Some("superscript" | "super")
            );
            let families = crate::font_resolver::resolve_font_families(Some(properties));
            let offset = crate::line_metrics::word_ruby_script_baseline_offset_pt(
                size,
                families.latin_ascii_stack(),
                superscript,
                properties.bold.unwrap_or(false),
                properties.italic.unwrap_or(false),
            );
            if superscript {
                -offset
            } else {
                offset
            }
        }
        _ => 0.0,
    };
    f64::from(script_shift) * 96.0 / 72.0
}

/// Guide intervals with effective formatting, shared by measurement and paint.
/// A guide's direct formatting overrides the inherited base face/language/color;
/// base decorations are not copied into the small phonetic text.
pub fn ruby_guide_runs<'a>(
    base: Option<&RunProperties>,
    base_font_size_pt: f32,
    ruby: &'a RubyAnnotation,
) -> Vec<(&'a str, RunProperties)> {
    if ruby.overstrike.is_some() {
        let mut properties = base.cloned().unwrap_or_default();
        properties.ruby = None;
        // The guide hangs from the base's baseline, already raised.
        properties.text_position = None;
        properties.font_size = ruby
            .size_pt
            .or(properties.font_size)
            .or(Some(base_font_size_pt));
        if ruby.fonts.is_some() {
            properties.fonts = ruby.fonts.clone();
        }
        return vec![(&ruby.text, properties)];
    }
    if ruby.guide_runs.is_empty() {
        return vec![(
            &ruby.text,
            ruby_run_properties(base, base_font_size_pt, ruby),
        )];
    }
    ruby.guide_runs
        .iter()
        .map(|run| {
            let mut properties = run.properties.as_deref().cloned().unwrap_or_default();
            properties.ruby = None;
            // Word for Mac 16.114.3 ignores w:position inside w:rt, even
            // when it moves ordinary runs. Keep the parsed value for saving.
            properties.text_position = None;
            properties.font_size = Some(ruby_font_size_pt(
                base_font_size_pt,
                properties.font_size.or(ruby.size_pt),
            ));
            if let Some(base) = base {
                let mut fonts = base.fonts.clone().unwrap_or_default();
                if let Some(direct) = properties.fonts.as_ref() {
                    fonts.merge_from(direct);
                }
                if properties.fonts.is_some() || base.fonts.is_some() {
                    properties.fonts = Some(fonts);
                }
                properties.font_family =
                    properties.font_family.or_else(|| base.font_family.clone());
                properties.language = properties.language.or_else(|| base.language.clone());
                properties.east_asia_language = properties
                    .east_asia_language
                    .or_else(|| base.east_asia_language.clone());
                properties.color = properties.color.or_else(|| base.color.clone());
            }
            (run.text.as_str(), properties)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use jade_docx_reader::document::RunFonts;
    use std::rc::Rc;

    #[test]
    fn mixed_ruby_guide_sizes_and_formatting_stay_in_their_intervals() {
        use jade_docx_reader::document::RubyGuideRun;
        let base = RunProperties {
            font_size: Some(12.0),
            bold: Some(true),
            font_family: Some("Base".into()),
            color: Some("112233".into()),
            ..Default::default()
        };
        let ruby = RubyAnnotation {
            size_pt: Some(5.0),
            guide_runs: vec![
                RubyGuideRun {
                    text: "A".into(),
                    properties: Some(Box::new(RunProperties {
                        font_size: Some(8.0),
                        bold: Some(false),
                        color: Some("FF0000".into()),
                        ..Default::default()
                    })),
                },
                RubyGuideRun {
                    text: "B".into(),
                    properties: None,
                },
            ],
            ..Default::default()
        };
        let runs = ruby_guide_runs(Some(&base), 12.0, &ruby);
        assert_eq!(runs[0].1.font_size, Some(8.0));
        assert_eq!(runs[0].1.bold, Some(false));
        assert_eq!(runs[0].1.color.as_deref(), Some("FF0000"));
        assert_eq!(runs[1].1.font_size, Some(5.0));
        assert_eq!(runs[1].1.bold, None);
        assert_eq!(runs[1].1.color.as_deref(), Some("112233"));
        assert_eq!(runs[1].1.font_family.as_deref(), Some("Base"));
    }

    #[test]
    fn guide_position_is_preserved_in_source_but_ignored_for_layout() {
        use jade_docx_reader::document::RubyGuideRun;
        for position in [2.0, -3.0, -30.0] {
            let ruby = RubyAnnotation {
                guide_runs: vec![RubyGuideRun {
                    text: "ABC".into(),
                    properties: Some(Box::new(RunProperties {
                        font_size: Some(8.0),
                        text_position: Some(position),
                        ..Default::default()
                    })),
                }],
                ..Default::default()
            };
            let runs = ruby_guide_runs(None, 12.0, &ruby);
            assert_eq!(runs[0].1.text_position, None);
            assert_eq!(ruby_guide_baseline_shift_px(&runs[0].1), 0.0);
            assert_eq!(
                ruby.guide_runs[0]
                    .properties
                    .as_ref()
                    .unwrap()
                    .text_position,
                Some(position)
            );
        }
    }

    #[test]
    fn guide_fonts_override_inherited_theme_slots_and_hint() {
        use jade_docx_reader::document::FontHint;
        let base = RunProperties {
            fonts: Some(RunFonts {
                ascii_theme: Some("majorHAnsi".into()),
                h_ansi: Some("Base Latin".into()),
                east_asia: Some("Base Japanese".into()),
                complex_theme: Some("majorBidi".into()),
                hint: Some(FontHint::Complex),
                ..RunFonts::default()
            }),
            ..RunProperties::default()
        };
        let ruby = RubyAnnotation {
            fonts: Some(RunFonts {
                ascii: Some("Guide Latin".into()),
                h_ansi_theme: Some("minorHAnsi".into()),
                east_asia_theme: Some("minorEastAsia".into()),
                complex: Some("Guide Arabic".into()),
                hint: Some(FontHint::EastAsia),
                ..RunFonts::default()
            }),
            ..RubyAnnotation::default()
        };
        let result = ruby_run_properties(Some(&base), 12.0, &ruby);
        assert_eq!(result.fonts, ruby.fonts);
    }

    #[test]
    fn distribution_matches_word_for_every_alignment() {
        // ruby2 probe: 漢字 (21pt) under かんじかんじ (33pt), 12pt of slack.
        assert_eq!(ruby_distribution(Some("center"), 2, 12.0), (6.0, 0.0));
        assert_eq!(ruby_distribution(Some("left"), 2, 12.0), (0.0, 0.0));
        assert_eq!(ruby_distribution(Some("right"), 2, 12.0), (12.0, 0.0));
        assert_eq!(
            ruby_distribution(Some("distributeletter"), 2, 12.0),
            (0.0, 12.0)
        );
        assert_eq!(
            ruby_distribution(Some("distributespace"), 2, 12.0),
            (3.0, 6.0)
        );
        // とう (11pt) over 東京都特許 (52.5pt): the guide is spread instead.
        assert_eq!(
            ruby_distribution(Some("distributespace"), 2, 41.5),
            (10.375, 20.75)
        );
        // A single character centres under distributeLetter.
        assert_eq!(
            ruby_distribution(Some("distributeletter"), 1, 6.0),
            (3.0, 0.0)
        );
        assert_eq!(ruby_distribution(None, 3, 4.5), (2.25, 0.0));
        assert_eq!(ruby_distribution(Some("center"), 2, -1.0), (0.0, 0.0));
    }

    #[test]
    fn raise_drops_the_half_point() {
        assert_eq!(ruby_raise_pt(17), 8.0);
        assert_eq!(ruby_raise_pt(18), 9.0);
        assert_eq!(ruby_raise_pt(21), 10.0);
        assert_eq!(ruby_raise_pt(23), 11.0);
        assert_eq!(ruby_raise_pt(30), 15.0);
    }

    #[test]
    fn font_size_prefers_explicit_size_and_defaults_to_half_base() {
        assert_eq!(ruby_font_size_pt(12.0, Some(7.0)), 7.0);
        assert_eq!(ruby_font_size_pt(12.0, None), 6.0);
        assert_eq!(ruby_font_size_pt(12.0, Some(0.0)), 6.0);
        assert_eq!(ruby_font_size_pt(12.0, Some(f32::NAN)), 6.0);
        assert_eq!(ruby_font_size_pt(1.0, None), 1.0);
    }

    #[test]
    fn guide_takes_its_own_faces_over_the_base_faces() {
        let base = RunProperties {
            font_size: Some(10.5),
            bold: Some(true),
            underline: Some(true),
            fonts: Some(RunFonts {
                ascii: Some(Rc::from("Century")),
                east_asia: Some(Rc::from("MS Mincho")),
                ..RunFonts::default()
            }),
            ..RunProperties::default()
        };
        let ruby = RubyAnnotation {
            text: "じゆん".into(),
            size_pt: Some(5.5),
            fonts: Some(RunFonts {
                east_asia: Some(Rc::from("Noto Sans JP")),
                ..RunFonts::default()
            }),
            ..RubyAnnotation::default()
        };
        let guide = ruby_run_properties(Some(&base), 10.5, &ruby);
        assert_eq!(guide.font_size, Some(5.5));
        let fonts = guide.fonts.expect("fonts");
        assert_eq!(fonts.ascii.as_deref(), Some("Century"));
        assert_eq!(fonts.east_asia.as_deref(), Some("Noto Sans JP"));
        assert_eq!(guide.bold, None, "the base's emphasis stays on the base");
        assert_eq!(guide.underline, None);
    }
}
