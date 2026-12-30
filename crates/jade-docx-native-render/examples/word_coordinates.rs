//! Capture the native renderer's unaligned glyph origins in PDF points.
//! Usage: word_coordinates document.docx output.json [mac|windows] [vector.pdf]
//! [--unclipped-tables | --painted-table-headers] [--password-file file]
//! [--fonts-directory directory] [--line-details] [--without-formatting-marks]
//! [--final-view|--original-view] [--without-page-image] [--word-pdf-patterns]
//! [--include-pdf-layout]
use jade_docx_layout::line_metrics::{set_word_layout_platform, WordLayoutPlatform};
use jade_docx_native_render::{
    system_fonts, FontFace, NativeDocument, PdfExportOptions, PdfRenderingMode,
};
use serde_json::json;
use sha2::{Digest, Sha256};
use std::path::PathBuf;

/// The text Word for Windows records for each soft or non-breaking hyphen
/// of the body lines, by line, fragment and glyph index. The body's hyphens
/// are matched in order with those of the main document part; a body that
/// does not show exactly the part's hyphens keeps the model's characters.
fn word_hyphen_records(
    package: &[u8],
    body_lines: &[jade_docx_layout::selection::LayoutLineDebug],
) -> std::collections::HashMap<(usize, usize, usize), &'static str> {
    let mut shown = Vec::new();
    for (line_index, line) in body_lines.iter().enumerate() {
        for (fragment_index, fragment) in line.fragments.iter().enumerate() {
            for (glyph_index, glyph) in fragment.glyphs.iter().enumerate() {
                let mut characters = glyph.text.chars();
                if let (Some(character @ ('\u{ad}' | '\u{2011}')), None) =
                    (characters.next(), characters.next())
                {
                    shown.push((
                        (line.paragraph, glyph.start),
                        character,
                        (line_index, fragment_index, glyph_index),
                    ));
                }
            }
        }
    }
    if shown.is_empty() {
        return Default::default();
    }
    shown.sort_by_key(|&(source_order, ..)| source_order);
    let mut part = String::new();
    let read = zip::ZipArchive::new(std::io::Cursor::new(package))
        .ok()
        .and_then(|mut archive| {
            let mut file = archive.by_name("word/document.xml").ok()?;
            std::io::Read::read_to_string(&mut file, &mut part).ok()
        });
    if read.is_none() {
        return Default::default();
    }
    let sources = jade_docx_native_render::word_hyphen_records::hyphen_sources(&part);
    if sources.len() != shown.len()
        || sources
            .iter()
            .zip(&shown)
            .any(|(source, &(_, character, _))| source.character() != character)
    {
        return Default::default();
    }
    sources
        .iter()
        .zip(shown)
        .map(|(source, (_, _, glyph))| (glyph, source.word_record()))
        .collect()
}

#[cfg(windows)]
fn main() {
    // Nested text-box layout can exceed the default Windows executable stack.
    let worker = std::thread::Builder::new()
        .stack_size(16 * 1024 * 1024)
        .spawn(collect_coordinates)
        .expect("start Windows coordinate renderer");
    if let Err(panic) = worker.join() {
        std::panic::resume_unwind(panic);
    }
}

#[cfg(not(windows))]
fn main() {
    collect_coordinates();
}

