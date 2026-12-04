//! Unadjusted Mac layout coordinates using bundled faces, plus opt-in Office-font probes.
mod common;
use common::{assert_word_source_hash, repo_path};
use jade_docx_editor::word_document::FloatingObjectKind;
use jade_docx_layout::line_metrics::{set_word_layout_platform, WordLayoutPlatform};
use jade_docx_native_render::{FaceSpec, FontFace, NativeDocument};
use serde_json::{json, Value};

fn open_with_bundled_faces(bytes: &[u8]) -> NativeDocument {
    set_word_layout_platform(WordLayoutPlatform::Mac);
    let regular = repo_path("fonts/Noto_Sans_JP/static/NotoSansJP-Regular.ttf");
    let bold = repo_path("fonts/Noto_Sans_JP/static/NotoSansJP-Bold.ttf");
    let mut faces = Vec::new();
    for family in [
        "Noto Sans JP",
        "Times New Roman",
        "Yu Mincho",
        "MS Mincho",
        "MS Gothic",
        "MS PGothic",
        "Century",
        "Calibri",
        "Arial",
        "serif",
    ] {
        faces.push(FaceSpec {
            family,
            weight: 400,
            path: &regular,
        });
        faces.push(FaceSpec {
            family,
            weight: 700,
            path: &bold,
        });
    }
    NativeDocument::open(bytes, 816.0, 1056.0, &faces).unwrap()
}

fn capture(bytes: &[u8]) -> Value {
    capture_coordinates(&open_with_bundled_faces(bytes))
}

fn capture_coordinates(doc: &NativeDocument) -> Value {
    let mut glyphs = Vec::new();
    for line in doc.renderer().layout_debug_lines() {
        for fragment in line.fragments {
            for glyph in fragment.glyphs {
                if glyph.text.is_empty() || glyph.text.chars().all(char::is_control) {
                    continue;
                }
                glyphs.push(json!([
                    line.page + 1,
                    glyph.text,
                    (fragment.x + glyph.x - 2.0 * line.report_x_offset) * 0.75,
                    fragment.baseline * 0.75
                ]));
            }
        }
    }
    json!({"page_count": doc.page_count(), "glyphs": glyphs})
}

// Whole probes already within half a CSS pixel of the Word for Mac PDF.
const STRICT_WORD_FIXTURES: &[&str] = &[
    "word-mac-probe-distribute-single",
    "word-mac-probe-exact-grid",
    "word-mac-probe-exact-nogrid",
    "word-mac-probe-inline-image-grid",
    "word-mac-probe-inline-image-nogrid",
    "word-mac-probe-merged-rows",
    "word-mac-probe-pairs-kerned",
    "word-mac-probe-squeeze-comma",
    "word-mac-probe-squeeze-conditions-compress",
    "word-mac-probe-squeeze-conditions-nocompress",
    "word-mac-probe-squeeze-k40-b3",
    "word-mac-probe-squeeze-k5-b2",
    "word-mac-probe-squeeze-plain",
    "word-mac-probe-tab-shrink-comma",
    "word-mac-probe-tab-shrink-kanji",
];

const SNAPSHOT: &str = "tests/word-oracle/mac-native-coordinates.json";
const SNAPSHOT_TOLERANCE_PT: f64 = 0.01;
const WORD_TOLERANCE_PT: f64 = 0.375; // Half a CSS pixel, without origin alignment.

fn sha256(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    format!("{:x}", Sha256::digest(bytes))
}

#[test]
fn mac_image_bounds_match_word() {
    for fixture in [
        "fractional-picture-anchors-mac",
        "image-crop-edge-cases-mac",
        "inline-picture-bounds-mac",
        "story-inline-picture-metrics-mac",
        "table-inline-image-mac",
    ] {
        assert_mac_image_bounds(fixture, open_with_bundled_faces);
    }
}

#[test]
#[ignore = "requires JADE_OFFICE_ARIAL pointing to the captured Office font"]
fn mac_table_image_bounds_match_word_with_office_arial() {
    set_word_layout_platform(WordLayoutPlatform::Mac);
    let font = office_arial_path();
    let faces = [FaceSpec {
        family: "Arial",
        weight: 400,
        path: std::path::Path::new(&font),
    }];
    for fixture in [
        "table-inline-picture-line-spacing-mac",
        "table-inline-picture-metrics-mac",
    ] {
        assert_mac_image_bounds(fixture, |bytes| {
            NativeDocument::open(bytes, 816.0, 1056.0, &faces).unwrap()
        });
    }
}

fn assert_mac_image_bounds(fixture: &str, open: impl FnOnce(&[u8]) -> NativeDocument) {
    let root = repo_path(&format!("tests/word-oracle/mac-elsa-synthetic/{fixture}"));
    let bytes = std::fs::read(root.join("source.docx")).unwrap();
    let compressed = std::fs::read(root.join("pages.json.gz")).unwrap();
    let manifest: Value =
        serde_json::from_slice(&std::fs::read(root.join("manifest.json")).unwrap()).unwrap();
    assert_eq!(manifest["sourceSha256"], sha256(&bytes), "{fixture}");
    assert_eq!(
        manifest["coordinatesSha256"],
        sha256(&compressed),
        "{fixture}"
    );
    let decoder = flate2::read::GzDecoder::new(compressed.as_slice());
    let pages: Vec<Value> = serde_json::from_reader(decoder).unwrap();

    let mut doc = open(&bytes);
    let capture = doc.capture_full_layout_debug().unwrap();
    assert!(capture.complete, "{fixture}: incomplete layout capture");
    assert_eq!(manifest["pages"], capture.page_count, "{fixture}");
    assert_eq!(pages.len(), capture.page_count, "{fixture}");
    let mut actual = vec![Vec::new(); capture.page_count];
    for image in capture.objects {
        if image.kind != FloatingObjectKind::Image {
            continue;
        }
        assert_eq!(image.rotation_deg, 0.0, "{fixture}: rotated image");
        actual[image.page - 1].push([
            image.x * 0.75,
            image.y * 0.75,
            (image.x + image.width) * 0.75,
            (image.y + image.height) * 0.75,
        ]);
    }

    let order = |a: &[f64; 4], b: &[f64; 4]| a[1].total_cmp(&b[1]).then(a[0].total_cmp(&b[0]));
    let mut image_count = 0;
    for (index, (reference, mut actual)) in pages.into_iter().zip(actual).enumerate() {
        let page = index + 1;
        let mut expected: Vec<[f64; 4]> =
            serde_json::from_value(reference["images"].clone()).unwrap();
        assert_eq!(
            expected.len(),
            actual.len(),
            "{fixture} page {page}: image count"
        );
        image_count += expected.len();
        expected.sort_by(order);
        actual.sort_by(order);
        for (image, (expected, actual)) in expected.into_iter().zip(actual).enumerate() {
            assert!(
                expected
                    .iter()
                    .zip(actual)
                    .all(|(a, b)| (a - b).abs() <= WORD_TOLERANCE_PT),
                "{fixture} page {page} image {}: Word {expected:?}, jade {actual:?}",
                image + 1
            );
        }
    }
    assert!(image_count > 0, "{fixture}: empty Word image reference");
}

