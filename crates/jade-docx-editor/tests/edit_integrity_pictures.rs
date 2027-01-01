#[path = "../../jade-docx-headless-editor/tests/support/package_integrity.rs"]
mod package_integrity;
// Picture and shape edits — in the body and in header/footer stories — driven
// through edit → save → reopen, with the saved package checked independently
// of the reader and the edited model's layout compared to the reopened one's.
use base64::Engine;
use futures::executor::block_on;
use jade_docx_editor::commands::delete_object::DeleteObjectCommand;
use jade_docx_editor::commands::format_image::{
    FormatImageCommand, ImageFormatSpec, ImageLayoutPreset,
};
use jade_docx_editor::commands::format_text_box::{FormatTextBoxCommand, TextBoxFormatSpec};
use jade_docx_editor::commands::insert_image::InsertImageCommand;
use jade_docx_editor::commands::paste_object::PasteObjectCommand;
use jade_docx_editor::commands::replace_image::ReplaceImageCommand;
use jade_docx_editor::commands::snapshot_edit::SnapshotEditCommand;
use jade_docx_editor::commands::{Command, CommandContext, CommandExecutor};
use jade_docx_editor::document::{
    Document, ImageCrop, ImagePosition, RunImage, RunImageKind, WrapMode,
};
use jade_docx_editor::headless_api::apply_headless_commands_with_executor_to_document;
use jade_docx_editor::word_document::{FloatingObjectKind, FloatingObjectTarget, WordDocument};
use jade_docx_editor::Options;
use jade_docx_headless_api::HeadlessShapeKind;
use jade_docx_headless_api::{HeadlessCommand, HeadlessEditRequest};
use jade_selection::{SelectionRange, TextPosition};
use proptest::prelude::*;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::{Cursor, Read, Write};

const W: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
const MC: &str = "http://schemas.openxmlformats.org/markup-compatibility/2006";
const WP: &str = "http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing";
const A: &str = "http://schemas.openxmlformats.org/drawingml/2006/main";
const PIC: &str = "http://schemas.openxmlformats.org/drawingml/2006/picture";
const R: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
const REL: &str = "http://schemas.openxmlformats.org/package/2006/relationships";
const CT: &str = "http://schemas.openxmlformats.org/package/2006/content-types";
const EMU_PER_PX: i64 = 9525;

const PNG_RED_1X1: &str =
    "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAIAAACQd1PeAAAADElEQVR4nGP4z8AAAAMBAQDJ/pLvAAAAAElFTkSuQmCC";
const PNG_BLUE_3X2: &str = "iVBORw0KGgoAAAANSUhEUgAAAAMAAAACCAIAAAASFvFNAAAAD0lEQVR4nGNgaPgPRXAWAFPeCPtx0iu3AAAAAElFTkSuQmCC";
const PNG_GREEN_2X4: &str = "iVBORw0KGgoAAAANSUhEUgAAAAIAAAAECAIAAAArjXluAAAAEElEQVR4nGPgOsEFRAzYKABgXAbht7SrjAAAAABJRU5ErkJggg==";

fn png(base64: &str) -> Vec<u8> {
    base64::engine::general_purpose::STANDARD
        .decode(base64)
        .unwrap()
}

/// Picture payloads the editor accepts, with the MIME type to insert them as.
fn payload(kind: u8) -> (Vec<u8>, &'static str) {
    match kind % 5 {
        0 => (png(PNG_RED_1X1), "image/png"),
        1 => (png(PNG_BLUE_3X2), "image/png"),
        2 => (png(PNG_GREEN_2X4), "image/png"),
        3 => (
            vec![0xff, 0xd8, 0xff, 0xe0, 0x00, 0x01, 0xff, 0xd9],
            "image/jpeg",
        ),
        _ => (b"GIF89a\x01\x00\x01\x00".to_vec(), "image/gif"),
    }
}

const NAMESPACES: &str = r#"xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" xmlns:wp="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:pic="http://schemas.openxmlformats.org/drawingml/2006/picture""#;

fn graphic(id: u32, embed: &str, cx: i64, cy: i64, xfrm_extra: &str, crop: &str) -> String {
    format!(
        r#"<wp:docPr id="{id}" name="Picture {id}"/><wp:cNvGraphicFramePr><a:graphicFrameLocks noChangeAspect="1"/></wp:cNvGraphicFramePr><a:graphic><a:graphicData uri="http://schemas.openxmlformats.org/drawingml/2006/picture"><pic:pic><pic:nvPicPr><pic:cNvPr id="0" name="image{id}.png"/><pic:cNvPicPr/></pic:nvPicPr><pic:blipFill><a:blip r:embed="{embed}"/>{crop}<a:stretch><a:fillRect/></a:stretch></pic:blipFill><pic:spPr><a:xfrm{xfrm_extra}><a:off x="0" y="0"/><a:ext cx="{cx}" cy="{cy}"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom></pic:spPr></pic:pic></a:graphicData></a:graphic>"#
    )
}

fn inline_picture(id: u32, embed: &str, width_px: i64, height_px: i64) -> String {
    let (cx, cy) = (width_px * EMU_PER_PX, height_px * EMU_PER_PX);
    format!(
        r#"<w:r><w:drawing><wp:inline distT="0" distB="0" distL="0" distR="0"><wp:extent cx="{cx}" cy="{cy}"/><wp:effectExtent l="0" t="0" r="0" b="0"/>{}</wp:inline></w:drawing></w:r>"#,
        graphic(id, embed, cx, cy, "", "")
    )
}

/// A floating picture that is already cropped and rotated, as Word saves one.
fn floating_picture(id: u32, embed: &str, width_px: i64, height_px: i64) -> String {
    let (cx, cy) = (width_px * EMU_PER_PX, height_px * EMU_PER_PX);
    format!(
        r#"<w:r><w:drawing><wp:anchor distT="0" distB="0" distL="114300" distR="114300" simplePos="0" relativeHeight="{}" behindDoc="0" locked="0" layoutInCell="1" allowOverlap="1"><wp:simplePos x="0" y="0"/><wp:positionH relativeFrom="column"><wp:posOffset>{}</wp:posOffset></wp:positionH><wp:positionV relativeFrom="paragraph"><wp:posOffset>{}</wp:posOffset></wp:positionV><wp:extent cx="{cx}" cy="{cy}"/><wp:effectExtent l="0" t="0" r="0" b="0"/><wp:wrapSquare wrapText="bothSides"/>{}</wp:anchor></w:drawing></w:r>"#,
        251_659_264 + id,
        40 * EMU_PER_PX,
        10 * EMU_PER_PX,
        graphic(
            id,
            embed,
            cx,
            cy,
            r#" rot="1800000""#,
            r#"<a:srcRect l="10000" t="5000" r="20000" b="0"/>"#
        )
    )
}

/// Body pictures inline and floating, a header with an inline picture and a
/// footer with a floating one sharing the body's media part.
fn seed() -> Vec<u8> {
    seed_with(true)
}