fn collect_coordinates() {
    let mut args: Vec<_> = std::env::args().collect();
    let password_file = args
        .iter()
        .position(|arg| arg == "--password-file")
        .map(|index| {
            assert!(index + 1 < args.len(), "--password-file requires a path");
            let file = args.remove(index + 1);
            args.remove(index);
            file
        });
    let fonts_directory = args
        .iter()
        .position(|arg| arg == "--fonts-directory")
        .map(|index| {
            assert!(index + 1 < args.len(), "--fonts-directory requires a path");
            let directory = PathBuf::from(args.remove(index + 1));
            args.remove(index);
            assert!(directory.is_dir(), "font directory does not exist");
            directory
        });
    let line_details = args.iter().any(|arg| arg == "--line-details");
    args.retain(|arg| arg != "--line-details");
    let include_pdf_layout = args.iter().any(|arg| arg == "--include-pdf-layout");
    args.retain(|arg| arg != "--include-pdf-layout");
    let without_formatting_marks = args.iter().any(|arg| arg == "--without-formatting-marks");
    args.retain(|arg| arg != "--without-formatting-marks");
    let final_view = args.iter().any(|arg| arg == "--final-view");
    args.retain(|arg| arg != "--final-view");
    let original_view = args.iter().any(|arg| arg == "--original-view");
    args.retain(|arg| arg != "--original-view");
    assert!(!(final_view && original_view), "choose one revision view");
    let word_pdf_patterns = args.iter().any(|arg| arg == "--word-pdf-patterns");
    args.retain(|arg| arg != "--word-pdf-patterns");
    let without_page_image = args.iter().any(|arg| arg == "--without-page-image");
    args.retain(|arg| arg != "--without-page-image");
    // Keeps the editable format characters Word paints no glyph for.
    let editable_controls = args.iter().any(|arg| arg == "--editable-controls");
    args.retain(|arg| arg != "--editable-controls");
    let unclipped_tables = args.iter().any(|arg| arg == "--unclipped-tables");
    args.retain(|arg| arg != "--unclipped-tables");
    let painted_table_headers = args.iter().any(|arg| arg == "--painted-table-headers");
    args.retain(|arg| arg != "--painted-table-headers");
    assert!(
        !(unclipped_tables && painted_table_headers),
        "choose one table glyph projection"
    );
    assert!(args.len() >= 3, "document.docx output.json [mac|windows]");
    let windows = args.get(3).map(String::as_str) != Some("mac");
    set_word_layout_platform(if windows {
        WordLayoutPlatform::Windows
    } else {
        WordLayoutPlatform::Mac
    });
    let input = std::fs::read(&args[1]).unwrap();
    let input_sha256 = format!("{:x}", Sha256::digest(&input));
    let encrypted = jade_opc::encryption::is_encrypted_package(&input);
    let bytes = if let Some(file) = &password_file {
        assert!(
            encrypted,
            "--password-file requires an encrypted Office package"
        );
        let password = std::fs::read_to_string(file).expect("cannot read password file");
        jade_opc::encryption::decrypt_package(&input, password.trim_end_matches(['\r', '\n']))
            .expect("cannot decrypt Office package")
    } else {
        assert!(
            !encrypted,
            "encrypted Office package requires --password-file"
        );
        input
    };
    let render_input_sha256 = format!("{:x}", Sha256::digest(&bytes));
    // A downloaded CI probe can replay the same repository fonts on the
    // capture machine. Normal CI/local builds retain their existing root.
    let root = std::env::var_os("JADE_WORD_ORACLE_ROOT")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../.."));
    let fallback: Vec<_> = [(400, "Regular"), (700, "Bold")]
        .into_iter()
        .map(|(weight, style)| FontFace {
            family: "Noto Sans JP".into(),
            weight,
            italic: false,
            index: 0,
            path: root.join(format!("fonts/Noto_Sans_JP/static/NotoSansJP-{style}.ttf")),
        })
        .collect();
    let faces = if let Some(directory) = fonts_directory {
        // A replay can use only the fonts embedded in its original Word PDF,
        // independently of which Office fonts the CI host has installed.
        // Keep implicit Word fallbacks as well as DOCX-named aliases.
        let inventory = system_fonts::FontLibrary::in_directories(&[directory]);
        // This executable renders one document. Publish the same private
        // inventory to the Windows printer's file fallback as to Skia.
        let library = if windows {
            inventory
                .initialize_for_process()
                .expect("initialize isolated printer fonts")
        } else {
            &inventory
        };
        let families = system_fonts::word_families(&bytes);
        let (reference_faces, _) = library.reference_faces_for(families.iter().map(String::as_str));
        assert!(
            !reference_faces.is_empty(),
            "no usable fonts in reference directory"
        );
        fallback.into_iter().chain(reference_faces).collect()
    } else {
        system_fonts::word_document_faces(&bytes, &fallback)
    };
    let mut doc = NativeDocument::open_with_font_faces(&bytes, 816.0, 1056.0, &faces).unwrap();
    if final_view || original_view {
        doc.set_revision_display(false, original_view, Default::default())
            .unwrap();
    }
    if without_formatting_marks {
        doc.set_formatting_marks(false).unwrap();
    }
    let snapshot = if unclipped_tables {
        doc.capture_full_layout_debug_unclipped_tables().unwrap()
    } else if painted_table_headers {
        doc.capture_full_layout_debug_painted_table_headers()
            .unwrap()
    } else {
        doc.capture_full_layout_debug().unwrap()
    };
    let project =
        |snapshot| project_glyphs(snapshot, &bytes, windows, editable_controls, line_details);
    let mut result = project(snapshot);
    result["input_sha256"] = json!(input_sha256);
    result["render_input_sha256"] = json!(render_input_sha256);
    result["password_provided"] = json!(password_file.is_some());
    result["table_glyph_projection"] = json!(if unclipped_tables {
        "unclipped"
    } else if painted_table_headers {
        "painted-headers"
    } else {
        "visible"
    });
    result["fonts"] = json!(faces.iter().map(|f| json!({"family": f.family, "path": f.path, "index": f.index, "weight": f.weight, "italic": f.italic})).collect::<Vec<_>>());
    if include_pdf_layout {
        assert!(
            !painted_table_headers && !word_pdf_patterns,
            "incompatible PDF capture options"
        );
        result["pdf_layout"] = project(doc.capture_pdf_layout_debug(unclipped_tables).unwrap());
    }
    std::fs::write(&args[2], serde_json::to_vec_pretty(&result).unwrap()).unwrap();
    if let Some(pdf_path) = args.get(4) {
        let options = PdfExportOptions {
            rendering: PdfRenderingMode::Vector,
            ..Default::default()
        };
        let pdf = if word_pdf_patterns {
            doc.export_pdf_with_options(options)
        } else {
            doc.export_pdf_for_word_print_comparison(options)
        }
        .unwrap();
        std::fs::write(pdf_path, pdf).unwrap();
    }
    if !without_page_image {
        if let Some((pixels, width, height)) = doc.page_pixels(0) {
            image::save_buffer(
                PathBuf::from(&args[2]).with_extension("png"),
                &pixels,
                width as u32,
                height as u32,
                image::ColorType::Rgba8,
            )
            .unwrap();
        }
    }
}