#[test]
fn mac_noto_circle_title_matches_original_word_coordinates() {
    let evidence: Value = serde_json::from_slice(
        &std::fs::read(repo_path("tests/word-oracle/mac-noto-circle-advance.json")).unwrap(),
    )
    .unwrap();
    let fixture = "noto-yokohama_page6";
    let bytes = std::fs::read(repo_path(&format!("public/fixtures/{fixture}.docx"))).unwrap();
    assert_word_source_hash(fixture, &evidence["docx_sha256"], &sha256(&bytes));
    for (extension, hash) in [("json", "reference_sha256"), ("pdf", "pdf_sha256")] {
        let path = if extension == "pdf" {
            format!("tests/word-oracle/mac-glyph-corpus-20261019/pdf/{fixture}.pdf")
        } else {
            format!("tests/word-oracle/mac-glyph-corpus-20261019/{fixture}.json")
        };
        assert_eq!(
            evidence[hash],
            sha256(&std::fs::read(repo_path(&path)).unwrap())
        );
    }
    let reference: Value = serde_json::from_slice(
        &std::fs::read(repo_path(&format!(
            "tests/word-oracle/mac-glyph-corpus-20261019/{fixture}.json"
        )))
        .unwrap(),
    )
    .unwrap();
    let title = "○横浜市市税条例";
    let rows: Vec<_> = reference["pages"][0]["rows"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|row| row["text"] == title)
        .collect();
    assert_eq!(rows.len(), 1);
    let expected_glyphs: Vec<_> = rows[0]["characters"]
        .as_array()
        .unwrap()
        .iter()
        .map(|g| {
            json!([
                1,
                g["text"],
                g["x_pt"],
                g.get("baseline_pt").unwrap_or(&rows[0]["baseline_pt"])
            ])
        })
        .collect();
    assert_eq!(expected_glyphs.len(), 8);
    let doc = open_with_bundled_faces(&bytes);
    let lines: Vec<_> = doc
        .renderer()
        .layout_debug_lines()
        .into_iter()
        .filter(|l| l.text == title)
        .collect();
    assert_eq!(lines.len(), 1);
    let line = &lines[0];
    let actual_glyphs: Vec<_> = line
        .fragments
        .iter()
        .flat_map(|f| {
            f.glyphs.iter().map(|g| {
                json!([
                    line.page + 1,
                    g.text,
                    (f.x + g.x - 2.0 * line.report_x_offset) * 0.75,
                    f.baseline * 0.75
                ])
            })
        })
        .collect();
    compare(
        &json!({"page_count": reference["page_count"], "glyphs": expected_glyphs}),
        &json!({"page_count": doc.page_count(), "glyphs": actual_glyphs}),
        WORD_TOLERANCE_PT,
    )
    .unwrap_or_else(|error| panic!("original Word Noto circle title: {error}"));
}

#[test]
fn mac_missing_first_footer_stays_blank() {
    let bytes = std::fs::read(repo_path("public/fixtures/header-footer-sections.docx")).unwrap();
    let reference: Value = serde_json::from_slice(
        &std::fs::read(repo_path(
            "tests/word-oracle/mac-glyph-corpus-20261019/header-footer-sections.json",
        ))
        .unwrap(),
    )
    .unwrap();
    assert_word_source_hash(
        "header-footer-sections",
        &reference["docx_sha256"],
        &sha256(&bytes),
    );
    let word_pages = reference["pages"].as_array().unwrap();
    let word_has_footer = |page: usize| {
        word_pages[page]["rows"]
            .as_array()
            .unwrap()
            .iter()
            .any(|row| row["text"] == "SHAREDFOOTER")
    };
    assert!(!word_has_footer(0));
    assert!(word_has_footer(1));

    let mut doc = open_with_bundled_faces(&bytes);
    let snapshot = doc.capture_full_layout_debug().unwrap();
    assert!(snapshot.complete);
    assert_eq!(snapshot.page_count, 2);
    assert!(snapshot.source_surface_indices_complete);
    assert!(snapshot.text_box_source_inventory_complete);
    assert!(snapshot.known_uncaptured_stories.is_empty());
    let story_text = |page: usize, story: &str| {
        snapshot
            .auxiliary_lines
            .iter()
            .filter(|entry| entry.page == page && entry.story == story)
            .flat_map(|entry| &entry.line.fragments)
            .flat_map(|fragment| &fragment.glyphs)
            .map(|glyph| glyph.text.as_str())
            .collect::<String>()
    };
    assert_eq!(
        story_text(0, "footer"),
        "",
        "titlePg must not use the default footer"
    );
    assert_eq!(
        story_text(1, "footer"),
        "SHARED FOOTER",
        "default footer still inherits into section two"
    );
    assert_eq!(story_text(0, "header"), "TITLE PAGE HEADER");
    assert_eq!(story_text(1, "header"), "SECTION TWO HEADER");
}

/// Both headers and the inherited footer must retain the frozen Word origins.
/// Use the outer physical page: a header's inner layout page is story-local.
#[test]
fn mac_header_footer_sections_match_original_word_coordinates() {
    let bytes = std::fs::read(repo_path("public/fixtures/header-footer-sections.docx")).unwrap();
    let reference: Value = serde_json::from_slice(
        &std::fs::read(repo_path(
            "tests/word-oracle/mac-glyph-corpus-20261019/header-footer-sections.json",
        ))
        .unwrap(),
    )
    .unwrap();
    assert_word_source_hash(
        "header-footer-sections",
        &reference["docx_sha256"],
        &sha256(&bytes),
    );
    let mut doc = open_with_bundled_faces(&bytes);
    let snapshot = doc.capture_full_layout_debug().unwrap();
    assert!(snapshot.complete);
    assert_eq!(snapshot.page_count, 2);
    let mut actual = Vec::new();
    for entry in &snapshot.auxiliary_lines {
        for fragment in &entry.line.fragments {
            for glyph in &fragment.glyphs {
                actual.push(json!([
                    entry.page + 1,
                    glyph.text,
                    (fragment.x + glyph.x - 2.0 * entry.line.report_x_offset) * 0.75,
                    fragment.baseline * 0.75,
                ]));
            }
        }
    }
    for line in &snapshot.body_lines {
        for fragment in &line.fragments {
            for glyph in &fragment.glyphs {
                actual.push(json!([
                    line.page + 1,
                    glyph.text,
                    (fragment.x + glyph.x - 2.0 * line.report_x_offset) * 0.75,
                    fragment.baseline * 0.75,
                ]));
            }
        }
    }
    // Compare the entire document so the header fix cannot displace body text.
    let expected = word_layout(&reference);
    assert_eq!(expected["glyphs"].as_array().unwrap().len(), 163);
    let actual = spatial_order(&json!({"page_count": snapshot.page_count, "glyphs": actual}));
    assert_eq!(actual["glyphs"].as_array().unwrap().len(), 163);
    compare(&expected, &actual, WORD_TOLERANCE_PT).unwrap();

    let evidence: Value = serde_json::from_str(include_str!(
        "../../../tests/word-oracle/mac-bold-header-footer-origins.json"
    ))
    .unwrap();
    assert_eq!(evidence["docx_sha256"], reference["docx_sha256"]);
    assert_eq!(evidence["pdf_sha256"], reference["pdf_sha256"]);
    assert_eq!(
        evidence["pdf_sha256"],
        sha256(
            &std::fs::read(repo_path(
                "tests/word-oracle/mac-glyph-corpus-20261019/pdf/header-footer-sections.pdf",
            ))
            .unwrap()
        )
    );
    let mut checked = 0;
    for row in evidence["rows"].as_array().unwrap() {
        let page = row["page"].as_u64().unwrap() as usize - 1;
        let header = snapshot
            .auxiliary_lines
            .iter()
            .find(|entry| entry.page == page && entry.story == row["story"].as_str().unwrap())
            .unwrap();
        let glyphs: Vec<_> = header
            .line
            .fragments
            .iter()
            .flat_map(|fragment| fragment.glyphs.iter().map(move |glyph| (fragment, glyph)))
            .collect();
        let characters = row["characters"].as_array().unwrap();
        assert_eq!(glyphs.len(), characters.len());
        for ((fragment, glyph), word) in glyphs.iter().zip(characters) {
            assert_eq!(glyph.text, word["text"].as_str().unwrap());
            let x = (fragment.x + glyph.x) * 0.75;
            let baseline = fragment.baseline * 0.75;
            assert!((x - word["x_pt"].as_f64().unwrap()).abs() <= WORD_TOLERANCE_PT);
            assert!((baseline - word["baseline_pt"].as_f64().unwrap()).abs() <= WORD_TOLERANCE_PT);
            checked += 1;
        }
    }
    assert_eq!(checked, 48, "include all five actual PDF spaces");
}