/// [`seed`], optionally with plain-text header and footer stories: then the
/// body's drawing ids are all the package has.
fn seed_with(story_pictures: bool) -> Vec<u8> {
    let story_picture = |picture: String| {
        if story_pictures {
            picture
        } else {
            String::new()
        }
    };
    let document = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:document {NAMESPACES}><w:body><w:p><w:r><w:t xml:space="preserve">Alpha </w:t></w:r>{}<w:r><w:t xml:space="preserve"> beta 日本</w:t></w:r></w:p><w:p><w:r><w:t>Second paragraph with words to wrap around the floating picture</w:t></w:r></w:p><w:p>{}<w:r><w:t>Third</w:t></w:r></w:p><w:p/><w:p><w:r><w:rPr><w:b/><w:rPrChange w:id="90" w:author="Reviewer" w:date="2026-01-01T00:00:00Z"><w:rPr/></w:rPrChange></w:rPr><w:t>bold</w:t></w:r><w:r><w:ruby><w:rubyPr><w:rubyAlign w:val="center"/><w:hps w:val="10"/><w:hpsRaise w:val="18"/><w:hpsBaseText w:val="21"/><w:lid w:val="ja-JP"/></w:rubyPr><w:rt><w:r><w:t>かん</w:t></w:r></w:rt><w:rubyBase><w:r><w:t>漢字</w:t></w:r></w:rubyBase></w:ruby></w:r><w:r><w:t>tail</w:t></w:r></w:p><w:sectPr><w:headerReference w:type="default" r:id="rIdH1"/><w:footerReference w:type="default" r:id="rIdF1"/><w:pgSz w:w="12240" w:h="15840"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440" w:header="720" w:footer="720" w:gutter="0"/></w:sectPr></w:body></w:document>"#,
        inline_picture(1, "rIdImg1", 48, 32),
        floating_picture(2, "rIdImg2", 60, 40),
    );
    let header = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:hdr {NAMESPACES}><w:p><w:r><w:t xml:space="preserve">Header </w:t></w:r>{}</w:p></w:hdr>"#,
        story_picture(inline_picture(3, "rIdHImg", 20, 20))
    );
    let footer = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:ftr {NAMESPACES}><w:p>{}<w:r><w:t>Footer</w:t></w:r></w:p></w:ftr>"#,
        story_picture(floating_picture(4, "rIdFImg", 24, 16))
    );
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let files: Vec<(&str, Vec<u8>)> = vec![
        (
            "[Content_Types].xml",
            br#"<?xml version="1.0" encoding="UTF-8"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Default Extension="png" ContentType="image/png"/><Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/><Override PartName="/word/styles.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.styles+xml"/><Override PartName="/word/header1.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.header+xml"/><Override PartName="/word/footer1.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.footer+xml"/></Types>"#.to_vec(),
        ),
        (
            "_rels/.rels",
            br#"<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/></Relationships>"#.to_vec(),
        ),
        ("word/document.xml", document.into_bytes()),
        (
            "word/_rels/document.xml.rels",
            br#"<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rIdS" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles" Target="styles.xml"/><Relationship Id="rIdH1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/header" Target="header1.xml"/><Relationship Id="rIdF1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/footer" Target="footer1.xml"/><Relationship Id="rIdImg1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/image" Target="media/image1.png"/><Relationship Id="rIdImg2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/image" Target="media/image2.png"/></Relationships>"#.to_vec(),
        ),
        (
            "word/styles.xml",
            br#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:docDefaults><w:rPrDefault><w:rPr><w:rFonts w:ascii="Calibri" w:hAnsi="Calibri" w:eastAsia="Calibri" w:cs="Calibri"/><w:sz w:val="22"/><w:szCs w:val="22"/><w:lang w:val="en-US"/></w:rPr></w:rPrDefault><w:pPrDefault/></w:docDefaults><w:style w:type="paragraph" w:default="1" w:styleId="Normal"><w:name w:val="Normal"/></w:style></w:styles>"#.to_vec(),
        ),
        ("word/header1.xml", header.into_bytes()),
        (
            "word/_rels/header1.xml.rels",
            br#"<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rIdHImg" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/image" Target="media/image3.png"/></Relationships>"#.to_vec(),
        ),
        ("word/footer1.xml", footer.into_bytes()),
        (
            "word/_rels/footer1.xml.rels",
            br#"<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rIdFImg" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/image" Target="media/image1.png"/></Relationships>"#.to_vec(),
        ),
        ("word/media/image1.png", png(PNG_RED_1X1)),
        ("word/media/image2.png", png(PNG_BLUE_3X2)),
        ("word/media/image3.png", png(PNG_GREEN_2X4)),
    ];
    for (name, content) in files {
        zip.start_file(name, zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.write_all(&content).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

/// Word for Mac's file with pictures in its header and footer stories, whose
/// `wp:docPr` ids each part numbers from 1: the same ids in both.
const WORD_MAC_STORY_PICTURES: &[u8] = include_bytes!(
    "../../../tests/word-oracle/mac-elsa-synthetic/story-inline-picture-metrics-mac/source.docx"
);
const WORD_MAC_HEADER_FOOTER_EDGES: &[u8] = include_bytes!(
    "../../../tests/word-oracle/mac-elsa-synthetic/header-footer-edge-cases-mac/source.docx"
);

fn load(bytes: &[u8]) -> WordDocument {
    block_on(WordDocument::load(bytes, &Options::default())).expect("open DOCX")
}

// ---------------------------------------------------------------------------
// Independent package checks
// ---------------------------------------------------------------------------

fn package_files(bytes: &[u8]) -> BTreeMap<String, Vec<u8>> {
    let mut archive = zip::ZipArchive::new(Cursor::new(bytes)).expect("valid ZIP");
    (0..archive.len())
        .filter_map(|index| {
            let mut file = archive.by_index(index).unwrap();
            if file.is_dir() {
                return None;
            }
            let mut data = Vec::new();
            file.read_to_end(&mut data).unwrap();
            Some((file.name().unwrap().into_owned(), data))
        })
        .collect()
}

fn relationships_path(part: &str) -> String {
    match part.rsplit_once('/') {
        Some((dir, file)) => format!("{dir}/_rels/{file}.rels"),
        None => format!("_rels/{part}.rels"),
    }
}

fn resolve(source: &str, target: &str) -> String {
    let mut path: Vec<&str> = if target.starts_with('/') {
        Vec::new()
    } else {
        source
            .rsplit_once('/')
            .map_or(Vec::new(), |(dir, _)| dir.split('/').collect())
    };
    for segment in target.split('/') {
        match segment {
            "" | "." => {}
            ".." => {
                path.pop();
            }
            _ => path.push(segment),
        }
    }
    path.join("/")
}

fn is_story_part(name: &str) -> bool {
    name == "word/document.xml"
        || (name.starts_with("word/header") && name.ends_with(".xml"))
        || (name.starts_with("word/footer") && name.ends_with(".xml"))
        || name == "word/footnotes.xml"
        || name == "word/endnotes.xml"
        || name == "word/comments.xml"
}

fn emu(node: roxmltree::Node, name: &str) -> i64 {
    node.attribute(name)
        .unwrap_or_else(|| panic!("{} without {name}", node.tag_name().name()))
        .parse()
        .unwrap()
}

/// What the saved package says about its drawings, beyond the shared OPC
/// graph checks: picture links resolve to image parts with image content
/// types, inline and floating frames are complete, a picture's frame and
/// transform agree in size, and a picture run carries no formatting that
/// belongs to text alone.
///
/// `wp:docPr` ids: Word numbers drawings per part — Word for Mac repeats ids
/// between a header and a footer — so they must be unique within each part
/// (an `mc:AlternateContent` Fallback shares its Choice's), and a drawing
/// the editor adds must not repeat an id anywhere: no id may be used by more
/// parts' drawings than `seed` (ids → drawings across parts) had.
/// Returns how many picture parts no relationship points at.
fn assert_picture_package(bytes: &[u8], seed: &HashMap<u32, usize>) -> usize {
    package_integrity::assert_valid_package(bytes);
    let files = package_files(bytes);
    let types_xml = std::str::from_utf8(&files["[Content_Types].xml"]).unwrap();
    let types = roxmltree::Document::parse(types_xml).unwrap();
    let content_type = |part: &str| -> Option<String> {
        let overridden = types.root_element().children().find(|node| {
            node.has_tag_name((CT, "Override"))
                && node.attribute("PartName") == Some(&format!("/{part}"))
        });
        overridden
            .or_else(|| {
                let extension = part.rsplit_once('.')?.1;
                types.root_element().children().find(|node| {
                    node.has_tag_name((CT, "Default"))
                        && node
                            .attribute("Extension")
                            .is_some_and(|value| value.eq_ignore_ascii_case(extension))
                })
            })
            .and_then(|node| node.attribute("ContentType"))
            .map(str::to_string)
    };

    let mut referenced_media = HashSet::new();
    for (name, data) in files.iter().filter(|(name, _)| is_story_part(name)) {
        let xml = std::str::from_utf8(data).unwrap();
        let parsed = roxmltree::Document::parse(xml).unwrap();
        let rels: HashMap<String, (String, String)> = files
            .get(&relationships_path(name))
            .map(|rels| {
                let rels = std::str::from_utf8(rels).unwrap();
                roxmltree::Document::parse(rels)
                    .unwrap()
                    .descendants()
                    .filter(|node| node.has_tag_name((REL, "Relationship")))
                    .filter(|node| node.attribute("TargetMode") != Some("External"))
                    .map(|node| {
                        (
                            node.attribute("Id").unwrap().to_string(),
                            (
                                node.attribute("Type").unwrap().to_string(),
                                resolve(name, node.attribute("Target").unwrap()),
                            ),
                        )
                    })
                    .collect()
            })
            .unwrap_or_default();
        for blip in parsed.descendants().filter(|n| n.has_tag_name((A, "blip"))) {
            let Some(embed) = blip.attribute((R, "embed")) else {
                continue;
            };
            let (kind, target) = rels
                .get(embed)
                .unwrap_or_else(|| panic!("{name}: r:embed {embed} has no relationship"));
            assert!(
                kind.ends_with("/image"),
                "{name}: r:embed {embed} is a {kind} relationship"
            );
            assert!(
                files.contains_key(target),
                "{name}: {embed} → missing {target}"
            );
            let declared = content_type(target)
                .unwrap_or_else(|| panic!("{target} has no declared content type"));
            assert!(
                declared.starts_with("image/"),
                "{target} is declared {declared}"
            );
            referenced_media.insert(target.clone());
        }
        let mut in_part = HashSet::new();
        for id in part_doc_pr_ids(&parsed) {
            assert!(in_part.insert(id), "wp:docPr id {id} repeats in {name}");
        }
        for run in parsed.descendants().filter(|n| n.has_tag_name((W, "r"))) {
            if run.children().any(|n| n.has_tag_name((W, "drawing"))) {
                assert!(
                    !run.children().any(|n| n.has_tag_name((W, "ruby")))
                        && !run.descendants().any(|n| n.has_tag_name((W, "rPrChange"))),
                    "{name}: a drawing run carries a phonetic guide or a tracked formatting change"
                );
            }
        }
        for frame in parsed
            .descendants()
            .filter(|n| n.has_tag_name((WP, "anchor")) || n.has_tag_name((WP, "inline")))
        {
            let child = |local: &str| frame.children().find(|n| n.has_tag_name((WP, local)));
            let wraps = frame
                .children()
                .filter(|n| {
                    n.tag_name().namespace() == Some(WP) && n.tag_name().name().starts_with("wrap")
                })
                .count();
            if frame.has_tag_name((WP, "anchor")) {
                assert!(
                    child("positionH").is_some() && child("positionV").is_some(),
                    "{name}: wp:anchor without both positions"
                );
                assert_eq!(wraps, 1, "{name}: wp:anchor needs exactly one wrap element");
            } else {
                assert!(
                    child("positionH").is_none() && child("positionV").is_none() && wraps == 0,
                    "{name}: wp:inline carries floating placement"
                );
            }
            let extent = child("extent").expect("wp:extent");
            if let Some(picture) = frame.descendants().find(|n| n.has_tag_name((PIC, "pic"))) {
                if let Some(ext) = picture
                    .descendants()
                    .find(|n| n.has_tag_name((PIC, "spPr")))
                    .and_then(|sp| sp.children().find(|n| n.has_tag_name((A, "xfrm"))))
                    .and_then(|xfrm| xfrm.children().find(|n| n.has_tag_name((A, "ext"))))
                {
                    assert_eq!(
                        (emu(extent, "cx"), emu(extent, "cy")),
                        (emu(ext, "cx"), emu(ext, "cy")),
                        "{name}: wp:extent and a:xfrm/a:ext disagree"
                    );
                }
            }
        }
    }
    for (id, count) in doc_pr_counts(bytes) {
        let allowed = seed.get(&id).copied().unwrap_or(0).max(1);
        assert!(
            count <= allowed,
            "wp:docPr id {id} is used by {count} drawings across parts, {allowed} before editing"
        );
    }
    files
        .keys()
        .filter(|name| name.starts_with("word/media/") && !referenced_media.contains(*name))
        .count()
}

/// A part's `wp:docPr` ids, but for an `mc:AlternateContent` Fallback's,
/// which repeat its Choice's.
fn part_doc_pr_ids(parsed: &roxmltree::Document) -> Vec<u32> {
    parsed
        .descendants()
        .filter(|n| n.has_tag_name((WP, "docPr")))
        .filter(|n| !n.ancestors().any(|a| a.has_tag_name((MC, "Fallback"))))
        .map(|n| n.attribute("id").unwrap().parse().unwrap())
        .collect()
}

/// How many drawings across the stories use each `wp:docPr` id.
fn doc_pr_counts(bytes: &[u8]) -> HashMap<u32, usize> {
    let mut counts = HashMap::new();
    for (_, data) in package_files(bytes)
        .iter()
        .filter(|(name, _)| is_story_part(name))
    {
        let parsed = roxmltree::Document::parse(std::str::from_utf8(data).unwrap()).unwrap();
        for id in part_doc_pr_ids(&parsed) {
            *counts.entry(id).or_insert(0) += 1;
        }
    }
    counts
}

/// Every `wp:effectExtent` on a rotated picture, for the record.
fn rotated_effect_extents(bytes: &[u8]) -> Vec<(String, i64, [String; 4])> {
    let files = package_files(bytes);
    let mut found = Vec::new();
    for (name, data) in files.iter().filter(|(name, _)| is_story_part(name)) {
        let parsed = roxmltree::Document::parse(std::str::from_utf8(data).unwrap()).unwrap();
        for frame in parsed
            .descendants()
            .filter(|n| n.has_tag_name((WP, "anchor")) || n.has_tag_name((WP, "inline")))
        {
            let rotation = frame
                .descendants()
                .find(|n| n.has_tag_name((A, "xfrm")))
                .and_then(|xfrm| xfrm.attribute("rot"))
                .map_or(0, |rot| rot.parse().unwrap());
            if rotation == 0 {
                continue;
            }
            let effect = frame
                .children()
                .find(|n| n.has_tag_name((WP, "effectExtent")));
            let side = |key: &str| {
                effect
                    .and_then(|node| node.attribute(key))
                    .unwrap_or("-")
                    .to_string()
            };
            found.push((
                name.clone(),
                rotation,
                [side("l"), side("t"), side("r"), side("b")],
            ));
        }
    }
    found
}

// ---------------------------------------------------------------------------
// The model's pictures
// ---------------------------------------------------------------------------

fn is_picture(image: &RunImage) -> bool {
    image.chart.is_none() && image.shape_group.is_none() && image.ole_relationship_id.is_none()
}

fn pictures(document: &WordDocument) -> Vec<FloatingObjectTarget> {
    (0..document.paragraph_count())
        .filter_map(|paragraph_index| {
            document
                .paragraph(paragraph_index)
                .map(|paragraph| (paragraph_index, paragraph))
        })
        .flat_map(|(paragraph_index, paragraph)| {
            paragraph
                .runs
                .iter()
                .enumerate()
                .filter(|(_, run)| run.image.as_ref().is_some_and(is_picture))
                .map(move |(run_index, _)| FloatingObjectTarget {
                    paragraph_index,
                    run_index,
                    kind: FloatingObjectKind::Image,
                })
        })
        .collect()
}

fn picture(document: &WordDocument, target: FloatingObjectTarget) -> &RunImage {
    document.paragraph(target.paragraph_index).unwrap().runs[target.run_index]
        .image
        .as_ref()
        .unwrap()
}

fn round(value: f64) -> i64 {
    (value * 1000.0).round() as i64
}

fn position(
    position: &Option<ImagePosition>,
) -> Option<(Option<String>, Option<i64>, Option<String>)> {
    position.as_ref().map(|position| {
        (
            position.relative_from.clone(),
            position.offset_px.map(round),
            position.align.clone(),
        )
    })
}

/// What a picture looks like, in units the package stores exactly.
#[derive(Debug, PartialEq)]
struct PictureState {
    size: (Option<i64>, Option<i64>),
    crop: Option<[i64; 4]>,
    rotation: i64,
    flips: (bool, bool),
    floating: bool,
    wrap: WrapMode,
    behind: bool,
    horizontal: Option<(Option<String>, Option<i64>, Option<String>)>,
    vertical: Option<(Option<String>, Option<i64>, Option<String>)>,
    data: Option<String>,
}

fn picture_state(image: &RunImage) -> PictureState {
    let floating = image.layout.kind == RunImageKind::Floating;
    PictureState {
        size: (image.width_px.map(round), image.height_px.map(round)),
        crop: image
            .crop
            .filter(|crop| *crop != ImageCrop::default())
            .map(|crop| {
                [crop.left, crop.top, crop.right, crop.bottom]
                    .map(|v| (v * 100_000.0).round() as i64)
            }),
        rotation: round(image.layout.rotation_deg.unwrap_or(0.0).rem_euclid(360.0)),
        flips: (image.layout.flip_horizontal, image.layout.flip_vertical),
        floating,
        wrap: if floating {
            image.layout.wrap
        } else {
            WrapMode::None
        },
        behind: floating && image.layout.behind_doc,
        horizontal: if floating {
            position(&image.layout.position_h)
        } else {
            None
        },
        vertical: if floating {
            position(&image.layout.position_v)
        } else {
            None
        },
        data: image.data_uri.clone(),
    }
}

fn picture_states(document: &WordDocument) -> Vec<PictureState> {
    pictures(document)
        .into_iter()
        .map(|target| picture_state(picture(document, target)))
        .collect()
}

fn text_boxes(document: &WordDocument) -> Vec<(usize, usize)> {
    (0..document.paragraph_count())
        .filter(|&index| document.is_body_paragraph_surface(index))
        .flat_map(|index| {
            let count = document.paragraph(index).map_or(0, |p| {
                p.runs.iter().filter(|run| run.text_box.is_some()).count()
            });
            (0..count).map(move |box_index| (index, box_index))
        })
        .collect()
}

fn body_paragraphs(document: &WordDocument) -> Vec<usize> {
    (0..document.paragraph_count())
        .filter(|&index| document.is_body_paragraph_surface(index))
        .collect()
}

// ---------------------------------------------------------------------------
// Layout on the recording painter
// ---------------------------------------------------------------------------

mod layout {
    use jade_docx_editor::canvas_renderer::CanvasRenderer;
    use jade_docx_editor::document::Document;
    use jade_docx_editor::render_host::{CanvasRenderHost, ImageCropMapping};
    use jade_painter::recording::{Op, RecordingPainter};
    use jade_painter::{Painter, TextMetrics};
    use std::cell::RefCell;
    use std::rc::Rc;
    use wasm_bindgen::JsValue;

    /// Every character is 8px wide, so the layout is independent of fonts.
    struct Host {
        painter: RecordingPainter,
        images: Rc<RefCell<Vec<String>>>,
    }

    impl CanvasRenderHost for Host {
        type Painter = RecordingPainter;
        fn painter(&self) -> RecordingPainter {
            self.painter.clone()
        }
        fn draw_image_data_uri(
            &self,
            uri: &str,
            x: f64,
            y: f64,
            width: f64,
            height: f64,
            crop: Option<ImageCropMapping>,
        ) -> bool {
            let crop = crop.map(|c| {
                [
                    c.source_x,
                    c.source_y,
                    c.source_width,
                    c.source_height,
                    c.destination_x,
                    c.destination_y,
                    c.destination_width,
                    c.destination_height,
                ]
                .map(|v| (v * 100.0).round() / 100.0)
            });
            self.images.borrow_mut().push(format!(
                "{} {x:.2} {y:.2} {width:.2} {height:.2} {crop:?}",
                &uri[..uri.len().min(48)]
            ));
            true
        }
        fn supports_deferred_painting(&self) -> bool {
            true
        }
        fn measure_text_width(&self, text: &str) -> Result<f64, JsValue> {
            Ok(self.painter.measure_text_width(text).unwrap_or(0.0))
        }
        fn measure_text_metrics(&self, text: &str) -> Result<TextMetrics, JsValue> {
            let width = self.painter.measure_text_width(text).unwrap_or(0.0);
            Ok(TextMetrics {
                width,
                font_bounding_box_ascent: 11.0,
                font_bounding_box_descent: 3.0,
                actual_bounding_box_ascent: 11.0,
                actual_bounding_box_descent: 3.0,
                actual_bounding_box_left: 0.0,
                actual_bounding_box_right: width,
            })
        }
        fn device_pixel_ratio(&self) -> f64 {
            1.0
        }
        fn update_device_pixel_ratio(&mut self) -> Result<bool, JsValue> {
            Ok(false)
        }
        fn reset_pages(&mut self) -> Result<(), JsValue> {
            Ok(())
        }
        fn configure_base_canvas(
            &mut self,
            _: f64,
            _: f64,
            _: bool,
            _: f64,
        ) -> Result<(), JsValue> {
            Ok(())
        }
        fn clear(&mut self, _: f64, _: bool, _: f64) -> Result<(), JsValue> {
            Ok(())
        }
        fn ensure_pageless_height(&mut self, _: f64, _: f64) -> Result<(), JsValue> {
            Ok(())
        }
        fn start_new_page(&mut self, _: f64, _: f64, _: f64) -> Result<(), JsValue> {
            Ok(())
        }
        fn device_to_css(&self, value: f64) -> f64 {
            value
        }
        fn canvas_css_size(&self) -> (f64, f64) {
            (816.0, 1056.0)
        }
        fn page_count(&self) -> usize {
            1
        }
        fn page_dimensions(&self, _: usize) -> Option<(f64, f64)> {
            Some((816.0, 1056.0))
        }
        fn take_paged_snapshots(&mut self) -> Result<Option<Vec<JsValue>>, JsValue> {
            Ok(None)
        }
        fn take_paged_snapshots_for_pages(
            &mut self,
            _: Option<&[usize]>,
        ) -> Result<Option<Vec<JsValue>>, JsValue> {
            Ok(None)
        }
        fn context(&self) -> &web_sys::CanvasRenderingContext2d {
            unreachable!("the recording host has no canvas")
        }
        fn context_mut(&mut self) -> &mut web_sys::CanvasRenderingContext2d {
            unreachable!("the recording host has no canvas")
        }
        fn create_page_bitmap(&self, _: usize) -> Result<js_sys::Promise, JsValue> {
            unreachable!("the recording host has no page bitmaps")
        }
    }

    /// Rounds every decimal number to 1/1000: a position computed from a
    /// length in pixels and the same length read back from EMUs may differ
    /// in the last bits.
    fn round_numbers(text: &str) -> String {
        let mut out = String::with_capacity(text.len());
        let mut chars = text.char_indices().peekable();
        while let Some((start, ch)) = chars.next() {
            if ch.is_ascii_digit() {
                let mut end = start + 1;
                while let Some(&(index, next)) = chars.peek() {
                    if next.is_ascii_digit() || next == '.' || next == 'e' {
                        end = index + 1;
                        chars.next();
                    } else {
                        break;
                    }
                }
                let number = &text[start..end];
                match number.parse::<f64>() {
                    Ok(value) if number.contains('.') => {
                        out.push_str(&format!("{:.3}", value).replace("-0.000", "0.000"))
                    }
                    _ => out.push_str(number),
                }
            } else {
                out.push(ch);
            }
        }
        out
    }

    /// Everything the renderer drew, page furniture included, as text.
    pub fn record(document: &Document) -> Vec<String> {
        let painter = RecordingPainter::with_width_per_char(8.0);
        let images = Rc::new(RefCell::new(Vec::new()));
        let mut renderer = CanvasRenderer::with_host(
            Box::new(Host {
                painter: painter.clone(),
                images: images.clone(),
            }),
            false,
        )
        .expect("recording renderer");
        let mut options = jade_docx_editor::Options::default();
        options.show_formatting_marks = false;
        options.set_pageless(false);
        renderer.render(document, &options).expect("render");
        // What reaches the page: measurements and settings that repeat the
        // one in force are left out, so painting the same text in one call
        // or two compares equal.
        let mut drawn: Vec<String> = Vec::new();
        let mut settings: Vec<String> = Vec::new();
        for op in painter.ops().iter() {
            let text = round_numbers(&format!("{op:?}"));
            match op {
                Op::MeasureText(_) => continue,
                // An empty state scope leaves the painter exactly as it was.
                Op::Restore if drawn.last().is_some_and(|op| op == "Save") => {
                    drawn.pop();
                    settings.clear();
                    continue;
                }
                Op::Save | Op::Restore => settings.clear(),
                Op::SetFont(_) | Op::SetTextBaseline(_) | Op::SetFillStyle(_) => {
                    let kind = &text[..text.find('(').unwrap_or(text.len())];
                    if settings.contains(&text) {
                        continue;
                    }
                    settings.retain(|setting| !setting.starts_with(kind));
                    settings.push(text.clone());
                }
                _ => {}
            }
            drawn.push(text);
        }
        drawn.extend(images.borrow().iter().cloned());
        drawn
    }
}

fn assert_same_layout(edited: &Document, reopened: &Document, context: &str) {
    let (edited, reopened) = (layout::record(edited), layout::record(reopened));
    if edited != reopened {
        let first = edited
            .iter()
            .zip(&reopened)
            .position(|(a, b)| a != b)
            .unwrap_or(edited.len().min(reopened.len()));
        panic!(
            "{context}: edited and reopened layouts differ at draw {first} of {}/{}:\n  edited:   {:?}\n  reopened: {:?}",
            edited.len(),
            reopened.len(),
            edited.get(first),
            reopened.get(first)
        );
    }
}

// ---------------------------------------------------------------------------
// Operations
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
enum Format {
    Resize(u16, u16),
    Crop(u16, u16, u16, u16),
    ClearCrop,
    Rotate(i16),
    Flip(bool, bool),
    Layout(u8),
    Position(i16, i16),
    Align(u8, u8),
}

#[derive(Debug, Clone)]
enum PictureEdit {
    Insert {
        paragraph: usize,
        /// A rendered UTF-8 offset, wrapped to the paragraph; `usize::MAX`
        /// is its end.
        offset: usize,
        payload: u8,
        width: u16,
        height: u16,
    },
    Replace {
        pick: usize,
        payload: u8,
        size: Option<(u16, u16)>,
    },
    Format(usize, Format),
    Delete(usize),
}

#[derive(Debug, Clone)]
enum Edit {
    Body(PictureEdit),
    Story(&'static str, PictureEdit),
    InsertShape {
        paragraph: usize,
        at_end: bool,
        shape: u8,
        width: u16,
        height: u16,
    },
    DeleteShape(usize),
    Undo,
    Redo,
}

const PRESETS: [ImageLayoutPreset; 7] = [
    ImageLayoutPreset::Inline,
    ImageLayoutPreset::Square,
    ImageLayoutPreset::Tight,
    ImageLayoutPreset::Through,
    ImageLayoutPreset::TopAndBottom,
    ImageLayoutPreset::BehindText,
    ImageLayoutPreset::InFrontOfText,
];

const SHAPES: [HeadlessShapeKind; 5] = [
    HeadlessShapeKind::Rectangle,
    HeadlessShapeKind::Ellipse,
    HeadlessShapeKind::RoundedRectangle,
    HeadlessShapeKind::Triangle,
    HeadlessShapeKind::Line,
];

fn format_spec(format: &Format) -> ImageFormatSpec {
    let mut spec = ImageFormatSpec::default();
    match *format {
        Format::Resize(width, height) => {
            spec.width_px = Some(f64::from(width));
            spec.height_px = Some(f64::from(height));
        }
        Format::Crop(left, top, right, bottom) => {
            // Per mille: exact in DrawingML's 1/1000 percent.
            spec.crop = Some(ImageCrop {
                left: f64::from(left) / 1000.0,
                top: f64::from(top) / 1000.0,
                right: f64::from(right) / 1000.0,
                bottom: f64::from(bottom) / 1000.0,
            });
        }
        Format::ClearCrop => spec.clear_crop = true,
        Format::Rotate(degrees) => spec.rotation_deg = Some(f64::from(degrees)),
        Format::Flip(horizontal, vertical) => {
            spec.flip_horizontal = Some(horizontal);
            spec.flip_vertical = Some(vertical);
        }
        Format::Layout(preset) => spec.layout = Some(PRESETS[preset as usize % PRESETS.len()]),
        Format::Position(x, y) => {
            spec.x = Some(f64::from(x));
            spec.y = Some(f64::from(y));
        }
        Format::Align(horizontal, vertical) => {
            spec.horizontal_align =
                Some(["left", "center", "right"][horizontal as usize % 3].to_string());
            spec.vertical_align =
                Some(["top", "center", "bottom"][vertical as usize % 3].to_string());
        }
    }
    spec
}

fn execute(
    document: &mut WordDocument,
    executor: &mut CommandExecutor,
    selection: &mut Option<SelectionRange>,
    command: Box<dyn Command>,
) -> Result<(), String> {
    let mut context = CommandContext::new(document, selection);
    executor
        .execute(command, &mut context)
        .map_err(|error| error.to_string())
}

/// What a picture edit should leave behind, checked on the reopened model.
enum Expect {
    Nothing,
    Picture(usize, PictureEdit),
}

/// Applies a picture edit; `Ok(None)` when the edit had no picture to act on.
fn apply_picture_edit(
    document: &mut WordDocument,
    executor: &mut CommandExecutor,
    selection: &mut Option<SelectionRange>,
    edit: &PictureEdit,
) -> Result<Expect, String> {
    let targets = pictures(document);
    match edit {
        PictureEdit::Insert {
            paragraph,
            offset,
            payload: kind,
            width,
            height,
        } => {
            let paragraphs = body_paragraphs(document);
            let paragraph = paragraphs[paragraph % paragraphs.len()];
            let length = document.rendered_paragraph_len(paragraph);
            let offset = if *offset == usize::MAX {
                length
            } else {
                offset % (length + 1)
            };
            let range = SelectionRange::collapsed(TextPosition::new(paragraph, offset));
            let (bytes, mime) = payload(*kind);
            *selection = Some(range);
            match execute(
                document,
                executor,
                selection,
                Box::new(InsertImageCommand::new(
                    range,
                    bytes,
                    mime.to_string(),
                    f64::from(*width),
                    f64::from(*height),
                    Some("picture".into()),
                    None,
                )),
            ) {
                // A wrapped offset may fall inside a character.
                Err(error) if error.contains("inside a character") => Ok(Expect::Nothing),
                result => result.map(|()| Expect::Nothing),
            }
        }
        PictureEdit::Replace {
            pick,
            payload: kind,
            size,
        } => {
            if targets.is_empty() {
                return Ok(Expect::Nothing);
            }
            let index = pick % targets.len();
            let (bytes, mime) = payload(*kind);
            execute(
                document,
                executor,
                selection,
                Box::new(ReplaceImageCommand::new(
                    targets[index],
                    bytes,
                    mime.to_string(),
                    size.map(|(w, _)| f64::from(w)),
                    size.map(|(_, h)| f64::from(h)),
                )),
            )?;
            Ok(Expect::Picture(index, edit.clone()))
        }
        PictureEdit::Format(pick, format) => {
            if targets.is_empty() {
                return Ok(Expect::Nothing);
            }
            let index = pick % targets.len();
            execute(
                document,
                executor,
                selection,
                Box::new(FormatImageCommand::new(targets[index], format_spec(format))),
            )?;
            Ok(Expect::Picture(index, edit.clone()))
        }
        PictureEdit::Delete(pick) => {
            if targets.is_empty() {
                return Ok(Expect::Nothing);
            }
            execute(
                document,
                executor,
                selection,
                Box::new(DeleteObjectCommand::new(targets[pick % targets.len()])),
            )?;
            Ok(Expect::Nothing)
        }
    }
}

/// The reopened picture the edit targeted says what the edit did.
fn assert_expectation(states: &[PictureState], expect: &Expect, context: &str) {
    let Expect::Picture(index, edit) = expect else {
        return;
    };
    let state = &states[*index];
    match edit {
        PictureEdit::Format(_, Format::Resize(width, height)) => assert_eq!(
            state.size,
            (
                Some(round(f64::from(*width))),
                Some(round(f64::from(*height)))
            ),
            "{context}"
        ),
        PictureEdit::Format(_, Format::Crop(left, top, right, bottom)) => {
            let expected = [left, top, right, bottom].map(|v| i64::from(*v) * 100);
            assert_eq!(
                state.crop,
                (expected != [0; 4]).then_some(expected),
                "{context}: crop does not reopen"
            );
        }
        PictureEdit::Format(_, Format::ClearCrop) => assert_eq!(state.crop, None, "{context}"),
        PictureEdit::Format(_, Format::Rotate(degrees)) => assert_eq!(
            state.rotation,
            round(f64::from(*degrees).rem_euclid(360.0)),
            "{context}: rotation does not reopen"
        ),
        PictureEdit::Format(_, Format::Flip(horizontal, vertical)) => {
            assert_eq!(state.flips, (*horizontal, *vertical), "{context}")
        }
        PictureEdit::Format(_, Format::Layout(preset)) => {
            let preset = PRESETS[*preset as usize % PRESETS.len()];
            assert_eq!(
                state.floating,
                preset != ImageLayoutPreset::Inline,
                "{context}: layout preset does not reopen"
            );
            if state.floating {
                assert!(
                    state.horizontal.is_some() && state.vertical.is_some(),
                    "{context}: floating picture without a position"
                );
                assert_eq!(
                    state.behind,
                    preset == ImageLayoutPreset::BehindText,
                    "{context}"
                );
            }
        }
        PictureEdit::Format(_, Format::Position(..) | Format::Align(..)) => {
            assert!(state.floating, "{context}: positioned picture is inline")
        }
        PictureEdit::Replace {
            payload: kind,
            size,
            ..
        } => {
            let (bytes, mime) = payload(*kind);
            assert_eq!(
                state.data.as_deref(),
                Some(
                    format!(
                        "data:{mime};base64,{}",
                        base64::engine::general_purpose::STANDARD.encode(bytes)
                    )
                    .as_str()
                ),
                "{context}: replaced picture shows other bytes"
            );
            if let Some((width, height)) = size {
                assert_eq!(
                    state.size,
                    (
                        Some(round(f64::from(*width))),
                        Some(round(f64::from(*height)))
                    ),
                    "{context}"
                );
            }
        }
        _ => {}
    }
}

fn story(document: &WordDocument, role: &str) -> WordDocument {
    load(
        &document
            .story_docx(0, role, "default", 1)
            .expect("story docx"),
    )
}

/// Edits the header or footer story the way the editor does: open the story
/// as a document of its own, edit it, write it back as one undo step.
fn apply_story_edit(
    document: &mut WordDocument,
    executor: &mut CommandExecutor,
    selection: &mut Option<SelectionRange>,
    role: &'static str,
    edit: &PictureEdit,
) -> Result<(Expect, Vec<PictureState>), String> {
    document
        .ensure_roundtrip_xml()
        .map_err(|error| error.to_string())?;
    let mut story_document = story(document, role);
    let (mut story_executor, mut story_selection) = (CommandExecutor::new(), None);
    let expect = apply_picture_edit(
        &mut story_document,
        &mut story_executor,
        &mut story_selection,
        edit,
    )?;
    let edited_states = picture_states(&story_document);
    let edited = story_document
        .export_docx()
        .map_err(|error| format!("{error:?}"))?;
    execute(
        document,
        executor,
        selection,
        Box::new(SnapshotEditCommand::new_if_changed(
            "replace_header_footer_story",
            move |document| {
                document
                    .ensure_roundtrip_xml()
                    .map_err(|error| error.to_string())?;
                document.replace_story_from_docx(0, role, "default", &edited)
            },
        )),
    )?;
    Ok((expect, edited_states))
}

/// Saves, checks the package, reopens, and compares the reopened model and
/// layout — body and both stories — with the edited one.
fn save_and_reopen(
    document: &WordDocument,
    seed: &HashMap<u32, usize>,
    context: &str,
) -> (Vec<u8>, WordDocument) {
    let bytes = document
        .export_docx()
        .unwrap_or_else(|error| panic!("{context}: export: {error:?}"));
    assert_picture_package(&bytes, seed);
    let reopened = load(&bytes);
    assert_eq!(
        picture_states(document),
        picture_states(&reopened),
        "{context}: body pictures change on reopen"
    );
    assert_eq!(
        text_boxes(document).len(),
        text_boxes(&reopened).len(),
        "{context}: shapes change on reopen"
    );
    for role in ["header", "footer"] {
        assert_eq!(
            picture_states(&story(document, role)),
            picture_states(&story(&reopened, role)),
            "{context}: {role} pictures change on reopen"
        );
    }
    assert_same_layout(
        document.document.as_deref().expect("edited model"),
        reopened.document.as_deref().expect("reopened model"),
        context,
    );
    (bytes, reopened)
}

fn picture_edit() -> impl Strategy<Value = PictureEdit> {
    let format = prop_oneof![
        1 => (1u16..400, 1u16..400).prop_map(|(w, h)| Format::Resize(w, h)),
        1 => (0u16..450, 0u16..450, 0u16..450, 0u16..450)
            .prop_map(|(l, t, r, b)| Format::Crop(l, t, r, b)),
        1 => Just(Format::ClearCrop),
        1 => (-400i16..400).prop_map(Format::Rotate),
        1 => (any::<bool>(), any::<bool>()).prop_map(|(h, v)| Format::Flip(h, v)),
        3 => (0u8..7).prop_map(Format::Layout),
        1 => (-200i16..600, -200i16..600).prop_map(|(x, y)| Format::Position(x, y)),
        1 => (0u8..3, 0u8..3).prop_map(|(h, v)| Format::Align(h, v)),
    ];
    prop_oneof![
        2 => (
            any::<usize>(),
            prop_oneof![Just(0usize), Just(usize::MAX), any::<usize>()],
            any::<u8>(),
            1u16..300,
            1u16..300
        )
            .prop_map(|(paragraph, offset, payload, width, height)| PictureEdit::Insert {
                paragraph,
                offset,
                payload,
                width,
                height,
            }
        ),
        2 => (
            any::<usize>(),
            any::<u8>(),
            prop::option::of((1u16..300, 1u16..300))
        )
            .prop_map(|(pick, payload, size)| PictureEdit::Replace { pick, payload, size }),
        6 => (any::<usize>(), format).prop_map(|(pick, format)| PictureEdit::Format(pick, format)),
        1 => any::<usize>().prop_map(PictureEdit::Delete),
    ]
}

fn story_edit() -> impl Strategy<Value = Edit> {
    prop_oneof![
        4 => picture_edit().prop_map(|edit| Edit::Story("header", edit)),
        4 => picture_edit().prop_map(|edit| Edit::Story("footer", edit)),
        1 => Just(Edit::Undo),
        1 => Just(Edit::Redo),
    ]
}

fn edit() -> impl Strategy<Value = Edit> {
    prop_oneof![
        6 => picture_edit().prop_map(Edit::Body),
        2 => picture_edit().prop_map(|edit| Edit::Story("header", edit)),
        2 => picture_edit().prop_map(|edit| Edit::Story("footer", edit)),
        1 => (any::<usize>(), any::<bool>(), any::<u8>(), 12u16..200, 12u16..200).prop_map(
            |(paragraph, at_end, shape, width, height)| Edit::InsertShape {
                paragraph,
                at_end,
                shape,
                width,
                height,
            }
        ),
        1 => any::<usize>().prop_map(Edit::DeleteShape),
        1 => Just(Edit::Undo),
        1 => Just(Edit::Redo),
    ]
}

/// A story edit's role and the pictures its edited story document held.
type EditedStory = (&'static str, Vec<PictureState>);

/// Runs one edit against the host document; returns what to check after
/// reopening.
fn step(
    document: &mut WordDocument,
    executor: &mut CommandExecutor,
    selection: &mut Option<SelectionRange>,
    edit: &Edit,
) -> Result<(Expect, Option<EditedStory>), String> {
    match edit {
        Edit::Body(edit) => {
            apply_picture_edit(document, executor, selection, edit).map(|e| (e, None))
        }
        Edit::Story(role, edit) => apply_story_edit(document, executor, selection, role, edit)
            .map(|(expect, states)| (expect, Some((*role, states)))),
        Edit::InsertShape {
            paragraph,
            at_end,
            shape,
            width,
            height,
        } => {
            let paragraphs = body_paragraphs(document);
            let paragraph = paragraphs[paragraph % paragraphs.len()];
            let offset = if *at_end {
                document.rendered_paragraph_len(paragraph)
            } else {
                0
            };
            *selection = apply_headless_commands_with_executor_to_document(
                document,
                executor,
                *selection,
                &HeadlessEditRequest {
                    commands: vec![HeadlessCommand::InsertShape {
                        paragraph,
                        offset,
                        shape: SHAPES[*shape as usize % SHAPES.len()],
                        width_px: f64::from(*width),
                        height_px: f64::from(*height),
                        fill_color: Some("#4472C4".into()),
                        border_color: None,
                        border_width_px: 1.0,
                        text: "box".into(),
                    }],
                },
            )
            .map_err(|error| error.to_string())?;
            Ok((Expect::Nothing, None))
        }
        Edit::DeleteShape(pick) => {
            let boxes = text_boxes(document);
            if boxes.is_empty() {
                return Ok((Expect::Nothing, None));
            }
            let (paragraph, text_box) = boxes[pick % boxes.len()];
            *selection = apply_headless_commands_with_executor_to_document(
                document,
                executor,
                *selection,
                &HeadlessEditRequest {
                    commands: vec![HeadlessCommand::DeleteTextBox {
                        paragraph,
                        text_box,
                    }],
                },
            )
            .map_err(|error| error.to_string())?;
            Ok((Expect::Nothing, None))
        }
        Edit::Undo => {
            let mut context = CommandContext::new(document, selection);
            executor
                .undo(&mut context)
                .map_err(|error| error.to_string())?;
            Ok((Expect::Nothing, None))
        }
        Edit::Redo => {
            let mut context = CommandContext::new(document, selection);
            executor
                .redo(&mut context)
                .map_err(|error| error.to_string())?;
            Ok((Expect::Nothing, None))
        }
    }
}

fn run_edits(edits: &[Edit]) {
    run_edits_on(&seed(), edits);
}

#[test]
fn inserted_shape_and_square_picture_have_the_same_paint_after_save() {
    run_edits_on(
        &seed_with(false),
        &[
            Edit::InsertShape {
                paragraph: 0,
                at_end: false,
                shape: 0,
                width: 12,
                height: 12,
            },
            Edit::Body(PictureEdit::Format(0, Format::Layout(1))),
        ],
    );
}

#[test]
fn overlapping_shapes_keep_their_paint_order_after_save() {
    let rectangle = |paragraph| Edit::InsertShape {
        paragraph,
        at_end: false,
        shape: 0,
        width: 12,
        height: 12,
    };
    run_edits_on(&seed_with(false), &[rectangle(3), rectangle(0)]);
}

fn run_edits_on(seed: &[u8], edits: &[Edit]) {
    let mut document = load(seed);
    let mut executor = CommandExecutor::new();
    let mut selection = None;
    let seed = doc_pr_counts(seed);
    save_and_reopen(&document, &seed, "seed");
    for (index, edit) in edits.iter().enumerate() {
        let context = format!("step {index} {edit:?}");
        let (expect, story_states) = step(&mut document, &mut executor, &mut selection, edit)
            .unwrap_or_else(|error| panic!("{context}: rejected: {error}"));
        let (_, reopened) = save_and_reopen(&document, &seed, &context);
        match story_states {
            Some((role, edited)) => {
                let reopened_states = picture_states(&story(&reopened, role));
                assert_eq!(
                    edited, reopened_states,
                    "{context}: edited story does not reopen"
                );
                assert_expectation(&reopened_states, &expect, &context);
            }
            None => assert_expectation(&picture_states(&reopened), &expect, &context),
        }
    }
}

fn proptest_cases(divisor: u32) -> u32 {
    let cases = std::env::var("PROPTEST_CASES")
        .ok()
        .and_then(|value| value.parse().ok())
        .unwrap_or(128u32);
    (cases / divisor).max(1)
}

proptest! {
    #![proptest_config(ProptestConfig {
        cases: proptest_cases(1),
        failure_persistence: Some(Box::new(proptest::test_runner::FileFailurePersistence::WithSource("proptest-regressions"))),
        .. ProptestConfig::default()
    })]
    #[test]
    fn property_picture_and_shape_edits_survive_every_save(
        story_pictures in any::<bool>(),
        edits in prop::collection::vec(edit(), 1..12),
    ) {
        run_edits_on(&seed_with(story_pictures), &edits);
    }
}

/// Word for Mac's document is far larger to lay out on every step: an
/// eighth of the cases, shorter, of the story edits its repeated ids are here
/// for. (The `proptest!` macro would let `PROPTEST_CASES` override the count.)
#[test]
fn property_word_mac_story_picture_edits_survive_every_save() {
    let mut runner = proptest::test_runner::TestRunner::new(ProptestConfig {
        cases: proptest_cases(8),
        source_file: Some(file!()),
        failure_persistence: Some(Box::new(
            proptest::test_runner::FileFailurePersistence::WithSource("proptest-regressions"),
        )),
        ..ProptestConfig::default()
    });
    runner
        .run(&prop::collection::vec(story_edit(), 1..5), |edits| {
            run_edits_on(WORD_MAC_STORY_PICTURES, &edits);
            Ok(())
        })
        .unwrap_or_else(|failure| panic!("{failure}"));
}

#[test]
fn seed_package_is_valid() {
    assert_eq!(assert_picture_package(&seed(), &doc_pr_counts(&seed())), 0);
    let document = load(&seed());
    assert_eq!(pictures(&document).len(), 2);
    assert_eq!(pictures(&story(&document, "header")).len(), 1);
    assert_eq!(pictures(&story(&document, "footer")).len(), 1);
}

#[test]
fn picture_edits_keep_anchor_and_wrap_distances_distinct() {
    let mut document = load(include_bytes!(
        "../../../public/fixtures/word-windows-edge-contour-no-anchor-left-l24-r0-compat15.docx"
    ));
    let target = pictures(&document)
        .into_iter()
        .find(|target| picture(&document, *target).layout.kind == RunImageKind::Floating)
        .expect("floating picture");
    let mut executor = CommandExecutor::new();
    let mut selection = None;

    for (spec, anchor_right, wrap_right) in [
        (
            ImageFormatSpec {
                width_px: Some(160.0),
                ..Default::default()
            },
            None,
            "0",
        ),
        (
            ImageFormatSpec {
                dist_right: Some(16.0),
                ..Default::default()
            },
            Some("152400"),
            "152400",
        ),
    ] {
        execute(
            &mut document,
            &mut executor,
            &mut selection,
            Box::new(FormatImageCommand::new(target, spec)),
        )
        .unwrap();
        assert_saved_wrap_distances(&document, "wrapThrough", anchor_right, wrap_right);
    }
}

#[test]
fn shape_edits_keep_anchor_and_wrap_distances_distinct() {
    let fixtures: [&[u8]; 2] = [
        include_bytes!("../../../public/fixtures/word-windows-edge-shape-wrap-distance-square-missing-compat15.docx"),
        include_bytes!("../../../public/fixtures/word-windows-edge-textbox-wrap-distance-square-missing-compat15.docx"),
    ];
    for fixture in fixtures {
        let mut document = load(fixture);
        let (paragraph_index, _) = text_boxes(&document)[0];
        let run_index = document
            .paragraph(paragraph_index)
            .unwrap()
            .runs
            .iter()
            .position(|run| run.text_box.is_some())
            .expect("floating shape");
        let target = FloatingObjectTarget {
            paragraph_index,
            run_index,
            kind: FloatingObjectKind::TextBox,
        };
        let mut executor = CommandExecutor::new();
        let mut selection = None;
        for (dist_right, anchor_right, wrap_right) in
            [(None, None, "0"), (Some(16.0), Some("152400"), "152400")]
        {
            let spec = TextBoxFormatSpec {
                width_px: Some(160.0),
                dist_right,
                ..Default::default()
            };
            execute(
                &mut document,
                &mut executor,
                &mut selection,
                Box::new(FormatTextBoxCommand::new(target, spec)),
            )
            .unwrap();
            assert_saved_wrap_distances(&document, "wrapSquare", anchor_right, wrap_right);
        }
    }
}

fn assert_saved_wrap_distances(
    document: &WordDocument,
    wrap_name: &str,
    anchor_right: Option<&str>,
    wrap_right: &str,
) {
    let bytes = document.export_docx().unwrap();
    let files = package_files(&bytes);
    let xml = std::str::from_utf8(&files["word/document.xml"]).unwrap();
    let parsed = roxmltree::Document::parse(xml).unwrap();
    let anchor = parsed
        .descendants()
        .find(|node| node.has_tag_name((WP, "anchor")))
        .expect("saved anchor");
    let wrap = anchor
        .children()
        .find(|node| node.has_tag_name((WP, wrap_name)))
        .expect("saved wrap element");
    assert_eq!(anchor.attribute("distL"), None);
    assert_eq!(anchor.attribute("distR"), anchor_right);
    assert_eq!(wrap.attribute("distL"), Some("304800"));
    assert_eq!(wrap.attribute("distR"), Some(wrap_right));
}

/// Record only: what the editor writes into `wp:effectExtent` once a picture
/// is rotated (Word grows it to the rotated bounding box).
#[test]
fn records_effect_extent_after_rotation() {
    for (preset, degrees) in [
        (ImageLayoutPreset::Inline, 30),
        (ImageLayoutPreset::Inline, 90),
        (ImageLayoutPreset::Square, 45),
    ] {
        let mut document = load(&seed());
        let (mut executor, mut selection) = (CommandExecutor::new(), None);
        let target = pictures(&document)[0];
        let spec = ImageFormatSpec {
            layout: Some(preset),
            rotation_deg: Some(f64::from(degrees)),
            ..Default::default()
        };
        execute(
            &mut document,
            &mut executor,
            &mut selection,
            Box::new(FormatImageCommand::new(target, spec)),
        )
        .unwrap();
        let bytes = document.export_docx().unwrap();
        eprintln!(
            "{preset:?} {degrees}°: rotated effectExtent {:?}",
            rotated_effect_extents(&bytes)
        );
    }
}

/// Regression: a picture inserted into the header story took `wp:docPr`
/// id 1, which the body's first picture already had — the story numbered
/// its drawings from its own ids alone.
#[test]
fn header_story_picture_gets_a_document_unique_doc_pr_id() {
    run_edits(&[Edit::Story(
        "header",
        PictureEdit::Insert {
            paragraph: 0,
            offset: 0,
            payload: 0,
            width: 1,
            height: 1,
        },
    )]);
}

/// A small drawing in an empty paragraph must retain its font's line
/// metrics on save, including the baseline of the paragraph that follows.
#[test]
fn a_picture_in_an_empty_paragraph_preserves_the_following_baseline() {
    run_edits_on(
        &seed_with(false),
        &[Edit::Body(PictureEdit::Insert {
            paragraph: 3,
            offset: 0,
            payload: 0,
            width: 1,
            height: 1,
        })],
    );
}

/// Regression: a body picture took the next id after the body's own, the id
/// the header's picture already had. Word tolerates ids repeated across
/// parts in files it wrote, but a drawing the editor adds repeats none.
#[test]
fn body_picture_skips_header_and_footer_doc_pr_ids() {
    run_edits(&[Edit::Body(PictureEdit::Insert {
        paragraph: 1,
        offset: usize::MAX,
        payload: 1,
        width: 10,
        height: 10,
    })]);
}

/// Regression: a shape inserted without an outline colour is written with a
/// black outline, but rewriting its paragraph — here, for a picture beside
/// it — patched the line to `a:noFill`, so the outline vanished on reopen.
#[test]
fn shape_outline_survives_rewriting_its_paragraph() {
    run_edits(&[
        Edit::InsertShape {
            paragraph: 2,
            at_end: false,
            shape: 0,
            width: 12,
            height: 12,
        },
        Edit::Body(PictureEdit::Replace {
            pick: 1,
            payload: 0,
            size: Some((1, 5)),
        }),
    ]);
}

/// Regression: the second picture added to a footer story got `rId1` again
/// — the story editor's new id, the same as the first picture's once the
/// story prefix came off — and the footer's relationships repeated it.
#[test]
fn second_story_picture_gets_its_own_relationship_id() {
    let insert = |width| {
        Edit::Story(
            "footer",
            PictureEdit::Insert {
                paragraph: 0,
                offset: 0,
                payload: 0,
                width,
                height: 9,
            },
        )
    };
    run_edits(&[insert(1), insert(7)]);
}

/// Regression: in a reopened document, a shape inserted into the paragraph
/// of a floating picture took that picture's `wp:docPr` id. The id counter
/// first scanned the tree while the paragraph was being rebuilt, with the
/// picture's drawing detached from it.
#[test]
fn shape_beside_a_picture_takes_an_unused_doc_pr_id() {
    let mut document = load(&seed());
    let (mut executor, mut selection) = (CommandExecutor::new(), None);
    for role in ["header", "footer"] {
        step(
            &mut document,
            &mut executor,
            &mut selection,
            &Edit::Story(role, PictureEdit::Delete(0)),
        )
        .unwrap();
    }
    let mut document = load(&document.export_docx().unwrap());
    let (mut executor, mut selection) = (CommandExecutor::new(), None);
    step(
        &mut document,
        &mut executor,
        &mut selection,
        &Edit::InsertShape {
            paragraph: 2,
            at_end: false,
            shape: 0,
            width: 12,
            height: 12,
        },
    )
    .unwrap();
    save_and_reopen(
        &document,
        &doc_pr_counts(&seed()),
        "shape beside the floating picture",
    );
}

/// Regression: an inserted picture's run had no formatting while every run
/// read from the file has the document defaults resolved into it, so the
/// line the picture ends was measured in the renderer's fallback font until
/// the document was reopened.
#[test]
fn inserted_picture_line_lays_out_as_reopened() {
    let insert = |paragraph, at_end: bool| {
        Edit::Body(PictureEdit::Insert {
            paragraph,
            offset: if at_end { usize::MAX } else { 0 },
            payload: 0,
            width: 1,
            height: 1,
        })
    };
    run_edits_on(
        &seed_with(false),
        &[
            Edit::Body(PictureEdit::Format(0, Format::Layout(1))),
            insert(1, false),
            Edit::Body(PictureEdit::Format(0, Format::Position(120, 88))),
            insert(0, true),
        ],
    );
}

/// Regression: writing back a header or footer story nobody changed
/// renumbered the drawings Word for Mac had numbered per part (header and
/// footer both 1…5) and reported the story changed. Ids the part already
/// has stay as they are.
#[test]
fn untouched_story_round_trip_keeps_word_mac_drawing_ids() {
    for source in [WORD_MAC_STORY_PICTURES, WORD_MAC_HEADER_FOOTER_EDGES] {
        let before = package_files(source);
        let mut document = load(source);
        document.ensure_roundtrip_xml().unwrap();
        for role in ["header", "footer"] {
            let story = document.story_docx(0, role, "default", 1).unwrap();
            assert_eq!(
                document.replace_story_from_docx(0, role, "default", &story),
                Ok(false),
                "an untouched {role} is unchanged"
            );
        }
        let after = package_files(&document.export_docx().unwrap());
        for part in ["word/header1.xml", "word/footer1.xml"] {
            let ids = |files: &BTreeMap<String, Vec<u8>>| {
                part_doc_pr_ids(
                    &roxmltree::Document::parse(std::str::from_utf8(&files[part]).unwrap())
                        .unwrap(),
                )
            };
            assert_eq!(ids(&after), ids(&before), "{part}");
        }
    }
}

/// A picture added to a Word for Mac header takes an id no part has, while
/// the ids the header and footer share stay.
#[test]
fn story_picture_in_word_mac_document_takes_an_unused_id() {
    let insert = |role| {
        Edit::Story(
            role,
            PictureEdit::Insert {
                paragraph: 0,
                offset: usize::MAX,
                payload: 1,
                width: 12,
                height: 12,
            },
        )
    };
    run_edits_on(
        WORD_MAC_STORY_PICTURES,
        &[insert("header"), insert("footer")],
    );
}

/// Regression: a picture inserted after a run with a tracked formatting
/// change, or after a ruby run, copied that run's `w:rPrChange` (a change
/// nobody made) or its `w:ruby` (a second phonetic guide).
#[test]
fn inserted_picture_takes_no_ruby_or_tracked_change() {
    let mut document = load(&seed());
    let (mut executor, mut selection) = (CommandExecutor::new(), None);
    let paragraph = body_paragraphs(&document)[4];
    let text: String = document
        .paragraph(paragraph)
        .unwrap()
        .runs
        .iter()
        .map(|run| run.text.as_str())
        .collect();
    assert!(text.starts_with("bold漢字tail"), "{text:?}");
    // After the tracked run's text, then after the ruby base.
    for offset in ["bold".len(), "bold漢字".len() + '\u{fffc}'.len_utf8()] {
        let before = pictures(&document).len();
        step(
            &mut document,
            &mut executor,
            &mut selection,
            &Edit::Body(PictureEdit::Insert {
                paragraph: 4,
                offset,
                payload: 0,
                width: 5,
                height: 5,
            }),
        )
        .unwrap();
        assert_eq!(
            pictures(&document).len(),
            before + 1,
            "inserted at {offset}"
        );
        save_and_reopen(
            &document,
            &doc_pr_counts(&seed()),
            "picture beside formatting",
        );
    }
}

/// Regression: two shapes inserted in one session were both saved at
/// `relativeHeight="251659264"`, below the floating picture already there,
/// and the edited layout stacked the tie differently from the reopened one.
#[test]
fn shapes_inserted_one_after_another_stack_as_reopened() {
    let shape = |paragraph| Edit::InsertShape {
        paragraph,
        at_end: false,
        shape: 0,
        width: 12,
        height: 12,
    };
    run_edits_on(&seed_with(false), &[shape(3), shape(0)]);
}

/// Each anchor's `wp:docPr` id and `relativeHeight` in the saved body.
fn anchor_heights(bytes: &[u8]) -> Vec<(u32, u32)> {
    let xml = String::from_utf8(package_files(bytes)["word/document.xml"].clone()).unwrap();
    let parsed = roxmltree::Document::parse(&xml).unwrap();
    parsed
        .descendants()
        .filter(|node| node.has_tag_name((WP, "anchor")))
        .map(|anchor| {
            let doc_pr = anchor
                .children()
                .find(|node| node.has_tag_name((WP, "docPr")))
                .expect("docPr");
            (
                doc_pr.attribute("id").unwrap().parse().unwrap(),
                anchor.attribute("relativeHeight").unwrap().parse().unwrap(),
            )
        })
        .collect()
}

/// Word puts a new floating object — a shape inserted, or a picture taken
/// out of line with the text — in front of every other one: its
/// `relativeHeight` is above all of theirs. The saved heights are the same
/// live and reopened, and undo and redo give back the very same packages.
#[test]
fn new_floating_objects_go_in_front_like_word() {
    let mut document = load(&seed());
    let mut executor = CommandExecutor::new();
    let mut selection = None;
    let before = document.export_docx().unwrap();
    let seeded = anchor_heights(&before);
    let mut saved = vec![before];
    let mut fronts = vec![seeded.iter().map(|(_, height)| *height).max().unwrap()];
    let shape = |paragraph| Edit::InsertShape {
        paragraph,
        at_end: false,
        shape: 0,
        width: 12,
        height: 12,
    };
    for edit in [shape(3), shape(0)] {
        step(&mut document, &mut executor, &mut selection, &edit).unwrap();
        saved.push(document.export_docx().unwrap());
    }
    let inline = pictures(&document)
        .into_iter()
        .find(|target| picture(&document, *target).layout.kind == RunImageKind::Inline)
        .expect("an inline picture");
    execute(
        &mut document,
        &mut executor,
        &mut selection,
        Box::new(FormatImageCommand::new(
            inline,
            ImageFormatSpec {
                layout: Some(ImageLayoutPreset::Square),
                ..Default::default()
            },
        )),
    )
    .unwrap();
    saved.push(document.export_docx().unwrap());

    for (step, bytes) in saved.iter().enumerate().skip(1) {
        let heights = anchor_heights(bytes);
        let previous = anchor_heights(&saved[step - 1]);
        let new: Vec<_> = heights
            .iter()
            .filter(|anchor| !previous.iter().any(|(id, _)| *id == anchor.0))
            .collect();
        assert_eq!(new.len(), 1, "step {step}: one new anchor in {heights:?}");
        let front = *fronts.last().unwrap();
        assert!(
            new[0].1 > front,
            "step {step}: the new object {:?} is not in front of {front}: {heights:?}",
            new[0]
        );
        fronts.push(new[0].1);
        let reopened = load(bytes).export_docx().unwrap();
        assert_eq!(
            anchor_heights(&reopened),
            heights,
            "step {step}: heights change on reopen"
        );
    }
    save_and_reopen(&document, &doc_pr_counts(&saved[0]), "after the edits");

    for bytes in saved.iter().rev().skip(1) {
        let mut context = CommandContext::new(&mut document, &mut selection);
        executor.undo(&mut context).unwrap();
        assert!(document.export_docx().unwrap() == *bytes, "undo");
    }
    for bytes in saved.iter().skip(1) {
        let mut context = CommandContext::new(&mut document, &mut selection);
        executor.redo(&mut context).unwrap();
        assert!(document.export_docx().unwrap() == *bytes, "redo");
    }
}

/// The caret goes behind a picture pasted into the line, where the next text
/// typed goes; a floating one takes no place in it.
#[test]
fn the_caret_goes_behind_a_pasted_picture() {
    for (kind, places) in [(RunImageKind::Inline, 1), (RunImageKind::Floating, 0)] {
        let mut document = load(&seed());
        let mut executor = CommandExecutor::new();
        let mut selection = None;
        let source = pictures(&document)
            .into_iter()
            .find(|target| picture(&document, *target).layout.kind == kind)
            .expect("a picture");
        let clip = document.copy_object(source).unwrap();
        let start = TextPosition::new(body_paragraphs(&document)[3], 0);
        execute(
            &mut document,
            &mut executor,
            &mut selection,
            Box::new(PasteObjectCommand::new(
                SelectionRange::collapsed(start),
                clip,
            )),
        )
        .unwrap();
        let behind = TextPosition::new(start.paragraph, places * '\u{fffc}'.len_utf8());
        assert_eq!(selection, Some(SelectionRange::collapsed(behind)));
    }
}

/// Word pastes a copy of a floating picture in front of every object,
/// the original included, rather than at the original's height.
#[test]
fn pasted_floating_picture_goes_in_front_like_word() {
    let mut document = load(&seed());
    let mut executor = CommandExecutor::new();
    let mut selection = None;
    let before = document.export_docx().unwrap();
    let front = anchor_heights(&before)
        .iter()
        .map(|(_, height)| *height)
        .max()
        .unwrap();
    let floating = pictures(&document)
        .into_iter()
        .find(|target| picture(&document, *target).layout.kind == RunImageKind::Floating)
        .expect("a floating picture");
    let clip = document.copy_object(floating).unwrap();
    let paragraph = body_paragraphs(&document)[3];
    let range = SelectionRange::collapsed(TextPosition::new(paragraph, 0));
    execute(
        &mut document,
        &mut executor,
        &mut selection,
        Box::new(PasteObjectCommand::new(range, clip)),
    )
    .unwrap();
    let after = document.export_docx().unwrap();
    let heights = anchor_heights(&after);
    let seeded = anchor_heights(&before);
    let new: Vec<_> = heights
        .iter()
        .filter(|anchor| !seeded.iter().any(|(id, _)| *id == anchor.0))
        .collect();
    assert_eq!(new.len(), 1, "one new anchor in {heights:?}");
    assert!(
        new[0].1 > front,
        "the pasted copy {:?} is not in front of {front}: {heights:?}",
        new[0]
    );
    assert_eq!(
        anchor_heights(&load(&after).export_docx().unwrap()),
        heights,
        "heights change on reopen"
    );
    save_and_reopen(&document, &doc_pr_counts(&before), "after the paste");

    let mut context = CommandContext::new(&mut document, &mut selection);
    executor.undo(&mut context).unwrap();
    assert!(document.export_docx().unwrap() == before, "undo");
    let mut context = CommandContext::new(&mut document, &mut selection);
    executor.redo(&mut context).unwrap();
    assert!(document.export_docx().unwrap() == after, "redo");
}
