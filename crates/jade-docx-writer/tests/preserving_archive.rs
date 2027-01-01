use jade_docx_writer::write_docx_preserving_archive;
use proptest::prelude::*;
use std::collections::{HashMap, HashSet};
use std::io::{Cursor, Read, Write};
use zip::{CompressionMethod, ZipArchive, ZipWriter, write::SimpleFileOptions};

fn source(files: &HashMap<String, Vec<u8>>, stored: bool) -> Vec<u8> {
    let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
    writer
        .set_raw_comment(b"source package comment".to_vec().into_boxed_slice())
        .unwrap();
    for (name, bytes) in files {
        let options = if stored {
            SimpleFileOptions::default().compression_method(CompressionMethod::Stored)
        } else {
            SimpleFileOptions::default()
                .compression_method(CompressionMethod::Deflated)
                .compression_level(Some(1))
        };
        writer.start_file(name, options).unwrap();
        writer.write_all(bytes).unwrap();
    }
    writer.finish().unwrap().into_inner()
}

fn inflated(bytes: &[u8]) -> HashMap<String, Vec<u8>> {
    let mut archive = ZipArchive::new(Cursor::new(bytes)).unwrap();
    (0..archive.len())
        .map(|index| {
            let mut part = archive.by_index(index).unwrap();
            let name = part.name().unwrap().into_owned();
            let mut data = Vec::new();
            part.read_to_end(&mut data).unwrap(); // Also checks the ZIP CRC.
            (name, data)
        })
        .collect()
}

fn raw_member(bytes: &[u8], name: &str) -> (CompressionMethod, Vec<u8>) {
    let mut archive = ZipArchive::new(Cursor::new(bytes)).unwrap();
    let part = archive.by_name(name).unwrap();
    let start = part.data_start().unwrap() as usize;
    let end = start + part.compressed_size() as usize;
    (part.compression(), bytes[start..end].to_vec())
}

#[test]
fn removed_or_replaced_large_media_does_not_retain_source_capacity() {
    let name = "word/media/large.bin".to_string();
    let source = source(
        &HashMap::from([
            ("custom/keep.bin".to_string(), b"keep".to_vec()),
            (name.clone(), vec![17; 1_048_576]),
        ]),
        true,
    );
    for (overrides, removed) in [
        (HashMap::new(), HashSet::from([name.clone()])),
        (
            HashMap::from([(name.clone(), b"replacement".to_vec())]),
            HashSet::new(),
        ),
        (
            HashMap::from([(name.clone(), vec![29; 1_048_576])]),
            HashSet::from([name.clone()]),
        ),
    ] {
        let output = write_docx_preserving_archive(&source, &overrides, &removed).unwrap();
        let mut expected = HashMap::from([("custom/keep.bin".to_string(), b"keep".to_vec())]);
        if !removed.contains(&name) {
            expected.insert(name.clone(), overrides[&name].clone());
        }
        assert_eq!(inflated(&output), expected);
        assert!(
            output.capacity() <= output.len() * 4,
            "export retained deleted media capacity: {} bytes for {} bytes of output",
            output.capacity(),
            output.len()
        );
    }
}

#[test]
fn preserves_registered_unix_extra_fields_from_existing_packages() {
    use zip::write::FileOptions;

    let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
    let mut options = FileOptions::default()
        .compression_method(CompressionMethod::Stored)
        .with_file_comment("original member");
    // Info-ZIP Unix version 1, four-byte UID/GID, as found in real DOCX fixtures.
    let unix_ids = [1, 4, 0xe8, 3, 0, 0, 4, 0xe8, 3, 0, 0];
    options.add_extra_field(0x7875, unix_ids, false).unwrap();
    writer.start_file("custom/opaque.bin", options).unwrap();
    writer.write_all(b"unchanged package data").unwrap();
    let source = writer.finish().unwrap().into_inner();
    let output = write_docx_preserving_archive(&source, &HashMap::new(), &HashSet::new()).unwrap();
    assert_eq!(inflated(&output), inflated(&source));
    assert_eq!(
        raw_member(&output, "custom/opaque.bin"),
        raw_member(&source, "custom/opaque.bin")
    );
    let mut before = ZipArchive::new(Cursor::new(&source)).unwrap();
    let mut after = ZipArchive::new(Cursor::new(&output)).unwrap();
    let before = before.by_name("custom/opaque.bin").unwrap();
    let after = after.by_name("custom/opaque.bin").unwrap();
    assert_eq!(after.extra_data(), before.extra_data());
    assert_eq!(after.comment(), "original member");
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(128))]
    #[test]
    fn property_preserved_members_overrides_additions_and_tombstones(
        initial in prop::collection::vec(prop::collection::vec(any::<u8>(), 0..2048), 0..8),
        changes in prop::collection::vec((0usize..12, prop::collection::vec(any::<u8>(), 0..2048)), 0..8),
        deleted in prop::collection::vec(0usize..12, 0..8),
        stored in any::<bool>(),
    ) {
        let key = |index| format!("custom/part{index}.bin");
        let original: HashMap<_, _> = initial.into_iter().enumerate()
            .map(|(index, bytes)| (key(index), bytes)).collect();
        let overrides: HashMap<_, _> = changes.into_iter()
            .map(|(index, bytes)| (key(index), bytes)).collect();
        let removed: HashSet<_> = deleted.into_iter().map(key).collect();
        let source = source(&original, stored);
        let output = write_docx_preserving_archive(&source, &overrides, &removed).unwrap();
        let mut expected = original.clone();
        expected.extend(overrides.clone());
        expected.retain(|name, _| !removed.contains(name));
        prop_assert_eq!(inflated(&output), expected);
        for name in original.keys().filter(|name| !overrides.contains_key(*name) && !removed.contains(*name)) {
            prop_assert_eq!(raw_member(&output, name), raw_member(&source, name));
        }
        let archive = ZipArchive::new(Cursor::new(&output)).unwrap();
        prop_assert_eq!(archive.comment(), b"source package comment");
    }
}

