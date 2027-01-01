use super::recording_host::RecordingHost;
use super::tests::effective_fill_text_fonts;
use super::*;
use jade_painter::recording::{Op, RecordingPainter};
use proptest::prelude::*;

fn renderer() -> (CanvasRenderer<RecordingPainter>, RecordingPainter) {
    let painter = RecordingPainter::with_width_per_char(10.0);
    let renderer = CanvasRenderer::with_host(
        Box::new(RecordingHost {
            painter: painter.clone(),
        }),
        true,
    )
    .unwrap();
    (renderer, painter)
}

fn properties(size: f32, bold: bool, italic: bool, custom_ascii: bool) -> RunProperties {
    RunProperties {
        font_size: Some(size),
        bold: Some(bold),
        italic: Some(italic),
        // Complex-script styling and the other script families must not leak
        // into the Latin descriptor used for formatting marks.
        bold_complex: Some(!bold),
        italic_complex: Some(!italic),
        fonts: Some(RunFonts {
            ascii: custom_ascii.then(|| Rc::from("Control Mark Face")),
            h_ansi: Some("Wrong HAnsi".into()),
            east_asia: Some("Wrong East Asia".into()),
            complex: Some("Wrong Complex".into()),
            ..RunFonts::default()
        }),
        ..RunProperties::default()
    }
}

#[test]
fn control_mark_fonts_keep_literal_sizes_prefixes_and_ascii_families() {
    let (renderer, painter) = renderer();
    for (size, scaled) in [
        (12.0, "9.00"),
        (18.0, "13.50"),
        (10.5, "7.88"),
        (2.0, "1.50"),
        (1.0, "1.00"),
        (0.0, "1.00"),
        (-6.0, "1.00"),
    ] {
        for (bold, italic, prefix) in [
            (false, false, ""),
            (true, false, "bold "),
            (false, true, "italic "),
            (true, true, "bold italic "),
        ] {
            for custom in [false, true] {
                let mut props = properties(size, bold, italic, custom);
                if !custom {
                    // Specify ASCII explicitly so HAnsi cannot be its fallback.
                    props.fonts.as_mut().unwrap().ascii = Some("Times New Roman".into());
                }
                let style = renderer.resolve_applied_run_style_uncached(Some(&props));
                let family = if custom {
                    "'Control Mark Face', 'Times New Roman', serif"
                } else {
                    "'Times New Roman', 'Times New Roman', serif"
                };
                let expected = format!("{prefix}{scaled}pt {family}");
                for symbol in ["¶", "→", "·", "¶"] {
                    painter.clear();
                    renderer
                        .draw_control_mark(&painter, symbol, 10.0, 100.0, &style)
                        .unwrap();
                    let first_font = painter.ops().into_iter().find_map(|op| match op {
                        Op::SetFont(font) => Some(font),
                        _ => None,
                    });
                    assert_eq!(first_font.as_deref(), Some(expected.as_str()));
                }
                assert_eq!(style.clone().control_mark_descriptor(), expected);
            }
        }
    }
}

#[test]
fn control_mark_fonts_keep_opentype_features_when_document_compatibility_changes() {
    use jade_docx_layout::font_resolver::{
        document_opentype_features_enabled, set_document_opentype_features_enabled,
    };
    let (renderer, _) = renderer();
    let mut props = properties(12.0, true, true, true);
    props.text_effects = Some(Box::new(jade_docx_reader::document::RunTextEffects {
        ligatures: Some("standard".into()),
        ..Default::default()
    }));
    let previous = document_opentype_features_enabled();
    set_document_opentype_features_enabled(true);
    let modern = renderer.resolve_applied_run_style_uncached(Some(&props));
    let expected = "ot:liga,-clig,-calt,-kern bold italic 9.00pt 'Control Mark Face', 'Times New Roman', serif";
    assert_eq!(modern.control_mark_descriptor(), expected);
    set_document_opentype_features_enabled(false);
    let legacy = renderer.resolve_applied_run_style_uncached(Some(&props));
    assert_eq!(
        legacy.control_mark_descriptor(),
        "bold italic 9.00pt 'Control Mark Face', 'Times New Roman', serif"
    );
    // An already resolved style owns its document's font inputs.
    assert_eq!(modern.clone().control_mark_descriptor(), expected);
    set_document_opentype_features_enabled(previous);
}

#[test]
fn line_end_marks_measure_only_the_scaled_font_and_replay_in_the_same_style() {
    let (renderer, painter) = renderer();
    let props = properties(16.0, true, true, true);
    let style = renderer.resolve_applied_run_style_uncached(Some(&props));
    let symbol = "\u{21B5}";
    renderer.activate_applied_run_style(&style);
    renderer
        .draw_control_mark(&painter, symbol, 10.0, 100.0, &style)
        .unwrap();

    // The paragraph mark is drawn in faces that carry it.
    let mark_font = style.control_mark_descriptor_for(symbol);
    let painted = effective_fill_text_fonts(&painter.ops());
    assert_eq!(painted.len(), 1);
    assert_eq!(painted[0].1, mark_font);
    assert!(renderer
        .text_measure_cache
        .borrow_mut()
        .get_fast(mark_font, symbol)
        .is_none());
    renderer.measure_text_cached(symbol, mark_font).unwrap();
    assert!(renderer
        .text_measure_cache
        .borrow_mut()
        .get_fast(&style.resolved.font_descriptor_latin_ascii, symbol)
        .is_none());

    let replay = RecordingPainter::new();
    crate::draw_command::executor::execute_command(
        &replay,
        &DrawCommand::ControlMark {
            symbol: symbol.into(),
            x: 10.0,
            baseline: 100.0,
            style: renderer.cmd_control_mark_style(&style),
        },
    )
    .unwrap();
    assert_eq!(effective_fill_text_fonts(&replay.ops()), painted);
    assert_eq!(replay.count(|op| matches!(op, Op::MeasureText(_))), 0);
}