fn project_glyphs(
    snapshot: jade_docx_editor::canvas_renderer::FullLayoutDebugSnapshot,
    bytes: &[u8],
    windows: bool,
    editable_controls: bool,
    line_details: bool,
) -> serde_json::Value {
    assert!(snapshot.complete, "incomplete glyph capture");
    let mut lines = snapshot.body_lines;
    let hyphen_records = if windows {
        word_hyphen_records(bytes, &lines)
    } else {
        Default::default()
    };
    // Drawings turn and flip the text in them.
    let body_line_count = lines.len();
    let auxiliary_lines = snapshot.auxiliary_lines;
    lines.extend(auxiliary_lines.iter().map(|entry| {
        let mut line = entry.line.clone();
        line.page = entry.page;
        line
    }));
    let detailed_lines = line_details.then(|| serde_json::to_value(&lines).unwrap());
    let mut glyphs = Vec::new();
    // Indices of the glyphs whose baseline a drawing turned.
    let mut turned_glyphs = Vec::new();
    // Indices of the glyphs whose box a table cell cuts: whether their ink
    // shows is not known here.
    let mut cut_glyphs = Vec::new();
    for (line_index, line) in lines.into_iter().enumerate() {
        for (fragment_index, fragment) in line.fragments.into_iter().enumerate() {
            for (glyph_index, mut glyph) in fragment.glyphs.into_iter().enumerate() {
                if glyph.text.is_empty() || glyph.text.chars().all(char::is_control) {
                    continue;
                }
                if let Some(record) = hyphen_records.get(&(line_index, fragment_index, glyph_index))
                {
                    if glyph.width > 0.0 {
                        glyph.text = (*record).to_owned();
                    }
                }
                // Word for Windows paints no glyph for a zero-width space
                // or for an optional hyphen its line does not break at: its
                // EMF holds none.
                if windows
                    && !editable_controls
                    && (glyph.text == "\u{200b}" || glyph.text == "\u{ad}" && glyph.width <= 0.0)
                {
                    continue;
                }
                let origin = (
                    fragment.x + glyph.x - 2.0 * line.report_x_offset,
                    fragment.baseline,
                );
                let story = line_index
                    .checked_sub(body_line_count)
                    .map(|index| &auxiliary_lines[index]);
                // A cell cuts off what of a drawing reaches past it.
                let (painted, whole) = story.map_or((true, true), |story| {
                    story.paints_between(origin.0, origin.0 + glyph.width.max(0.0))
                });
                if !painted {
                    continue;
                }
                if !whole {
                    cut_glyphs.push(glyphs.len());
                }
                let (x, y) = story.map_or(origin, |story| story.painted_point(origin.0, origin.1));
                if story
                    .and_then(|story| story.transform)
                    .is_some_and(|[a, b, ..]| b.abs() > 1e-6 || a < 0.0)
                {
                    turned_glyphs.push(glyphs.len());
                }
                glyphs.push(json!([line.page + 1, glyph.text, x * 0.75, y * 0.75]));
            }
        }
    }
    // Word's EMF and PDF hold the hyphens its automatic hyphenation adds.
    glyphs.extend(snapshot.line_hyphens.iter().map(|hyphen| {
        json!([
            hyphen.page + 1,
            "-",
            hyphen.x * 0.75,
            hyphen.baseline * 0.75
        ])
    }));
    let mut result = json!({"page_count": snapshot.page_count, "glyphs": glyphs, "turned_glyphs": turned_glyphs, "cut_glyphs": cut_glyphs});
    if let Some(lines) = detailed_lines {
        result["line_details"] = lines;
    }
    result
}