fn compare(expected: &Value, actual: &Value, tolerance: f64) -> Result<(), String> {
    if expected["page_count"] != actual["page_count"] {
        return Err(format!(
            "page count: {} -> {}",
            expected["page_count"], actual["page_count"]
        ));
    }
    let expected = expected["glyphs"].as_array().expect("expected glyphs");
    let actual = actual["glyphs"].as_array().expect("captured glyphs");
    if expected.is_empty() || actual.is_empty() || expected.len() != actual.len() {
        return Err(format!(
            "glyph count: {} -> {} (must be nonzero)",
            expected.len(),
            actual.len()
        ));
    }
    for (index, (expected, actual)) in expected.iter().zip(actual).enumerate() {
        if expected[0] != actual[0] || expected[1] != actual[1] {
            return Err(format!("glyph {index}: page/text {expected} -> {actual}"));
        }
        for axis in [2, 3] {
            let old = expected[axis].as_f64().expect("reference coordinate");
            let new = actual[axis].as_f64().expect("captured coordinate");
            if !old.is_finite() || !new.is_finite() || (new - old).abs() > tolerance {
                return Err(format!(
                    "glyph {index} {}: {} delta {:.6}pt exceeds {tolerance}pt ({old} -> {new})",
                    actual[1],
                    if axis == 2 { "x" } else { "baseline" },
                    new - old
                ));
            }
        }
    }
    Ok(())
}

/// PDF extraction omits whitespace and object placeholders. Compare every other
/// glyph, sorting by page/text/position only to remove paint-order differences.
/// No coordinate is translated, rescaled or replaced by an oracle value.
fn spatial_order(layout: &Value) -> Value {
    let mut glyphs: Vec<_> = layout["glyphs"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|glyph| {
            glyph[1]
                .as_str()
                .unwrap()
                .chars()
                .any(|c| !c.is_whitespace() && c != '\u{fffc}')
        })
        .cloned()
        .collect();
    glyphs.sort_by(|a, b| {
        a[0].as_u64()
            .cmp(&b[0].as_u64())
            .then_with(|| a[1].as_str().cmp(&b[1].as_str()))
            .then_with(|| a[3].as_f64().unwrap().total_cmp(&b[3].as_f64().unwrap()))
            .then_with(|| a[2].as_f64().unwrap().total_cmp(&b[2].as_f64().unwrap()))
    });
    json!({"page_count": layout["page_count"], "glyphs": glyphs})
}

#[test]
#[ignore = "requires JADE_OFFICE_FONT_DIR pointing to Word for Mac's DFonts"]
fn mac_office_display_fractions_match_word() {
    set_word_layout_platform(WordLayoutPlatform::Mac);
    for fixture in [
        "probe-math-display-fraction-explicit-sizes",
        "probe-math-display-fraction-line-box-10",
        "probe-math-display-fraction-line-box-12",
        "probe-math-display-fraction-line-box-16",
        "probe-math-fraction-first-vs-prev",
        "probe-math-fraction-larger-neighbors",
        "probe-math-fraction-leading",
        "probe-math-fraction-neighbors",
        "probe-math-repeat-bar-fraction-32",
        "probe-math-repeat-fraction-24",
        "probe-math-repeat-fraction-40",
        "probe-math-standalone-fractions-12",
        "probe-math-standalone-fractions-explicit-sizes",
    ] {
        let root = repo_path(&format!("tests/word-oracle/mac-elsa-synthetic/{fixture}"));
        let bytes = std::fs::read(root.join("source.docx")).unwrap();
        let compressed = std::fs::read(root.join("pages.json.gz")).unwrap();
        let manifest: Value =
            serde_json::from_slice(&std::fs::read(root.join("manifest.json")).unwrap()).unwrap();
        assert_eq!(manifest["sourceSha256"], sha256(&bytes), "{fixture}");
        assert_eq!(
            manifest["coordinatesSha256"],
            sha256(&compressed),
            "{fixture}"
        );
        let decoder = flate2::read::GzDecoder::new(compressed.as_slice());
        let pages: Vec<Value> = serde_json::from_reader(decoder).unwrap();
        let mut glyphs = Vec::new();
        for (page_index, page) in pages.iter().enumerate() {
            for glyph in page["body"].as_array().unwrap() {
                glyphs.push(json!([page_index + 1, glyph[0], glyph[1], glyph[2]]));
            }
        }
        let expected = spatial_order(&json!({"page_count": pages.len(), "glyphs": glyphs}));
        let faces = jade_docx_native_render::system_fonts::word_document_faces(&bytes, &[]);
        assert!(
            faces.iter().any(|face| face.family == "Cambria Math"),
            "{fixture}: missing Cambria Math"
        );
        let doc = NativeDocument::open_with_font_faces(&bytes, 816.0, 1056.0, &faces).unwrap();
        compare(
            &expected,
            &spatial_order(&capture_coordinates(&doc)),
            manifest["axisTolerancePt"].as_f64().unwrap(),
        )
        .unwrap_or_else(|error| panic!("{fixture}: {error}"));
    }
}

fn word_layout(reference: &Value) -> Value {
    let mut glyphs = Vec::new();
    for page in reference["pages"].as_array().unwrap() {
        for row in page["rows"].as_array().unwrap() {
            for character in row["characters"].as_array().unwrap() {
                glyphs.push(json!([
                    page["page"],
                    character["text"],
                    character["x_pt"],
                    character.get("baseline_pt").unwrap_or(&row["baseline_pt"])
                ]));
            }
        }
    }
    spatial_order(&json!({"page_count": reference["page_count"], "glyphs": glyphs}))
}

/// These probes require the original Office face metrics for absolute coordinates.
#[test]
#[ignore = "requires JADE_OFFICE_FONT_DIR pointing to Word for Mac's DFonts"]
fn mac_regular_office_faces_match_word() {
    set_word_layout_platform(WordLayoutPlatform::Mac);
    let directory = std::path::PathBuf::from(
        std::env::var_os("JADE_OFFICE_FONT_DIR").expect("set JADE_OFFICE_FONT_DIR"),
    );
    let faces = [
        ("Arial", "arial.ttf"),
        ("Times New Roman", "times.ttf"),
        ("Calibri", "Calibri.ttf"),
        ("Cambria", "Cambria.ttc"),
        ("Century", "Century.ttf"),
        ("Yu Mincho", "yumin.ttf"),
        ("游明朝", "yumin.ttf"),
        ("MS Mincho", "msmincho.ttc"),
        ("ＭＳ 明朝", "msmincho.ttc"),
    ]
    .map(|(family, filename)| FontFace {
        family: family.to_owned(),
        weight: 400,
        italic: false,
        path: directory.join(filename),
        index: 0,
    });
    for (name, archive) in [
        ("word-mac-probe-kern-default", "mac-probes-20261019"),
        ("word-mac-probe-line-pitch", "mac-probes-20261019"),
        ("word-mac-probe-object-lines", "mac-probes-20261019"),
        ("word-mac-probe-object-spaces", "mac-probes-20261019"),
        ("word-mac-probe-partial-grid", "mac-probes-20261019"),
        // This capture records the actual baseline of each shifted glyph.
        ("word-mac-probe-vert-align", "mac-probes-20261030"),
    ] {
        let bytes = std::fs::read(repo_path(&format!("public/fixtures/{name}.docx"))).unwrap();
        let reference: Value = serde_json::from_slice(
            &std::fs::read(repo_path(&format!(
                "tests/word-oracle/{archive}/{name}.json"
            )))
            .unwrap(),
        )
        .unwrap();
        assert_word_source_hash(name, &reference["docx_sha256"], &sha256(&bytes));
        let doc = NativeDocument::open_with_font_faces(&bytes, 816.0, 1056.0, &faces).unwrap();
        compare(
            &word_layout(&reference),
            &spatial_order(&capture_coordinates(&doc)),
            WORD_TOLERANCE_PT,
        )
        .unwrap_or_else(|error| panic!("{name}: {error}"));
    }
}