#[test]
fn warm_and_cloned_mark_styles_emit_the_uncached_painter_trace() {
    let (actual, actual_painter) = renderer();
    let (reference, reference_painter) = renderer();
    let props: Vec<_> = [(12.0, false, false), (18.0, true, true), (0.0, false, true)]
        .into_iter()
        .map(|(size, bold, italic)| properties(size, bold, italic, true))
        .collect();
    let mut styles: Vec<_> = props
        .iter()
        .map(|props| actual.resolve_applied_run_style_uncached(Some(props)))
        .collect();
    for symbol in ["¶", "→", "·", "👩‍💻"] {
        for index in [0, 1, 2, 1, 0, 2] {
            let expected_style = reference.resolve_applied_run_style_uncached(Some(&props[index]));
            // The original path formatted this value on every draw. Supplying
            // it directly makes the reference independent of lazy resolution.
            let size = (f64::from(expected_style.font_size_pt) * 0.75).max(1.0) as f32;
            expected_style
                .control_mark_font
                .set(Rc::from(
                    expected_style.descriptor_with_size(ScriptCategory::Latin, size),
                ))
                .unwrap();
            actual.activate_applied_run_style(&styles[index]);
            reference.activate_applied_run_style(&expected_style);
            actual
                .draw_control_mark(&actual_painter, symbol, 5.0, 30.0, &styles[index])
                .unwrap();
            reference
                .draw_control_mark(&reference_painter, symbol, 5.0, 30.0, &expected_style)
                .unwrap();
            assert_eq!(actual_painter.ops(), reference_painter.ops());
            actual_painter.clear();
            reference_painter.clear();
            styles[index] = styles[index].clone();
        }
    }
}

#[test]
fn the_paragraph_mark_names_faces_that_carry_it() {
    let (renderer, painter) = renderer();
    let mut props = properties(12.0, true, false, false);
    props.fonts.as_mut().unwrap().ascii = Some("Times New Roman".into());
    let style = renderer.resolve_applied_run_style_uncached(Some(&props));
    let fonts = |symbol: &str| {
        painter.clear();
        renderer
            .draw_control_mark(&painter, symbol, 10.0, 100.0, &style)
            .unwrap();
        painter
            .ops()
            .into_iter()
            .filter_map(|op| match op {
                Op::SetFont(font) => Some(font),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    let faces = "pt 'Lucida Grande', 'Segoe UI Symbol', ";
    let mark = fonts(PARAGRAPH_MARK_SYMBOL);
    assert_eq!(
        mark.first().map(String::as_str),
        Some("bold 9.00pt 'Lucida Grande', 'Segoe UI Symbol', 'Times New Roman', 'Times New Roman', serif")
    );
    assert!(mark.iter().all(|font| font.contains(faces)), "{mark:?}");
    // Other marks keep the run's faces, and so does the run itself.
    let page_break = fonts("\u{21D3}");
    assert!(!page_break.is_empty());
    assert!(
        page_break.iter().all(|font| !font.contains(faces)),
        "{page_break:?}"
    );
    assert_eq!(
        style.control_mark_descriptor(),
        "bold 9.00pt 'Times New Roman', 'Times New Roman', serif"
    );
    // The mark's font is built once and survives a clone.
    let mark_font = style.control_mark_descriptor_for(PARAGRAPH_MARK_SYMBOL);
    assert_eq!(
        mark_font,
        "bold 9.00pt 'Lucida Grande', 'Segoe UI Symbol', 'Times New Roman', 'Times New Roman', serif"
    );
    assert!(std::ptr::eq(
        mark_font,
        style
            .clone()
            .control_mark_descriptor_for(PARAGRAPH_MARK_SYMBOL)
    ));
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(256))]
    #[test]
    fn control_mark_descriptor_preserves_the_uncached_float_contract(
        bits in any::<u32>(), bold in any::<bool>(), italic in any::<bool>(),
    ) {
        let (renderer, _) = renderer();
        let props = properties(f32::from_bits(bits), bold, italic, true);
        let style = renderer.resolve_applied_run_style_uncached(Some(&props));
        let size = (f64::from(style.font_size_pt) * 0.75).max(1.0) as f32;
        let expected = style.descriptor_with_size(ScriptCategory::Latin, size);
        prop_assert_eq!(style.control_mark_descriptor(), expected.as_str());
        let cloned = style.clone();
        prop_assert_eq!(cloned.control_mark_descriptor(), expected.as_str());
    }
}