#[test]
fn loaded_word_parts_keep_repairs_overrides_and_original_compressed_bytes() {
    let loaded=HashMap::from([
        ("word/document.xml".into(),b"<original/>".to_vec()),
        ("word/styles.xml".into(),br#"<styles xmlns:mc="http://schemas.openxmlformats.org/markup-compatibility/2006" mc:Ignorable="w14"/>"#.to_vec()),
        ("word/numbering.xml".into(),format!("<numbering>{}</numbering>","<num/>".repeat(2048)).into_bytes()),
        ("word/footer1.xml".into(),b"<footer/>".to_vec()),
    ]);
    let changes = HashMap::from([("word/document.xml".into(), b"<changed/>".to_vec())]);
    let removed = HashSet::from(["word/footer1.xml".into()]);
    for stored in [false, true] {
        let archive = source(&loaded, stored);
        let expected = write_docx_preserving_archive(&archive, &changes, &removed).unwrap();
        for parts in [
            &loaded,
            &HashMap::from([("word/document.xml".into(), b"<original/>".to_vec())]),
        ] {
            let actual = jade_docx_writer::write_docx_preserving_archive_with_parts(
                &archive, parts, &changes, &removed,
            )
            .unwrap();
            let files = inflated(&actual);
            assert_eq!(files, inflated(&expected));
            assert_eq!(files["word/document.xml"], b"<changed/>");
            assert!(!files.contains_key("word/footer1.xml"));
            assert!(
                std::str::from_utf8(&files["word/styles.xml"])
                    .unwrap()
                    .contains("xmlns:w14=")
            );
            assert_eq!(
                raw_member(&actual, "word/numbering.xml"),
                raw_member(&archive, "word/numbering.xml")
            );
        }
    }
}

#[test]
fn repairs_untouched_and_overridden_word_xml_instead_of_raw_copying_it() {
    let invalid = br#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:mc="http://schemas.openxmlformats.org/markup-compatibility/2006" mc:Ignorable="w14"><w:body/></w:document>"#.to_vec();
    let source = source(
        &HashMap::from([
            ("word/document.xml".into(), invalid.clone()),
            ("word/header1.xml".into(), invalid.clone()),
            ("custom/opaque.bin".into(), vec![29; 65_536]),
        ]),
        true,
    );
    let output = write_docx_preserving_archive(
        &source,
        &HashMap::from([("word/header1.xml".into(), invalid)]),
        &HashSet::new(),
    )
    .unwrap();
    let files = inflated(&output);
    for name in ["word/document.xml", "word/header1.xml"] {
        let xml = std::str::from_utf8(&files[name]).unwrap();
        assert!(
            xml.contains("xmlns:w14=\"http://schemas.microsoft.com/office/word/2010/wordml\""),
            "{name}: {xml}"
        );
    }
    assert_eq!(
        raw_member(&source, "custom/opaque.bin"),
        raw_member(&output, "custom/opaque.bin")
    );
}

#[test]
fn saves_an_overridden_main_story_and_copies_other_members() {
    let old = br#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body/></w:document>"#.to_vec();
    let new = format!(
        r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>{}</w:body></w:document>"#,
        "<w:p><w:r><w:t>保存した本文</w:t></w:r></w:p>".repeat(512),
    )
    .into_bytes();
    let media = vec![9; 65_536];
    let original = source(
        &HashMap::from([
            ("word/document.xml".into(), old),
            ("word/media/blob.bin".into(), media.clone()),
        ]),
        true,
    );
    let saved = write_docx_preserving_archive(
        &original,
        &HashMap::from([("word/document.xml".into(), new.clone())]),
        &HashSet::new(),
    )
    .unwrap();
    assert_eq!(
        inflated(&saved),
        HashMap::from([
            ("word/document.xml".into(), new),
            ("word/media/blob.bin".into(), media),
        ])
    );
    assert_eq!(
        raw_member(&saved, "word/media/blob.bin"),
        raw_member(&original, "word/media/blob.bin")
    );
}