/// Word for Mac 16.114 probes for the rules `word-mac-grid-tall-face` needs
/// (`tests/word-oracle/mac-probes-20261107/README.md`). They are held to Word
/// directly rather than to a snapshot of jade.
#[test]
fn mac_grid_tall_face_probes_match_word() {
    for name in [
        "word-mac-probe-grid-line-unit",
        "word-mac-probe-latin-east-asia-face",
        "word-mac-probe-kinsoku-widow",
    ] {
        let bytes = std::fs::read(repo_path(&format!("public/fixtures/{name}.docx"))).unwrap();
        let reference: Value = serde_json::from_slice(
            &std::fs::read(repo_path(&format!(
                "tests/word-oracle/mac-probes-20261107/{name}.json"
            )))
            .unwrap(),
        )
        .unwrap();
        assert_word_source_hash(name, &reference["docx_sha256"], &sha256(&bytes));
        compare(
            &word_layout(&reference),
            &spatial_order(&capture(&bytes)),
            WORD_TOLERANCE_PT,
        )
        .unwrap_or_else(|error| panic!("{name}: {error}"));
    }
}

/// A cell's `w:afterLines` follows the section's grid even though its lines do
/// not. Compare both absolute baselines and gaps with the Word export.
#[test]
fn mac_table_cell_line_units_follow_the_section_grid() {
    let name = "word-mac-probe-grid-line-unit-table";
    let bytes = std::fs::read(repo_path(&format!("public/fixtures/{name}.docx"))).unwrap();
    let reference: Value = serde_json::from_slice(
        &std::fs::read(repo_path(&format!(
            "tests/word-oracle/mac-probes-20261107/{name}.json"
        )))
        .unwrap(),
    )
    .unwrap();
    assert_word_source_hash(name, &reference["docx_sha256"], &sha256(&bytes));
    let word: Vec<f64> = reference["pages"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|page| page["rows"].as_array().unwrap())
        .map(|row| row["baseline_pt"].as_f64().unwrap())
        .collect();
    let (page_count, jade) = rows_of_every_story(&mut open_with_bundled_faces(&bytes));
    assert_eq!(Some(page_count as u64), reference["page_count"].as_u64());
    assert_eq!(jade.len(), word.len());
    assert_eq!(jade.len(), 6);
    for (page_index, (expected, actual)) in word.chunks(3).zip(jade.chunks(3)).enumerate() {
        for (row_index, (expected, (page, baseline, _))) in expected.iter().zip(actual).enumerate()
        {
            assert_eq!(*page, page_index + 1);
            assert!(
                (baseline - expected).abs() <= WORD_TOLERANCE_PT,
                "page {page} row {} baseline: {expected} -> {baseline}",
                row_index + 1,
            );
        }
        for pair in [0, 1] {
            let expected_gap = expected[pair + 1] - expected[pair];
            let actual_gap = actual[pair + 1].1 - actual[pair].1;
            assert!(
                (actual_gap - expected_gap).abs() <= WORD_TOLERANCE_PT,
                "gap {pair}: {expected_gap} -> {actual_gap}"
            );
        }
    }
}

/// The rows of every story on a page, as `word-pdf-glyph-reference.py` groups a
/// Word PDF's glyphs: `(page, baseline, text)` in page and baseline order.
fn rows_of_every_story(document: &mut NativeDocument) -> (usize, Vec<(usize, f64, String)>) {
    type GlyphsOnBaseline = (usize, f64, Vec<(f64, String)>);
    let snapshot = document.capture_full_layout_debug().unwrap();
    assert!(snapshot.complete);
    let mut glyphs = Vec::new();
    let auxiliary = snapshot.auxiliary_lines.iter().map(|e| (e.page, &e.line));
    for (page, line) in snapshot
        .body_lines
        .iter()
        .map(|line| (line.page, line))
        .chain(auxiliary)
    {
        for fragment in &line.fragments {
            for glyph in &fragment.glyphs {
                if !glyph.text.trim().is_empty() {
                    let x = (fragment.x + glyph.x - 2.0 * line.report_x_offset) * 0.75;
                    glyphs.push((page + 1, fragment.baseline * 0.75, x, glyph.text.clone()));
                }
            }
        }
    }
    glyphs.sort_by(|a, b| {
        a.0.cmp(&b.0)
            .then(a.1.total_cmp(&b.1))
            .then(a.2.total_cmp(&b.2))
    });
    let mut rows: Vec<GlyphsOnBaseline> = Vec::new();
    for (page, baseline, x, text) in glyphs {
        match rows.last_mut() {
            Some(row) if row.0 == page && (baseline - row.1).abs() < 1.0 => row.2.push((x, text)),
            _ => rows.push((page, baseline, vec![(x, text)])),
        }
    }
    let rows = rows
        .into_iter()
        .map(|(page, baseline, mut glyphs)| {
            glyphs.sort_by(|a, b| a.0.total_cmp(&b.0));
            let text = glyphs.into_iter().map(|(_, text)| text).collect();
            (page, baseline, text)
        })
        .collect();
    (snapshot.page_count, rows)
}

#[test]
fn mac_body_and_text_box_equations_follow_the_document_grid() {
    let bytes = std::fs::read(repo_path("public/fixtures/math.docx")).unwrap();
    let reference: Value = serde_json::from_slice(
        &std::fs::read(repo_path(
            "tests/word-oracle/mac-glyph-corpus-20261019/math.json",
        ))
        .unwrap(),
    )
    .unwrap();
    assert_word_source_hash("math", &reference["docx_sha256"], &sha256(&bytes));
    let heading = "＜特徴＞";
    let expected: Vec<_> = reference["pages"][0]["rows"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|row| {
            let text: String = row["characters"]
                .as_array()
                .unwrap()
                .iter()
                .filter_map(|glyph| glyph["text"].as_str())
                .collect();
            (text == heading).then(|| row["baseline_pt"].as_f64().unwrap())
        })
        .collect();
    assert_eq!(
        expected.len(),
        2,
        "headings after legacy and inline equations"
    );
    let expected_boxed_baseline = reference["pages"][0]["rows"]
        .as_array()
        .unwrap()
        .iter()
        .find_map(|row| {
            row["characters"].as_array()?.iter().find_map(|glyph| {
                (glyph["text"] == "𝑃" && glyph["x_pt"].as_f64()? > 350.0).then(|| {
                    glyph["baseline_pt"]
                        .as_f64()
                        .unwrap_or_else(|| row["baseline_pt"].as_f64().unwrap())
                })
            })
        })
        .expect("Word's boxed display equation");

    let mut document = open_with_bundled_faces(&bytes);
    document
        .set_revision_display(false, false, Default::default())
        .unwrap();
    document.set_formatting_marks(false).unwrap();
    let (pages, rows) = rows_of_every_story(&mut document);
    assert_eq!(pages, 1);
    let actual_boxed_baseline = rows
        .iter()
        .find_map(|(_, baseline, text)| {
            (text.starts_with("𝑃(") && (580.0..620.0).contains(baseline)).then_some(*baseline)
        })
        .expect("Jade's boxed display equation");
    assert!(
        (actual_boxed_baseline - expected_boxed_baseline).abs() <= 0.375,
        "Word text box baseline {expected_boxed_baseline:.3} pt, Jade {actual_boxed_baseline:.3} pt"
    );
    let actual: Vec<_> = rows
        .into_iter()
        .filter_map(|(_, baseline, text)| (text == heading).then_some(baseline))
        .collect();
    assert_eq!(actual.len(), expected.len(), "heading count");
    for (actual, expected) in actual.into_iter().zip(expected) {
        assert!(
            (actual - expected).abs() <= 0.375,
            "Word baseline {expected:.3} pt, Jade baseline {actual:.3} pt"
        );
    }
}

