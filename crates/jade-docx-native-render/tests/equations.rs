//! Equations as the native shell shows them: inline equations laid out in
//! two dimensions inside their line, display equations on their own, EQ
//! fields drawn from their switches, and an equation edited in place.
mod common;

use jade_docx_headless_api::HeadlessCommand;
use std::io::Write;

const M: &str = r#"xmlns:m="http://schemas.openxmlformats.org/officeDocument/2006/math""#;

fn docx(body: &str) -> Vec<u8> {
    docx_with_math_font(body, None)
}

fn docx_with_math_font(body: &str, math_font: Option<&str>) -> Vec<u8> {
    let document_xml = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?><w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" {M}><w:body>{body}<w:sectPr><w:pgSz w:w="11906" w:h="16838"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440" w:header="720" w:footer="720" w:gutter="0"/></w:sectPr></w:body></w:document>"#
    );
    let mut cursor = std::io::Cursor::new(Vec::new());
    {
        let mut zip = zip::ZipWriter::new(&mut cursor);
        let options = zip::write::SimpleFileOptions::default();
        for (path, content) in [
            (
                "[Content_Types].xml",
                r#"<?xml version="1.0" encoding="UTF-8"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/></Types>"#,
            ),
            (
                "_rels/.rels",
                r#"<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/></Relationships>"#,
            ),
            ("word/document.xml", document_xml.as_str()),
        ] {
            zip.start_file(path, options).unwrap();
            if path == "[Content_Types].xml" && math_font.is_some() {
                let content = content.replace("</Types>", r#"<Override PartName="/word/settings.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.settings+xml"/></Types>"#);
                zip.write_all(content.as_bytes()).unwrap();
            } else {
                zip.write_all(content.as_bytes()).unwrap();
            }
        }
        if let Some(family) = math_font {
            zip.start_file("word/_rels/document.xml.rels", options)
                .unwrap();
            zip.write_all(br#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="settings" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/settings" Target="settings.xml"/></Relationships>"#).unwrap();
            zip.start_file("word/settings.xml", options).unwrap();
            write!(zip, r#"<w:settings xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" {M}><m:mathPr><m:mathFont m:val="{family}"/></m:mathPr></w:settings>"#).unwrap();
        }
        zip.finish().unwrap();
    }
    cursor.into_inner()
}

const FRACTION: &str = "<m:oMath><m:f><m:num><m:r><m:t>a</m:t></m:r></m:num><m:den><m:r><m:t>b</m:t></m:r></m:den></m:f></m:oMath>";

#[test]
fn mac_display_integral_uses_the_fallback_math_variant() {
    use jade_docx_editor::canvas_renderer::WORD_MATH_FALLBACK_FAMILY;
    use jade_docx_layout::line_metrics::{set_word_layout_platform, WordLayoutPlatform};
    use jade_docx_native_render::{FaceSpec, NativeDocument};

    let fallback = common::repo_path("crates/jade-docx-layout/tests/fixtures/math-font.ttf");
    let text = common::repo_path("fonts/Noto_Sans_JP/static/NotoSansJP-Regular.ttf");
    let face = |family, path| FaceSpec {
        family,
        weight: 400,
        path,
    };
    let faces = [
        face(WORD_MATH_FALLBACK_FAMILY, &fallback),
        face("Arial", &text),
    ];
    let faces_with_authored = [
        face(WORD_MATH_FALLBACK_FAMILY, &fallback),
        face("Arial", &text),
        face("Cambria Math", &fallback),
    ];
    let math = "<m:oMath><m:nary><m:naryPr><m:chr m:val=\"∫\"/></m:naryPr><m:sub><m:r><m:t>0</m:t></m:r></m:sub><m:sup><m:r><m:t>1</m:t></m:r></m:sup><m:e><m:r><m:t>x</m:t></m:r></m:e></m:nary></m:oMath>";
    let display = docx(&format!("<w:p><m:oMathPara>{math}</m:oMathPara></w:p>"));
    let inline = docx(&format!("<w:p><w:r><w:t>Inline </w:t></w:r>{math}</w:p>"));
    for (platform, bytes, faces, prepared) in [
        (WordLayoutPlatform::Mac, &display, &faces[..], 1),
        (WordLayoutPlatform::Mac, &inline, &faces[..], 0),
        (
            WordLayoutPlatform::Mac,
            &display,
            &faces_with_authored[..],
            0,
        ),
        (WordLayoutPlatform::Windows, &display, &faces[..], 0),
    ] {
        set_word_layout_platform(platform);
        let document = NativeDocument::open(bytes, 816.0, 1056.0, faces).unwrap();
        let stats = document.renderer().math_font_stats();
        let fallback = stats["fonts"]
            .as_array()
            .unwrap()
            .iter()
            .find(|font| font["family"] == WORD_MATH_FALLBACK_FAMILY);
        assert_eq!(
            fallback
                .and_then(|font| font["cached_glyphs"].as_u64())
                .unwrap_or(0),
            prepared,
            "{stats}"
        );
    }
}

#[test]
fn a_custom_math_face_survives_page_rebuild_and_pdf_export() {
    use jade_docx_native_render::{FaceSpec, NativeDocument, PdfExportOptions, PdfRenderingMode};
    let fixture = common::repo_path("crates/jade-docx-layout/tests/fixtures/math-font.ttf");
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let math_path =
        std::env::temp_dir().join(format!("jade-math-face-{}-{stamp}.ttf", std::process::id()));
    std::fs::copy(&fixture, &math_path).unwrap();
    let text_path = common::repo_path("fonts/Noto_Sans_JP/static/NotoSansJP-Regular.ttf");
    let faces = [
        FaceSpec {
            family: "Host Math",
            weight: 400,
            path: &math_path,
        },
        FaceSpec {
            family: "Cambria Math",
            weight: 400,
            path: &math_path,
        },
        FaceSpec {
            family: "Arial",
            weight: 400,
            path: &text_path,
        },
    ];
    let bytes = docx_with_math_font(
        // The synthetic face maps upright x, not mathematical italic 𝑥.
        r#"<w:p><m:oMath><m:r><m:rPr><m:sty m:val="p"/></m:rPr><m:t>x</m:t></m:r></m:oMath></w:p>"#,
        Some("Host Math"),
    );
    let mut document = NativeDocument::open(&bytes, 816.0, 1056.0, &faces).unwrap();
    let assert_math_face = |document: &NativeDocument| {
        let stats = document.renderer().math_font_stats();
        let fonts = stats["fonts"].as_array().unwrap();
        assert_eq!(
            fonts.len(),
            2,
            "only the configured and fallback math faces: {stats}"
        );
        let custom = fonts
            .iter()
            .find(|font| font["family"] == "Host Math")
            .unwrap_or_else(|| panic!("configured math face was not bound: {stats}"));
        assert!(
            custom["layouts"].as_u64().unwrap() > 0,
            "custom MATH table was used: {stats}"
        );
        assert!(
            custom["cached_glyphs"].as_u64().unwrap() > 0,
            "custom outlines were used: {stats}"
        );
    };
    let vector_pdf_content = |document: &NativeDocument| {
        let bytes = document
            .export_pdf_with_options(PdfExportOptions {
                rendering: PdfRenderingMode::Vector,
                ..PdfExportOptions::default()
            })
            .unwrap();
        let pdf = lopdf::Document::load_mem(&bytes).unwrap();
        pdf.get_page_content(pdf.get_pages()[&1]).unwrap()
    };
    assert_math_face(&document);
    let math_stats = document.renderer().math_font_stats();
    let before = vector_pdf_content(&document);
    assert_eq!(document.renderer().math_font_stats(), math_stats);
    // Exporting and rebuilding this open document must use its original font.
    std::fs::remove_file(&math_path).unwrap();
    assert_eq!(vector_pdf_content(&document), before);
    assert_eq!(document.renderer().math_font_stats(), math_stats);
    document
        .apply_command(
            HeadlessCommand::SetPageOrientation { landscape: true },
            true,
        )
        .unwrap();
    assert!(document.layout_page_size().0 > document.layout_page_size().1);
    assert_math_face(&document);
    assert!(document.export_pdf().unwrap().starts_with(b"%PDF-"));
    assert_math_face(&document);
    let reopened_faces = faces.map(|mut face| {
        if face.path == math_path {
            face.path = &fixture;
        }
        face
    });
    let reopened = NativeDocument::open(
        &document.export_docx().unwrap(),
        816.0,
        1056.0,
        &reopened_faces,
    )
    .unwrap();
    assert_math_face(&reopened);
}

#[test]
fn prepared_math_outlines_keep_searchable_text_without_a_matching_painter_font() {
    use jade_docx_editor::canvas_renderer::paint_styled_math;
    use jade_docx_layout::line_metrics::{set_word_layout_platform, WordLayoutPlatform};
    use jade_docx_layout::math_layout::styled::font::MathFontData;
    use jade_docx_layout::math_layout::styled::{MathTextStyle, MathVariant, StyledMathMeasure};
    use jade_docx_layout::math_layout::MathMetrics;
    use jade_docx_reader::parser::math::parse_math_paragraph;
    use jade_painter::capture::{new_sink, replay, RoutedPainter};
    use jade_skia_painter::SkiaPainter;

    struct NoFallback;
    impl StyledMathMeasure for NoFallback {
        type Error = &'static str;
        fn measure_glyph(
            &self,
            _text: &str,
            _style: MathTextStyle<'_>,
        ) -> Result<MathMetrics, Self::Error> {
            Err("the test glyph must be prepared from the collection")
        }
    }

    set_word_layout_platform(WordLayoutPlatform::Mac);
    let font = MathFontData::from_collection(
        "Cambria Math".into(),
        include_bytes!("../../jade-docx-layout/tests/fixtures/math-font.ttc").to_vec(),
        1,
        16,
        512,
    )
    .unwrap();
    let math = parse_math_paragraph(format!(
        r#"<m:oMath {M}><m:r><m:rPr><m:sty m:val="p"/></m:rPr><m:t>x</m:t></m:r></m:oMath>"#
    ))
    .unwrap();
    let plan = font
        .layout(
            NoFallback,
            &math,
            MathTextStyle {
                family: "Cambria Math",
                size_px: 14.,
                color: "000000",
                variant: MathVariant::Plain,
            },
            false,
        )
        .unwrap();
    assert!(plan.glyphs[0].font_glyph.is_some());
    let other = std::fs::read(common::repo_path(
        "fonts/Noto_Sans_JP/static/NotoSansJP-Regular.ttf",
    ))
    .unwrap();

    for (defer, editor) in [(false, false), (true, false), (false, true)] {
        let painter = if editor {
            SkiaPainter::new_editor_recording(96., 96., 1.).unwrap()
        } else {
            SkiaPainter::new_recording(96., 96.).unwrap()
        };
        painter
            .register_font_bytes("Cambria Math", 400, &other)
            .unwrap();
        if defer {
            let sink = new_sink();
            paint_styled_math(
                &RoutedPainter::new(painter.clone(), Some(sink.clone())),
                &plan,
                12.,
                36.,
            )
            .unwrap();
            replay(&sink.borrow(), &painter, |_| {}).unwrap();
        } else {
            paint_styled_math(&painter, &plan, 12., 36.).unwrap();
        }
        let bytes = SkiaPainter::encode_pdf(&[painter]).unwrap();
        let pdf = lopdf::Document::load_mem(&bytes).unwrap();
        assert_eq!(
            pdf.extract_text(&[1]).unwrap().trim(),
            "x",
            "defer={defer}, editor={editor}"
        );
        if !editor {
            let content = pdf.get_page_content(pdf.get_pages()[&1]).unwrap();
            let operators = lopdf::content::Content::decode(&content)
                .unwrap()
                .operations;
            assert!(operators
                .iter()
                .any(|op| matches!(op.operator.as_str(), "f" | "f*")));
            // The 10.5 pt layout size prints as 44 pixels at 300 dpi.
            // The PDF text matrix converts the 14.08 px em to points.
            let size = operators
                .iter()
                .find(|op| op.operator == "Tf")
                .expect("searchable outline text")
                .operands[1]
                .as_float()
                .unwrap();
            assert!((size - 14.08).abs() < 0.001, "defer={defer}, size={size}");
        }
    }
}

#[cfg(target_os = "macos")]
#[test]
fn a_math_collection_face_exports_searchable_equations() {
    use jade_docx_layout::line_metrics::{set_word_layout_platform, WordLayoutPlatform};
    use jade_docx_native_render::{FontFace, NativeDocument, PdfExportOptions, PdfRenderingMode};

    set_word_layout_platform(WordLayoutPlatform::Mac);
    let bytes = docx_with_math_font(
        r#"<w:p><m:oMath><m:r><m:rPr><m:sty m:val="p"/></m:rPr><m:t>x</m:t></m:r></m:oMath></w:p>"#,
        Some("Host Math"),
    );
    let document = NativeDocument::open_with_font_faces(
        &bytes,
        common::PAGE_WIDTH_PX,
        common::PAGE_HEIGHT_PX,
        &[FontFace {
            family: "Host Math".into(),
            weight: 400,
            italic: false,
            path: common::repo_path("crates/jade-docx-layout/tests/fixtures/math-font.ttc"),
            index: 1,
        }],
    )
    .unwrap();
    let bytes = document
        .export_pdf_with_options(PdfExportOptions {
            rendering: PdfRenderingMode::Vector,
            ..Default::default()
        })
        .unwrap();
    let pdf = lopdf::Document::load_mem(&bytes).unwrap();
    let text = pdf.extract_text(&[1]).unwrap();
    if text.trim() != "x" {
        let output = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("target/pdf-parity/math-collection-face");
        if std::fs::create_dir_all(&output).is_ok() {
            let _ = std::fs::write(output.join("equation.pdf"), &bytes);
        }
        report_collection_face(&output);
    }
    assert_eq!(text.trim(), "x");
}

#[cfg(target_os = "macos")]
fn report_collection_face(output: &std::path::Path) {
    use jade_painter::{FontProgram, Painter};
    use jade_skia_painter::SkiaPainter;
    use std::sync::Arc;
    use ttf_parser::Face;

    let bytes: Arc<[u8]> =
        Arc::from(include_bytes!("../../jade-docx-layout/tests/fixtures/math-font.ttc").as_slice());
    let Some(painter) = SkiaPainter::new_recording(96., 96.) else {
        eprintln!("could not allocate diagnostic PDF surface");
        return;
    };
    let Some(()) = painter.register_font_bytes_styled("Host Math", 400, false, &bytes, 1) else {
        eprintln!("could not register math TTC face 1");
        return;
    };
    let (_, _, native) = painter.registered_faces().pop().unwrap();
    let face = Face::parse(&bytes, 1).unwrap();
    let source = face.raw_face();
    let changed_tables: Vec<_> = source
        .table_records
        .into_iter()
        .filter_map(|record| {
            let expected = source.table(record.tag)?;
            let actual = native.copy_table_data(record.tag.0);
            let same = actual.as_ref().is_some_and(|copy| {
                let copy = copy.as_bytes();
                if record.tag == ttf_parser::Tag::from_bytes(b"head") {
                    copy.get(..8) == expected.get(..8) && copy.get(12..) == expected.get(12..)
                } else {
                    copy == expected
                }
            });
            (!same).then_some((record.tag, expected.len(), actual.map(|copy| copy.len())))
        })
        .collect();
    let glyph = face.glyph_index('x').unwrap().0;
    let scale = 24. / f64::from(face.units_per_em());
    let native_glyph = native.unichar_to_glyph('x' as i32);
    let program = FontProgram {
        bytes: Arc::clone(&bytes),
        face_index: 1,
    };
    painter.set_font("24px 'Host Math'");
    let accepted = painter
        .try_fill_font_glyph("x", &program, glyph, scale, (12., 36.))
        .unwrap();
    let probe = SkiaPainter::encode_pdf(&[painter]).unwrap();
    let text = lopdf::Document::load_mem(&probe).and_then(|pdf| pdf.extract_text(&[1]));
    eprintln!(
        "math TTC face 1: tables {}/{}, changed {changed_tables:?}, glyph {glyph}/{native_glyph}, direct glyph accepted {accepted}, direct PDF text {text:?}",
        source.table_records.len(),
        native.count_tables(),
    );
    let _ = std::fs::write(output.join("direct-ttc-probe.pdf"), &probe);
}

#[test]
fn an_inline_equation_is_an_object_in_its_line_and_typing_after_it_works() {
    let body = format!(
        r#"<w:p><w:r><w:t xml:space="preserve">ab </w:t></w:r>{FRACTION}<w:r><w:t xml:space="preserve"> cd</w:t></w:r></w:p>"#
    );
    let mut document = common::open_bytes(&docx(&body));
    let zones = document.renderer().math_zones().to_vec();
    assert_eq!(zones.len(), 1, "one inline equation");
    let zone = &zones[0];
    assert!(!zone.display);
    assert_eq!(zone.paragraph, 0);
    assert!(
        zone.plan.metrics.descent > 2.0,
        "the denominator hangs below"
    );
    assert!(zone.plan.metrics.ascent > 8.0);
    // A click just right of the equation puts the caret after it, and
    // typing lands between the equation and " cd".
    let (paragraph, offset) = document
        .position_at(
            zone.x + zone.plan.metrics.width + 0.5,
            zone.absolute_baseline - 2.0,
        )
        .unwrap();
    assert_eq!(paragraph, 0);
    document.insert_text(0, offset, "Y", 1).unwrap();
    let text = document.paragraph_text(0).unwrap();
    assert_eq!(text, "ab Y cd");
    // Rendered offsets count the equation as one object character.
    let end = text.len() + '\u{fffc}'.len_utf8();
    document.insert_text(0, end, "X", 1).unwrap();
    let text = document.paragraph_text(0).unwrap();
    assert!(text.ends_with("cdX"), "{text:?}");
    let saved = document.export_docx().unwrap();
    let reopened = common::open_bytes(&saved);
    assert_eq!(reopened.renderer().math_zones().len(), 1);
}

#[test]
fn display_and_inline_equations_are_replaced_through_the_command() {
    let body = format!(
        r#"<w:p><w:r><w:t>x</w:t></w:r>{FRACTION}</w:p><w:p><m:oMathPara><m:oMath><m:r><m:t>y=1</m:t></m:r></m:oMath></m:oMathPara></w:p>"#
    );
    let mut document = common::open_bytes(&docx(&body));
    let zones = document.renderer().math_zones().to_vec();
    let display = zones.iter().find(|z| z.display).unwrap();
    let inline = zones.iter().find(|z| !z.display).unwrap();
    let omml =
        format!(r#"<m:oMathPara {M}><m:oMath><m:r><m:t>z=2</m:t></m:r></m:oMath></m:oMathPara>"#);
    document
        .apply_command(
            HeadlessCommand::ReplaceEquation {
                paragraph: display.paragraph,
                run_index: None,
                omml,
            },
            false,
        )
        .unwrap();
    let omml = format!(r#"<m:oMath {M}><m:r><m:t>w</m:t></m:r></m:oMath>"#);
    document
        .apply_command(
            HeadlessCommand::ReplaceEquation {
                paragraph: inline.paragraph,
                run_index: inline.run_index,
                omml,
            },
            false,
        )
        .unwrap();
    let texts: Vec<String> = document
        .renderer()
        .math_zones()
        .iter()
        .map(|z| z.plan.text.clone())
        .collect();
    assert!(texts.iter().any(|t| t == "𝑧=2"), "{texts:?}");
    assert!(texts.iter().any(|t| t == "𝑤"), "{texts:?}");
}

/// Windows layout keeps an aligned overstrike as math, and draws the second
/// string of a distributed one over the first.
#[test]
fn windows_overstrikes_draw_both_strings() {
    use jade_docx_layout::line_metrics::{set_word_layout_platform, WordLayoutPlatform};
    set_word_layout_platform(WordLayoutPlatform::Windows);
    let open = |align: &str| {
        common::open_bytes(&docx(&format!(
            r#"<w:p><w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText xml:space="preserve"> EQ \o\{align}(ab,xyz) </w:instrText></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r></w:p>"#
        )))
    };
    let aligned = open("al");
    let zones = aligned.renderer().math_zones();
    assert_eq!(zones.len(), 1);
    assert_eq!(zones[0].plan.text, "abxyz");
    let distributed = open("ad").capture_full_layout_debug().unwrap();
    let drawn = |text: &str| {
        distributed
            .body_lines
            .iter()
            .chain(distributed.auxiliary_lines.iter().map(|entry| &entry.line))
            .any(|line| line.text == text)
    };
    assert!(drawn("ab") && drawn("xyz"));
}

#[test]
fn an_eq_field_is_drawn_from_its_switches() {
    let body = r#"<w:p><w:r><w:t xml:space="preserve">a </w:t></w:r><w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText xml:space="preserve"> EQ \f(1,2) </w:instrText></w:r><w:r><w:fldChar w:fldCharType="separate"/></w:r><w:r><w:t>1/2</w:t></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r></w:p>"#;
    let document = common::open_bytes(&docx(body));
    let zones = document.renderer().math_zones();
    assert_eq!(zones.len(), 1, "the EQ field is laid out as math");
    let plan = &zones[0].plan;
    assert_eq!(plan.rules.len(), 1, "a fraction bar");
    assert!(plan.glyphs.iter().any(|g| g.baseline < 0.0));
    let text = document.paragraph_text(0).unwrap();
    assert!(
        !text.contains("1/2"),
        "the saved result is not drawn too: {text:?}"
    );
    assert!(document.find("1/2", false).is_empty());
    let hits = document.find("a", false);
    assert_eq!(hits.len(), 1);
    assert_eq!((hits[0].start_offset, hits[0].end_offset), (0, 1));
}