/// A 265-page statute in bold 12pt Arial Unicode MS on an 18pt line grid: its
/// page count, what starts each page and every row must stay Word's. The
/// expected values are the Word for Mac PDF's, in the reference's provenance
/// fields; `README.md` next to it says how to capture them again.
#[test]
fn mac_grid_tall_face_document_paginates_like_word() {
    const DIRECTORY: &str = "tests/word-oracle/mac-probes-20261107";
    let bytes = std::fs::read(repo_path(&format!(
        "{DIRECTORY}/word-mac-grid-tall-face.docx"
    )))
    .unwrap();
    let reference: Value = serde_json::from_slice(
        &std::fs::read(repo_path(&format!(
            "{DIRECTORY}/word-mac-grid-tall-face.pages.json"
        )))
        .unwrap(),
    )
    .unwrap();
    assert_eq!(reference["docx_sha256"], sha256(&bytes));
    let word: Vec<(usize, f64, &str)> = reference["pages"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|page| {
            let number = page["page"].as_u64().unwrap() as usize;
            page["rows"]
                .as_array()
                .unwrap()
                .iter()
                .map(move |row| (number, row[0].as_f64().unwrap(), row[1].as_str().unwrap()))
        })
        .collect();
    assert_eq!(word.len(), 4692, "the reference lost rows");

    let mut document = open_with_bundled_faces(&bytes);
    let (page_count, jade) = rows_of_every_story(&mut document);
    assert_eq!(page_count as u64, reference["page_count"].as_u64().unwrap());
    let first_row_differences: Vec<String> = (1..=page_count)
        .filter_map(|page| {
            let expected = word.iter().find(|row| row.0 == page).map(|row| row.2);
            let actual = jade
                .iter()
                .find(|row| row.0 == page)
                .map(|row| row.2.as_str());
            (expected != actual).then(|| format!("page {page}: {expected:?} -> {actual:?}"))
        })
        .collect();
    assert!(
        first_row_differences.is_empty(),
        "{} pages start differently, first: {:?}",
        first_row_differences.len(),
        first_row_differences.first()
    );
    assert_eq!(jade.len(), word.len());
    for (actual, expected) in jade.iter().zip(&word) {
        assert_eq!(
            (actual.0, actual.2.as_str()),
            (expected.0, expected.2),
            "row at baseline {}",
            expected.1
        );
        assert!(
            (actual.1 - expected.1).abs() <= WORD_TOLERANCE_PT,
            "page {} `{}` baseline {} -> {}",
            expected.0,
            expected.2,
            expected.1,
            actual.1
        );
    }
}

#[test]
fn mac_probe_coordinates() {
    let mut paths = Vec::new();
    for directory in [
        "mac-probes-16114",
        "mac-probes-20261019",
        "mac-floating-horizontal-20261030",
    ] {
        for entry in
            std::fs::read_dir(repo_path(&format!("tests/word-oracle/{directory}"))).unwrap()
        {
            let path = entry.unwrap().path();
            if path.extension().is_some_and(|ext| ext == "json") {
                paths.push(path);
            }
        }
    }
    paths.sort();
    assert_eq!(
        paths.len(),
        34,
        "review coverage when adding/removing Mac probes"
    );
    let mut fonts = serde_json::Map::new();
    for weight in ["Regular", "Bold"] {
        let path = format!("fonts/Noto_Sans_JP/static/NotoSansJP-{weight}.ttf");
        fonts.insert(
            path.clone(),
            json!(sha256(
                &std::fs::read(repo_path(&path)).expect("bundled font must exist")
            )),
        );
    }
    let mut fixtures = serde_json::Map::new();
    let mut direct_word_failures = Vec::new();
    for path in paths {
        let name = path.file_stem().unwrap().to_str().unwrap();
        let bytes = std::fs::read(repo_path(&format!("public/fixtures/{name}.docx"))).unwrap();
        let reference_bytes = std::fs::read(&path).unwrap();
        let reference: Value = serde_json::from_slice(&reference_bytes).unwrap();
        assert_word_source_hash(name, &reference["docx_sha256"], &sha256(&bytes));
        let layout = capture(&bytes);
        assert!(
            !layout["glyphs"].as_array().unwrap().is_empty(),
            "{name}: empty capture"
        );
        // STRICT_WORD_FIXTURES is deliberately reviewed, not discovered at test time.
        if STRICT_WORD_FIXTURES.contains(&name) {
            if let Err(error) = compare(
                &word_layout(&reference),
                &spatial_order(&layout),
                WORD_TOLERANCE_PT,
            ) {
                direct_word_failures.push(format!("{name}: {error}"));
            }
        }
        assert!(fixtures.insert(name.to_owned(), json!({
            "docx_sha256": sha256(&bytes), "word_reference_sha256": sha256(&reference_bytes), "layout": layout
        })).is_none(), "duplicate fixture {name}");
    }
    for name in STRICT_WORD_FIXTURES {
        assert!(
            fixtures.contains_key(*name),
            "missing strict Word probe {name}"
        );
    }
    let actual = json!({"schema": 1, "fonts": fonts, "fixtures": fixtures});
    // Explicit local maintenance only. CI can never bless its own regressions.
    if std::env::var("JADE_UPDATE_WORD_MAC_SNAPSHOT").as_deref() == Ok("1") {
        assert!(
            std::env::var_os("CI").is_none(),
            "snapshot updates forbidden in CI"
        );
        assert!(
            direct_word_failures.is_empty(),
            "{}",
            direct_word_failures.join("\n")
        );
        std::fs::write(
            repo_path(SNAPSHOT),
            serde_json::to_string(&actual).unwrap() + "\n",
        )
        .unwrap();
        return;
    }
    let expected: Value = serde_json::from_slice(
        &std::fs::read(repo_path(SNAPSHOT)).expect("committed snapshot must exist"),
    )
    .unwrap();
    let mut failures = direct_word_failures;
    assert_eq!(expected["schema"], actual["schema"]);
    assert_eq!(
        expected["fonts"], actual["fonts"],
        "bundled font changed: review and remeasure"
    );
    let expected_fixtures = expected["fixtures"].as_object().unwrap();
    let actual_fixtures = actual["fixtures"].as_object().unwrap();
    assert_eq!(
        expected_fixtures.keys().collect::<Vec<_>>(),
        actual_fixtures.keys().collect::<Vec<_>>()
    );
    for (name, actual) in actual_fixtures {
        let expected = &expected_fixtures[name];
        assert_word_source_hash(
            name,
            &expected["docx_sha256"],
            actual["docx_sha256"].as_str().unwrap(),
        );
        assert_eq!(
            expected["word_reference_sha256"], actual["word_reference_sha256"],
            "{name}: Word reference changed: review and remeasure"
        );
        if let Err(error) = compare(
            &expected["layout"],
            &actual["layout"],
            SNAPSHOT_TOLERANCE_PT,
        ) {
            failures.push(format!("{name}: {error}"));
        }
    }
    if !failures.is_empty() {
        let directory = repo_path("crates/jade-docx-native-render/target/word-mac-coordinates");
        std::fs::create_dir_all(&directory).unwrap();
        std::fs::write(
            directory.join("actual.json"),
            serde_json::to_string(&actual).unwrap(),
        )
        .unwrap();
        std::fs::write(directory.join("differences.txt"), failures.join("\n")).unwrap();
        panic!(
            "{} coordinate regression(s):\n{}\nFull capture: {}",
            failures.len(),
            failures
                .iter()
                .take(20)
                .cloned()
                .collect::<Vec<_>>()
                .join("\n"),
            directory.display()
        );
    }
}

#[test]
fn word_reference_preserves_glyph_baselines_and_legacy_row_fallback() {
    let reference = json!({
        "page_count": 1,
        "pages": [{"page": 1, "rows": [{
            "baseline_pt": 80.0,
            "characters": [
                {"text": "A", "x_pt": 72.0, "baseline_pt": 80.0},
                {"text": "B", "x_pt": 80.0, "baseline_pt": 80.6},
                {"text": "C", "x_pt": 88.0}
            ]
        }]}]
    });
    let expected = json!({"page_count": 1, "glyphs": [
        [1, "A", 72.0, 80.0],
        [1, "B", 80.0, 80.6],
        [1, "C", 88.0, 80.0]
    ]});
    let actual = word_layout(&reference);
    assert_eq!(actual, expected);

    let mut flattened = actual.clone();
    flattened["glyphs"][1][3] = json!(80.0);
    assert!(compare(&actual, &flattened, WORD_TOLERANCE_PT).is_err());
}

#[test]
fn comparator_rejects_shifted_missing_reordered_or_repaginated_glyphs() {
    let expected =
        json!({"page_count": 1, "glyphs": [[1, "あ", 72.0, 81.6], [1, "い", 82.5, 81.6]]});
    assert!(compare(&expected, &expected, SNAPSHOT_TOLERANCE_PT).is_ok());
    for (field, value) in [
        (0, json!(2)),
        (1, json!("う")),
        (2, json!(72.02)),
        (3, json!(81.62)),
    ] {
        let mut shifted = expected.clone();
        shifted["glyphs"][0][field] = value;
        assert!(compare(&expected, &shifted, SNAPSHOT_TOLERANCE_PT).is_err());
    }
    let mut reordered = expected.clone();
    reordered["glyphs"].as_array_mut().unwrap().reverse();
    assert!(compare(&expected, &reordered, SNAPSHOT_TOLERANCE_PT).is_err());
    let mut missing = expected.clone();
    missing["glyphs"].as_array_mut().unwrap().pop();
    assert!(compare(&expected, &missing, SNAPSHOT_TOLERANCE_PT).is_err());
    let mut extra_page = expected.clone();
    extra_page["page_count"] = json!(2);
    assert!(compare(&expected, &extra_page, SNAPSHOT_TOLERANCE_PT).is_err());
    assert!(compare(
        &json!({"page_count": 1, "glyphs": []}),
        &json!({"page_count": 1, "glyphs": []}),
        SNAPSHOT_TOLERANCE_PT
    )
    .is_err());
    let mut shifted = expected.clone();
    shifted["glyphs"][0][2] = json!(72.5);
    assert!(compare(&expected, &shifted, WORD_TOLERANCE_PT).is_err());
}

fn office_arial_path() -> String {
    let font = std::env::var("JADE_OFFICE_ARIAL")
        .expect("set JADE_OFFICE_ARIAL to Office Arial arial.ttf");
    assert_eq!(
        sha256(&std::fs::read(&font).unwrap()),
        "15663c7e8495594c6136eb51b11983eb8f5bbcdd07bb2c327e0d1e83415b0f06",
        "font differs from the Word capture; remeasure rather than fitting coordinates"
    );
    font
}

/// Local opt-in parity check; CI cannot redistribute the Office Arial face.
#[test]
#[ignore = "requires JADE_OFFICE_ARIAL pointing to the captured Office font"]
fn floating_tables_match_word_with_office_arial() {
    set_word_layout_platform(WordLayoutPlatform::Mac);
    let font = office_arial_path();
    let faces = [FaceSpec {
        family: "Arial",
        weight: 400,
        path: std::path::Path::new(&font),
    }];
    for (directory, name) in [
        ("mac-probes-20261019", "word-mac-probe-floating-order"),
        ("mac-probes-20261019", "word-mac-probe-float-lookahead"),
        (
            "mac-floating-horizontal-20261030",
            "word-mac-probe-floating-horizontal-14",
        ),
        (
            "mac-floating-horizontal-20261030",
            "word-mac-probe-floating-horizontal-15",
        ),
    ] {
        let bytes = std::fs::read(repo_path(&format!("public/fixtures/{name}.docx"))).unwrap();
        let reference: Value = serde_json::from_slice(
            &std::fs::read(repo_path(&format!(
                "tests/word-oracle/{directory}/{name}.json"
            )))
            .unwrap(),
        )
        .unwrap();
        assert_word_source_hash(name, &reference["docx_sha256"], &sha256(&bytes));
        let doc = NativeDocument::open(&bytes, 816.0, 1056.0, &faces).unwrap();
        compare(
            &word_layout(&reference),
            &spatial_order(&capture_coordinates(&doc)),
            WORD_TOLERANCE_PT,
        )
        .unwrap_or_else(|error| panic!("{name}: {error}"));
    }
}

/// A present styles part can still omit the document's run defaults.
#[test]
#[ignore = "requires JADE_OFFICE_YU_MINCHO pointing to the captured Office font"]
fn omitted_run_defaults_match_word_with_office_yu_mincho() {
    set_word_layout_platform(WordLayoutPlatform::Mac);
    let font = std::env::var("JADE_OFFICE_YU_MINCHO").expect("set JADE_OFFICE_YU_MINCHO");
    assert_eq!(
        sha256(&std::fs::read(&font).unwrap()),
        "926c1f98c3c603656222e0122c6bdabe17817d1c284a69abd4c337276dde9233"
    );
    let path = std::path::Path::new(&font);
    let faces = ["Yu Mincho", "游明朝"].map(|family| FaceSpec {
        family,
        weight: 400,
        path,
    });
    // `tabs` already matched Word before the fallback: preserve that control
    // as well as fixing the document whose styles omit all run defaults.
    for (name, source_sha, reference_sha) in [
        (
            "note-styles-creation",
            "edcbc843e8b1e22877ed8fba38c84343b1bcc5fa0b613f21268598b90ab1ea6d",
            "096b4778beba8d6e7f54b1ac0d604ed31984d5653e5e591191bd60479b86b090",
        ),
        (
            "tabs",
            "4b2ab628789bfb0502aa779951fe4f94358a782b5e8f1fdf9b2e8d90deb358de",
            "7d5c33c18011b760035067b2e0a679d72ae22f2c25e35aa86b3cf91e6dd86e09",
        ),
    ] {
        let source = std::fs::read(repo_path(&format!("public/fixtures/{name}.docx"))).unwrap();
        assert_eq!(sha256(&source), source_sha, "{name}");
        let reference = std::fs::read(repo_path(&format!(
            "tests/word-oracle/mac-glyph-corpus-20261019/{name}.json"
        )))
        .unwrap();
        assert_eq!(sha256(&reference), reference_sha, "{name}");
        let reference: Value = serde_json::from_slice(&reference).unwrap();
        let mut doc = NativeDocument::open(&source, 816.0, 1056.0, &faces).unwrap();
        doc.set_revision_display(false, false, Default::default())
            .unwrap();
        doc.set_formatting_marks(false).unwrap();
        // Full capture includes painted tab leaders as well as body glyphs.
        let snapshot = doc.capture_full_layout_debug().unwrap();
        assert!(snapshot.complete, "{name}: incomplete layout capture");
        assert!(snapshot.known_uncaptured_stories.is_empty(), "{name}");
        let mut glyphs = Vec::new();
        for (page, line) in snapshot
            .body_lines
            .into_iter()
            .map(|line| (line.page, line))
            .chain(
                snapshot
                    .auxiliary_lines
                    .into_iter()
                    .map(|entry| (entry.page, entry.line)),
            )
        {
            for fragment in line.fragments {
                for glyph in fragment.glyphs {
                    if glyph.text.is_empty() || glyph.text.chars().all(char::is_control) {
                        continue;
                    }
                    glyphs.push(json!([
                        page + 1,
                        glyph.text,
                        (fragment.x + glyph.x - 2.0 * line.report_x_offset) * 0.75,
                        fragment.baseline * 0.75
                    ]));
                }
            }
        }
        let coordinates = json!({"page_count": snapshot.page_count, "glyphs": glyphs});
        compare(
            &word_layout(&reference),
            &spatial_order(&coordinates),
            WORD_TOLERANCE_PT,
        )
        .unwrap_or_else(|error| panic!("{name}: {error}"));
    }
}

/// Local opt-in parity check for the spaces beside inline pictures, in the
/// Yu Mincho Word for Mac ships (`Contents/Resources/DFonts/yumin.ttf`).
#[test]
#[ignore = "requires JADE_OFFICE_YU_MINCHO pointing to the captured Office font"]
fn object_spaces_match_word_with_office_yu_mincho() {
    set_word_layout_platform(WordLayoutPlatform::Mac);
    let font = std::env::var("JADE_OFFICE_YU_MINCHO")
        .expect("set JADE_OFFICE_YU_MINCHO to Office Yu Mincho yumin.ttf");
    assert_eq!(
        sha256(&std::fs::read(&font).unwrap()),
        "926c1f98c3c603656222e0122c6bdabe17817d1c284a69abd4c337276dde9233",
        "font differs from the Word capture; remeasure rather than fitting coordinates"
    );
    let path = std::path::Path::new(&font);
    let faces = ["Yu Mincho", "游明朝"].map(|family| FaceSpec {
        family,
        weight: 400,
        path,
    });
    for (directory, name) in [
        ("mac-probes-20261019", "word-mac-probe-object-spaces"),
        (
            "mac-probes-20261030",
            "word-mac-probe-object-space-runs-balanced",
        ),
        (
            "mac-probes-20261030",
            "word-mac-probe-object-space-runs-unbalanced",
        ),
    ] {
        let bytes = std::fs::read(repo_path(&format!("public/fixtures/{name}.docx"))).unwrap();
        let reference: Value = serde_json::from_slice(
            &std::fs::read(repo_path(&format!(
                "tests/word-oracle/{directory}/{name}.json"
            )))
            .unwrap(),
        )
        .unwrap();
        assert_word_source_hash(name, &reference["docx_sha256"], &sha256(&bytes));
        let doc = NativeDocument::open(&bytes, 816.0, 1056.0, &faces).unwrap();
        compare(
            &word_layout(&reference),
            &spatial_order(&capture_coordinates(&doc)),
            WORD_TOLERANCE_PT,
        )
        .unwrap_or_else(|error| panic!("{name}: {error}"));
    }
}

#[test]
#[ignore = "requires JADE_OFFICE_YU_MINCHO pointing to the captured Office font"]
fn nested_autofit_word_matches_word_with_office_yu_mincho() {
    set_word_layout_platform(WordLayoutPlatform::Mac);
    let font = std::env::var("JADE_OFFICE_YU_MINCHO").expect("set JADE_OFFICE_YU_MINCHO");
    assert_eq!(
        sha256(&std::fs::read(&font).unwrap()),
        "926c1f98c3c603656222e0122c6bdabe17817d1c284a69abd4c337276dde9233",
        "font differs from the frozen Word capture"
    );
    let path = std::path::Path::new(&font);
    let faces = ["Yu Mincho", "游明朝"].map(|family| FaceSpec {
        family,
        weight: 400,
        path,
    });
    let bytes = std::fs::read(repo_path("public/fixtures/table-nested.docx")).unwrap();
    let reference: Value = serde_json::from_slice(
        &std::fs::read(repo_path(
            "tests/word-oracle/mac-glyph-corpus-20261019/table-nested.json",
        ))
        .unwrap(),
    )
    .unwrap();
    assert_word_source_hash("table-nested", &reference["docx_sha256"], &sha256(&bytes));
    let doc = NativeDocument::open(&bytes, 816.0, 1056.0, &faces).unwrap();
    compare(
        &word_layout(&reference),
        &spatial_order(&capture_coordinates(&doc)),
        WORD_TOLERANCE_PT,
    )
    .unwrap();
}

/// `yokohama_table`'s third column, past the page edge, wraps where Word for
/// Mac does only when a glyph's ink past its advance is left out of the fit:
/// its first line keeps a `よ` whose advance ends 0.63pt inside the cell.
/// `JADE_OFFICE_MS_GOTHIC` is the collection Word for Mac ships
/// (`Contents/Resources/DFonts/msgothic.ttc`), whose third face is MS PGothic.
#[test]
#[ignore = "requires JADE_OFFICE_MS_GOTHIC pointing to the captured Office font"]
fn wide_table_wraps_like_word_with_office_ms_pgothic() {
    set_word_layout_platform(WordLayoutPlatform::Mac);
    let font = std::env::var("JADE_OFFICE_MS_GOTHIC")
        .expect("set JADE_OFFICE_MS_GOTHIC to Office MS Gothic msgothic.ttc");
    assert_eq!(
        sha256(&std::fs::read(&font).unwrap()),
        "dc68e70dce920b8fc279e56ee86a67950d192d02506515f848dd4d0d12e1bde9",
        "font differs from the Word capture; remeasure rather than fitting coordinates"
    );
    let faces = ["MS PGothic", "ＭＳ Ｐゴシック"].map(|family| FontFace {
        family: family.to_owned(),
        weight: 400,
        italic: false,
        path: std::path::PathBuf::from(&font),
        index: 2,
    });
    let bytes = std::fs::read(repo_path("public/fixtures/yokohama_table.docx")).unwrap();
    let reference: Value = serde_json::from_slice(
        &std::fs::read(repo_path(
            "tests/word-oracle/mac-glyph-corpus-20261019/yokohama_table.json",
        ))
        .unwrap(),
    )
    .unwrap();
    assert_word_source_hash("yokohama_table", &reference["docx_sha256"], &sha256(&bytes));
    let doc = NativeDocument::open_with_font_faces(&bytes, 816.0, 1056.0, &faces).unwrap();
    compare(
        &word_layout(&reference),
        &spatial_order(&capture_coordinates(&doc)),
        WORD_TOLERANCE_PT,
    )
    .unwrap();
}

/// Freeze the painted stories that the legacy body-selection capture omits.
/// These bundled-font coordinates are regression evidence, not Word agreement.
#[test]
fn mac_numbering_and_ruby_coordinates() {
    const SNAPSHOT: &str = "tests/word-oracle/mac-native-auxiliary-coordinates.json";
    const PROBES: &[(&str, &str, usize)] = &[
        ("word-mac-probe-numbering-label", "numbering", 9),
        ("word-mac-probe-numbering-label-faces", "numbering", 5),
        ("word-mac-probe-ruby-grid", "ruby", 15),
        ("word-mac-probe-ruby-nogrid", "ruby", 15),
        ("word-mac-probe-ruby-wide-grid", "ruby", 20),
        ("word-mac-probe-ruby-wide-nogrid", "ruby", 20),
    ];
    let mut fixtures = serde_json::Map::new();
    for &(name, story, count) in PROBES {
        let bytes = std::fs::read(repo_path(&format!("public/fixtures/{name}.docx"))).unwrap();
        let reference_bytes = std::fs::read(repo_path(&format!(
            "tests/word-oracle/mac-probes-16114/{name}.json"
        )))
        .unwrap();
        let reference: Value = serde_json::from_slice(&reference_bytes).unwrap();
        assert_word_source_hash(name, &reference["docx_sha256"], &sha256(&bytes));
        let mut doc = open_with_bundled_faces(&bytes);
        let before = capture_coordinates(&doc);
        let snapshot = doc.capture_full_layout_debug().unwrap();
        assert!(snapshot.complete, "{name}: incomplete layout");
        assert!(
            snapshot.known_uncaptured_stories.is_empty(),
            "{name}: uncaptured stories {:?}",
            snapshot.known_uncaptured_stories
        );
        assert!(
            snapshot.source_surface_indices_complete,
            "{name}: incomplete source indices"
        );
        assert!(
            snapshot.text_box_source_inventory_complete,
            "{name}: incomplete text-box inventory"
        );
        assert_eq!(
            snapshot.auxiliary_lines.len(),
            count,
            "{name}: painted label/guide count"
        );
        let mut glyphs = Vec::new();
        for entry in &snapshot.auxiliary_lines {
            assert_eq!(entry.story, story, "{name}: unexpected story");
            let line = &entry.line;
            assert_eq!(entry.page, line.page, "{name}: inconsistent page");
            assert!(!line.text.is_empty(), "{name}: empty label/guide");
            for fragment in &line.fragments {
                for glyph in &fragment.glyphs {
                    if glyph.text.is_empty() || glyph.text.chars().all(char::is_control) {
                        continue;
                    }
                    let x = (fragment.x + glyph.x - 2.0 * line.report_x_offset) * 0.75;
                    let y = fragment.baseline * 0.75;
                    assert!(
                        x.is_finite() && y.is_finite(),
                        "{name}: non-finite coordinate"
                    );
                    glyphs.push(json!([entry.page + 1, glyph.text, x, y]));
                }
            }
        }
        assert!(!glyphs.is_empty(), "{name}: empty painted capture");
        // Diagnostics must preserve the editable body's coordinates and repeat
        // every guide/label even after warming the renderer's paragraph cache.
        assert!(
            compare(&before, &capture_coordinates(&doc), SNAPSHOT_TOLERANCE_PT).is_ok(),
            "{name}: diagnostic capture changed body coordinates"
        );
        let repeated = doc.capture_full_layout_debug().unwrap();
        assert_eq!(
            serde_json::to_value(&snapshot).unwrap(),
            serde_json::to_value(&repeated).unwrap(),
            "{name}: repeated full capture differs"
        );
        fixtures.insert(name.to_owned(), json!({
            "docx_sha256": sha256(&bytes), "word_reference_sha256": sha256(&reference_bytes), "story": story,
            "layout": {"page_count": snapshot.page_count, "glyphs": glyphs}
        }));
    }
    let mut fonts = serde_json::Map::new();
    for weight in ["Regular", "Bold"] {
        let path = format!("fonts/Noto_Sans_JP/static/NotoSansJP-{weight}.ttf");
        fonts.insert(
            path.clone(),
            json!(sha256(&std::fs::read(repo_path(&path)).unwrap())),
        );
    }
    let actual = json!({"schema": 1, "fonts": fonts, "fixtures": fixtures});
    if std::env::var("JADE_UPDATE_WORD_MAC_AUXILIARY_SNAPSHOT").as_deref() == Ok("1") {
        assert!(
            std::env::var_os("CI").is_none(),
            "snapshot updates forbidden in CI"
        );
        std::fs::write(
            repo_path(SNAPSHOT),
            serde_json::to_string(&actual).unwrap() + "\n",
        )
        .unwrap();
        return;
    }
    let expected: Value =
        serde_json::from_slice(&std::fs::read(repo_path(SNAPSHOT)).unwrap()).unwrap();
    assert_eq!(expected["schema"], actual["schema"]);
    assert_eq!(expected["fonts"], actual["fonts"], "font identity changed");
    let expected_fixtures = expected["fixtures"].as_object().unwrap();
    let actual_fixtures = actual["fixtures"].as_object().unwrap();
    assert_eq!(
        expected_fixtures.keys().collect::<Vec<_>>(),
        actual_fixtures.keys().collect::<Vec<_>>()
    );
    for (name, actual) in actual_fixtures {
        let expected = &expected_fixtures[name];
        assert_word_source_hash(
            name,
            &expected["docx_sha256"],
            actual["docx_sha256"].as_str().unwrap(),
        );
        for key in ["word_reference_sha256", "story"] {
            assert_eq!(expected[key], actual[key], "{name}: {key} changed");
        }
        compare(
            &expected["layout"],
            &actual["layout"],
            SNAPSHOT_TOLERANCE_PT,
        )
        .unwrap_or_else(|error| panic!("{name}: {error}"));
    }
}

#[test]
fn schema_repair_hashes_do_not_allow_unrelated_or_reversed_changes() {
    use common::word_source_hash_matches;
    let manifest: Value = serde_json::from_str(include_str!(
        "../../../tests/word-oracle/release-corpus.json"
    ))
    .unwrap();
    let row = manifest["fixtures"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["schema_repair_source_sha256"].is_string())
        .unwrap();
    let name = row["fixture"].as_str().unwrap();
    let old = row["schema_repair_source_sha256"].as_str().unwrap();
    let new = row["docx_sha256"].as_str().unwrap();
    assert!(word_source_hash_matches(name, old, new));
    assert!(word_source_hash_matches(name, new, new));
    assert!(!word_source_hash_matches(name, new, old));
    assert!(!word_source_hash_matches("unknown", old, new));
    assert!(!word_source_hash_matches(name, old, &"0".repeat(64)));
    assert!(!word_source_hash_matches(name, "", ""));
}

#[test]
fn schema_repair_preserves_malformed_table_order_mac_layout() {
    let original = include_bytes!("fixtures/word-mac-probe-floating-order-malformed.docx");
    let repaired = std::fs::read(repo_path(
        "public/fixtures/word-mac-probe-floating-order.docx",
    ))
    .unwrap();
    assert!(common::word_source_hash_matches(
        "word-mac-probe-floating-order",
        &sha256(original),
        &sha256(&repaired),
    ));
    compare(&capture(original), &capture(&repaired), 0.01)
        .unwrap_or_else(|error| panic!("schema repair changed captured Mac layout: {error}"));
}
