//! Field machinery end to end: documents built from XML, updated, and read
//! back from the saved package.

use super::*;
use crate::commands::CommandExecutor;
use crate::Options;
use futures::executor::block_on;
use std::io::Write as _;

const W: &str = "xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\" xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\"";

/// The files `doc` is saved as.
fn unpack(doc: &WordDocument) -> Result<HashMap<String, Vec<u8>>, String> {
    use std::io::Read;
    let bytes = doc.export_docx().map_err(|error| error.to_string())?;
    let mut archive =
        zip::ZipArchive::new(std::io::Cursor::new(bytes)).map_err(|error| error.to_string())?;
    let mut files = HashMap::new();
    for index in 0..archive.len() {
        let mut file = archive.by_index(index).map_err(|error| error.to_string())?;
        let mut contents = Vec::new();
        file.read_to_end(&mut contents)
            .map_err(|error| error.to_string())?;
        files.insert(
            file.name().map_err(|err| err.to_string())?.into_owned(),
            contents,
        );
    }
    Ok(files)
}

fn package(body: &str, extra: &[(&str, &str)]) -> Vec<u8> {
    let document = format!("<?xml version=\"1.0\" encoding=\"UTF-8\"?><w:document {W}><w:body>{body}<w:sectPr><w:pgSz w:w=\"11906\" w:h=\"16838\"/></w:sectPr></w:body></w:document>");
    let mut parts: Vec<(String, String)> = vec![
        (
            "[Content_Types].xml".into(),
            concat!(
                "<?xml version=\"1.0\" encoding=\"UTF-8\"?><Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\">",
                "<Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/>",
                "<Default Extension=\"xml\" ContentType=\"application/xml\"/>",
                "<Override PartName=\"/word/document.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml\"/>",
                "<Override PartName=\"/word/styles.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.wordprocessingml.styles+xml\"/>",
                "<Override PartName=\"/word/settings.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.wordprocessingml.settings+xml\"/>",
                "<Override PartName=\"/docProps/core.xml\" ContentType=\"application/vnd.openxmlformats-package.core-properties+xml\"/>",
                "<Override PartName=\"/docProps/app.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.extended-properties+xml\"/>",
                "<Override PartName=\"/word/header1.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.wordprocessingml.header+xml\"/>",
                "</Types>"
            )
            .into(),
        ),
        (
            "_rels/.rels".into(),
            concat!(
                "<?xml version=\"1.0\" encoding=\"UTF-8\"?><Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">",
                "<Relationship Id=\"rId1\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument\" Target=\"word/document.xml\"/>",
                "<Relationship Id=\"rId2\" Type=\"http://schemas.openxmlformats.org/package/2006/relationships/metadata/core-properties\" Target=\"docProps/core.xml\"/>",
                "<Relationship Id=\"rId3\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/extended-properties\" Target=\"docProps/app.xml\"/>",
                "</Relationships>"
            )
            .into(),
        ),
        (
            "word/_rels/document.xml.rels".into(),
            concat!(
                "<?xml version=\"1.0\" encoding=\"UTF-8\"?><Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">",
                "<Relationship Id=\"rId1\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles\" Target=\"styles.xml\"/>",
                "<Relationship Id=\"rId2\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/settings\" Target=\"settings.xml\"/>",
                "</Relationships>"
            )
            .into(),
        ),
        (
            "word/styles.xml".into(),
            format!("<?xml version=\"1.0\" encoding=\"UTF-8\"?><w:styles {W}><w:style w:type=\"paragraph\" w:default=\"1\" w:styleId=\"a\"><w:name w:val=\"Normal\"/></w:style><w:style w:type=\"paragraph\" w:styleId=\"1\"><w:name w:val=\"heading 1\"/><w:basedOn w:val=\"a\"/><w:pPr><w:outlineLvl w:val=\"0\"/></w:pPr></w:style></w:styles>"),
        ),
        (
            "word/settings.xml".into(),
            format!("<?xml version=\"1.0\" encoding=\"UTF-8\"?><w:settings {W}><w:zoom w:percent=\"100\"/><w:docVars><w:docVar w:name=\"Client\" w:val=\"ACME\"/></w:docVars></w:settings>"),
        ),
        (
            "docProps/core.xml".into(),
            concat!(
                "<?xml version=\"1.0\" encoding=\"UTF-8\"?><cp:coreProperties xmlns:cp=\"http://schemas.openxmlformats.org/package/2006/metadata/core-properties\" xmlns:dc=\"http://purl.org/dc/elements/1.1/\" xmlns:dcterms=\"http://purl.org/dc/terms/\" xmlns:xsi=\"http://www.w3.org/2001/XMLSchema-instance\">",
                "<dc:title>業務委託契約書</dc:title><dc:creator>山田 太郎</dc:creator><cp:lastModifiedBy>佐藤</cp:lastModifiedBy><cp:revision>4</cp:revision>",
                "<dcterms:created xsi:type=\"dcterms:W3CDTF\">2026-04-01T00:30:00Z</dcterms:created>",
                "</cp:coreProperties>"
            )
            .into(),
        ),
        (
            "docProps/app.xml".into(),
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?><Properties xmlns=\"http://schemas.openxmlformats.org/officeDocument/2006/extended-properties\"><Company>Jade</Company><TotalTime>42</TotalTime></Properties>".into(),
        ),
        ("word/document.xml".into(), document),
    ];
    if extra.iter().any(|(path, _)| *path == "word/comments.xml") {
        for (path, content) in &mut parts {
            if path == "[Content_Types].xml" {
                *content = content.replace("</Types>", "<Override PartName=\"/word/comments.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.wordprocessingml.comments+xml\"/></Types>");
            } else if path == "word/_rels/document.xml.rels" {
                *content = content.replace("</Relationships>", "<Relationship Id=\"rIdComments\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/comments\" Target=\"comments.xml\"/></Relationships>");
            }
        }
    }
    for (path, content) in extra {
        parts.push((path.to_string(), content.to_string()));
    }
    let mut cursor = std::io::Cursor::new(Vec::new());
    {
        let mut zip = zip::ZipWriter::new(&mut cursor);
        let options = zip::write::SimpleFileOptions::default();
        for (path, content) in &parts {
            zip.start_file(path.as_str(), options).unwrap();
            zip.write_all(content.as_bytes()).unwrap();
        }
        zip.finish().unwrap();
    }
    cursor.into_inner()
}

fn load(bytes: &[u8]) -> WordDocument {
    block_on(WordDocument::load(bytes, &Options::default())).expect("load")
}

/// A complex field's XML.
fn field(code: &str, result: &str) -> String {
    format!(
        "<w:r><w:fldChar w:fldCharType=\"begin\"/></w:r><w:r><w:instrText xml:space=\"preserve\"> {} </w:instrText></w:r><w:r><w:fldChar w:fldCharType=\"separate\"/></w:r><w:r><w:t xml:space=\"preserve\">{}</w:t></w:r><w:r><w:fldChar w:fldCharType=\"end\"/></w:r>",
        code.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;"),
        result
    )
}

fn paragraph(content: &str) -> String {
    format!("<w:p>{content}</w:p>")
}

/// The fields of the saved body as (code, result).
fn saved_fields(doc: &WordDocument) -> Vec<(String, String)> {
    let files = unpack(doc).unwrap();
    let body = parse_part(&files, "word/document.xml").unwrap();
    let story = scan::scan_document(body.root());
    story
        .fields
        .iter()
        .map(|field| {
            (
                field.display_code(&story.fields).trim().to_string(),
                field.result_text.clone(),
            )
        })
        .collect()
}

fn result_of(doc: &WordDocument, code_prefix: &str) -> String {
    saved_fields(doc)
        .into_iter()
        .find(|(code, _)| code.starts_with(code_prefix))
        .map(|(_, result)| result)
        .unwrap_or_else(|| panic!("no field {code_prefix}: {:?}", saved_fields(doc)))
}

fn environment() -> FieldEnvironment {
    FieldEnvironment {
        now: FieldDateTime {
            year: 2026,
            month: 10,
            day: 21,
            hour: 14,
            minute: 5,
            second: 9,
            weekday: 3,
        },
        utc_offset_seconds: 9 * 3600,
        user_name: "Jade User".into(),
        user_initials: "JU".into(),
        user_address: "Tokyo".into(),
        file_name: Some("contract.docx".into()),
        file_path: Some("/Users/jade/contract.docx".into()),
        file_size: Some(20480),
        page_count: Some(3),
        japanese: true,
        ..FieldEnvironment::default()
    }
}

#[test]
fn field_updates_and_unlinks_are_independent_of_run_boundaries() {
    let children = [
        "<w:t>A</w:t>",
        "<w:fldChar w:fldCharType=\"begin\"/>",
        "<w:instrText> NUMPAGES </w:instrText>",
        "<w:fldChar w:fldCharType=\"separate\"/>",
        "<w:t>old</w:t>",
        "<w:fldChar w:fldCharType=\"end\"/>",
        "<w:t>Z</w:t>",
    ];
    for boundaries in 0..1 << (children.len() - 1) {
        let mut runs = String::from("<w:r><w:rPr><w:b/></w:rPr>");
        for (index, child) in children.iter().enumerate() {
            runs.push_str(child);
            if boundaries & (1 << index) != 0 {
                runs.push_str("</w:r><w:r><w:rPr><w:b/></w:rPr>");
            }
        }
        runs.push_str("</w:r>");
        let bytes = package(&paragraph(&runs), &[]);
        let mut doc = load(&bytes);
        update_fields(&mut doc, FieldScope::Document, &environment())
            .unwrap_or_else(|error| panic!("boundaries {boundaries}: {error}"));
        assert_eq!(
            saved_fields(&doc),
            [("NUMPAGES".into(), "3".into())],
            "boundaries {boundaries}"
        );
        let files = unpack(&doc).unwrap();
        let xml = parse_part(&files, "word/document.xml").unwrap();
        assert_eq!(
            scan::scan_document(xml.root()).paragraphs[0].text,
            "A3Z",
            "boundaries {boundaries}"
        );

        let mut doc = load(&bytes);
        unlink_fields(&mut doc, FieldScope::Document)
            .unwrap_or_else(|error| panic!("boundaries {boundaries}: {error}"));
        assert!(saved_fields(&doc).is_empty(), "boundaries {boundaries}");
        let files = unpack(&doc).unwrap();
        let xml = parse_part(&files, "word/document.xml").unwrap();
        assert_eq!(
            scan::scan_document(xml.root()).paragraphs[0].text,
            "AoldZ",
            "boundaries {boundaries}"
        );

        let mut doc = load(&bytes);
        edit_field_code(
            &mut doc,
            SelectionRange::collapsed(TextPosition::new(0, 1)),
            "USERNAME",
            &environment(),
        )
        .unwrap_or_else(|error| panic!("boundaries {boundaries}: {error}"));
        assert_eq!(saved_text(&doc), "AJade UserZ", "boundaries {boundaries}");
        assert_eq!(
            saved_fields(&doc),
            [("USERNAME".into(), "Jade User".into())]
        );
    }
}

fn saved_text(doc: &WordDocument) -> String {
    let files = unpack(doc).unwrap();
    let xml = parse_part(&files, "word/document.xml").unwrap();
    scan::scan_document(xml.root())
        .paragraphs
        .iter()
        .map(|paragraph| paragraph.text.as_str())
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn changing_an_editable_field_to_a_computed_field_updates_the_original_target() {
    let body = paragraph(&format!(
        "<w:r><w:t>A</w:t></w:r>{}<w:r><w:t>:</w:t></w:r>{}<w:r><w:t>Z</w:t></w:r>",
        field("MERGEFIELD name", "old value"),
        field("USERNAME", "untouched")
    ));
    let mut doc = load(&package(&body, &[]));
    edit_field_code(
        &mut doc,
        SelectionRange::collapsed(TextPosition::new(0, 5)),
        "NUMPAGES",
        &environment(),
    )
    .unwrap();
    assert_eq!(saved_text(&doc), "A3:untouchedZ");
    assert_eq!(
        saved_fields(&doc),
        [
            ("NUMPAGES".into(), "3".into()),
            ("USERNAME".into(), "untouched".into())
        ]
    );
}

#[test]
fn only_windows_first_paint_refreshes_unlocked_dirty_contents() {
    use jade_docx_reader::word_platform::{
        set_word_layout_platform, word_layout_platform, WordLayoutPlatform,
    };

    let saved = word_layout_platform();
    for platform in [WordLayoutPlatform::Mac, WordLayoutPlatform::Windows] {
        for (attributes, dirty) in [
            ("", false),
            (r#" w:dirty="0""#, false),
            (r#" w:dirty="1" w:fldLock="true""#, false),
            (r#" w:dirty="true""#, true),
        ] {
            let toc = field(r#"TOC \o "1-1" \u"#, "Cached").replace(
                r#"w:fldCharType="begin""#,
                &format!(r#"w:fldCharType="begin"{attributes}"#),
            );
            let body = format!(
                "{}{}",
                paragraph(&toc),
                paragraph(r#"<w:pPr><w:pStyle w:val="1"/></w:pPr><w:r><w:t>Spring</w:t></w:r>"#),
            );
            let bytes = package(&body, &[]);
            set_word_layout_platform(platform);
            let edit = load(&bytes);
            let view = block_on(WordDocument::load_for_initial_render(
                &bytes,
                &Options::default(),
            ));
            set_word_layout_platform(saved);
            assert_eq!(saved_text(&edit), "Cached\nSpring");
            let mut view = view.unwrap();
            view.ensure_roundtrip_xml().unwrap();
            let text = saved_text(&view);
            if dirty && platform == WordLayoutPlatform::Windows {
                assert_eq!(text.matches("Spring").count(), 2, "{text}");
                assert!(!text.contains("Cached"));
                assert_eq!(view.field_blocks()[0].end, 1);
            } else {
                assert_eq!(text, "Cached\nSpring");
            }
            let reopened = load(&view.export_docx().unwrap());
            assert_eq!(saved_text(&reopened), text);
        }
    }
}

#[test]
fn deferred_grouped_fields_keep_raw_bindings_and_code_display_outside_text() {
    let body = paragraph(concat!(
        "<w:r><w:t>A</w:t><w:fldChar w:fldCharType=\"begin\"/>",
        "<w:instrText> NUMPAGES </w:instrText><w:fldChar w:fldCharType=\"separate\"/>",
        "<w:t>old</w:t><w:fldChar w:fldCharType=\"end\"/><w:t>Z</w:t></w:r>"
    ));
    let bytes = package(&body, &[]);
    let mut doc = futures::executor::block_on(WordDocument::load_for_initial_render(
        &bytes,
        &Options::default(),
    ))
    .unwrap();
    assert!(doc.ensure_roundtrip_xml().unwrap());
    let display = field_code_display(
        &doc,
        &FieldCodeView {
            all: true,
            toggled: HashSet::new(),
        },
    );
    let paragraph = doc.paragraph(0).unwrap();
    for run in &paragraph.runs {
        if run.field.is_none() && !run.text.is_empty() {
            assert!(!display.contains_key(&run.node_id.unwrap()));
        }
    }
    assert_eq!(
        display
            .values()
            .map(|(_, code)| &**code)
            .collect::<HashSet<_>>(),
        HashSet::from(["{ NUMPAGES }"])
    );
    edit_field_code(
        &mut doc,
        SelectionRange::collapsed(TextPosition::new(0, 1)),
        "USERNAME",
        &environment(),
    )
    .unwrap();
    assert_eq!(saved_text(&doc), "AJade UserZ");
}

#[test]
fn grouped_fields_keep_adjacent_results_locks_and_dirty_flags() {
    let body = paragraph(concat!(
        "<w:r><w:rPr><w:b/></w:rPr><w:t>A</w:t>",
        "<w:fldChar w:fldCharType=\"begin\" w:fldLock=\"true\" w:dirty=\"true\"/>",
        "<w:instrText> NUMPAGES </w:instrText><w:fldChar w:fldCharType=\"separate\"/>",
        "<w:t>locked</w:t><w:fldChar w:fldCharType=\"end\"/><w:t>:</w:t>",
        "<w:fldChar w:fldCharType=\"begin\" w:dirty=\"true\"/>",
        "<w:instrText> USERNAME </w:instrText><w:fldChar w:fldCharType=\"separate\"/>",
        "<w:t>old</w:t><w:fldChar w:fldCharType=\"end\"/><w:t>Z</w:t></w:r>"
    ));
    let bytes = package(&body, &[]);
    let mut doc = load(&bytes);
    update_fields(&mut doc, FieldScope::Document, &environment()).unwrap();
    assert_eq!(saved_text(&doc), "Alocked:Jade UserZ");
    let files = unpack(&doc).unwrap();
    let xml = parse_part(&files, "word/document.xml").unwrap();
    let fields = scan::scan_document(xml.root()).fields;
    assert!(fields[0].locked);
    assert!(!fields[1].locked);
    assert_eq!(xml.to_string().unwrap().matches("w:dirty=").count(), 1);

    let mut doc = load(&bytes);
    assert_eq!(
        set_fields_locked(&mut doc, FieldScope::Document, true).unwrap(),
        1
    );
    let files = unpack(&doc).unwrap();
    let xml = parse_part(&files, "word/document.xml").unwrap();
    assert!(scan::scan_document(xml.root())
        .fields
        .iter()
        .all(|field| field.locked));
    assert_eq!(saved_text(&doc), "Alocked:oldZ");
    assert_eq!(unlink_fields(&mut doc, FieldScope::Document).unwrap(), 2);
    assert!(saved_fields(&doc).is_empty());
    assert_eq!(saved_text(&doc), "Alocked:oldZ");
}

#[test]
fn selection_distinguishes_fields_and_surrounding_text_in_one_run() {
    let body = paragraph(concat!(
        "<w:r><w:t>前</w:t><w:fldChar w:fldCharType=\"begin\"/>",
        "<w:instrText> NUMPAGES </w:instrText><w:fldChar w:fldCharType=\"separate\"/>",
        "<w:t>one</w:t><w:fldChar w:fldCharType=\"end\"/><w:t>:</w:t>",
        "<w:fldChar w:fldCharType=\"begin\"/><w:instrText> USERNAME </w:instrText>",
        "<w:fldChar w:fldCharType=\"separate\"/><w:t>two</w:t>",
        "<w:fldChar w:fldCharType=\"end\"/><w:t>後</w:t></w:r>"
    ));
    let bytes = package(&body, &[]);
    // The caret counts the first field's result.
    let caret = SelectionRange::collapsed(TextPosition::new(0, "前one:".len()));
    let mut doc = load(&bytes);
    assert_eq!(
        fields_at(&doc, caret)
            .iter()
            .map(|field| field.name.as_str())
            .collect::<Vec<_>>(),
        ["USERNAME"]
    );
    assert!(fields_at(&doc, SelectionRange::collapsed(TextPosition::new(0, 0))).is_empty());
    update_fields(&mut doc, FieldScope::Selection(caret), &environment()).unwrap();
    assert_eq!(saved_text(&doc), "前one:Jade User後");
    let mut doc = load(&bytes);
    assert_eq!(
        set_fields_locked(&mut doc, FieldScope::Selection(caret), true).unwrap(),
        1
    );
    let files = unpack(&doc).unwrap();
    let xml = parse_part(&files, "word/document.xml").unwrap();
    let story = scan::scan_document(xml.root());
    assert!(!story.fields[0].locked);
    assert!(story.fields[1].locked);
    let mut doc = load(&bytes);
    unlink_fields(&mut doc, FieldScope::Selection(caret)).unwrap();
    assert_eq!(saved_text(&doc), "前one:two後");
    assert_eq!(saved_fields(&doc), [("NUMPAGES".into(), "one".into())]);
    let mut doc = load(&bytes);
    edit_field_code(&mut doc, caret, "NUMPAGES", &environment()).unwrap();
    assert_eq!(saved_text(&doc), "前one:3後");
}

#[test]
fn merge_format_counts_only_the_field_result_in_shared_runs() {
    let body = paragraph(concat!(
        "<w:r><w:rPr><w:b/></w:rPr><w:t>outside</w:t>",
        "<w:fldChar w:fldCharType=\"begin\"/><w:instrText> USERNAME \\* MERGEFORMAT </w:instrText>",
        "<w:fldChar w:fldCharType=\"separate\"/><w:t>a</w:t></w:r>",
        "<w:r><w:rPr><w:i/></w:rPr><w:t>bc</w:t><w:fldChar w:fldCharType=\"end\"/><w:t>Z</w:t></w:r>"
    ));
    let mut doc = load(&package(&body, &[]));
    update_fields(&mut doc, FieldScope::Document, &environment()).unwrap();
    assert_eq!(saved_text(&doc), "outsideJade UserZ");
    let files = unpack(&doc).unwrap();
    let xml = parse_part(&files, "word/document.xml").unwrap();
    let field = &scan::scan_document(xml.root()).fields[0];
    assert_eq!(
        field
            .result_runs
            .iter()
            .map(|run| run.characters)
            .collect::<Vec<_>>(),
        [1, 8]
    );
    for (result, property) in field.result_runs.iter().zip(["w:b", "w:i"]) {
        let run = write::find_element(xml.root(), result.id).unwrap();
        assert!(write::run_properties(run)
            .unwrap()
            .children
            .iter()
            .any(|child| matches!(child, XmlNode::Element(element) if element.name == property)));
    }
}

#[test]
fn grouped_nested_field_operands_update_without_losing_surrounding_text() {
    let body = paragraph(concat!(
        "<w:r><w:t>A</w:t><w:fldChar w:fldCharType=\"begin\"/>",
        "<w:instrText> IF </w:instrText><w:fldChar w:fldCharType=\"begin\"/>",
        "<w:instrText> NUMPAGES </w:instrText><w:fldChar w:fldCharType=\"separate\"/>",
        "<w:t>1</w:t><w:fldChar w:fldCharType=\"end\"/>",
        "<w:instrText> &gt; 2 yes no </w:instrText><w:fldChar w:fldCharType=\"separate\"/>",
        "<w:t>old</w:t><w:fldChar w:fldCharType=\"end\"/><w:t>Z</w:t></w:r>"
    ));
    let bytes = package(&body, &[]);
    let mut doc = load(&bytes);
    update_fields(&mut doc, FieldScope::Document, &environment()).unwrap();
    assert_eq!(saved_text(&doc), "AyesZ");
    assert_eq!(result_of(&doc, "NUMPAGES"), "3");
    assert_eq!(saved_fields(&doc).len(), 2);
    unlink_fields(&mut doc, FieldScope::Document).unwrap();
    assert!(saved_fields(&doc).is_empty());
    assert_eq!(saved_text(&doc), "AyesZ");
}

#[test]
fn grouped_instruction_only_fields_can_be_unlinked_or_given_results() {
    let body = paragraph(concat!(
        "<w:r><w:t>A</w:t><w:fldChar w:fldCharType=\"begin\"/>",
        "<w:instrText> NUMPAGES </w:instrText><w:fldChar w:fldCharType=\"end\"/>",
        "<w:t>Z</w:t></w:r>"
    ));
    let bytes = package(&body, &[]);
    let mut doc = load(&bytes);
    unlink_fields(&mut doc, FieldScope::Document).unwrap();
    assert_eq!(saved_text(&doc), "AZ");
    assert!(saved_fields(&doc).is_empty());
    let mut doc = load(&bytes);
    update_fields(&mut doc, FieldScope::Document, &environment()).unwrap();
    assert_eq!(saved_text(&doc), "A3Z");
    assert_eq!(saved_fields(&doc), [("NUMPAGES".into(), "3".into())]);
}

#[test]
fn field_updates_refresh_each_selected_unlocked_table_of_contents() {
    let heading = "<w:p><w:pPr><w:pStyle w:val=\"1\"/></w:pPr><w:r><w:t>Heading</w:t></w:r></w:p>";
    for locked in [false, true] {
        let first = field("TOC \\o \"1-1\"", "first");
        let first = if locked {
            first.replace(
                "w:fldCharType=\"begin\"",
                "w:fldCharType=\"begin\" w:fldLock=\"true\"",
            )
        } else {
            first
        };
        let body = [
            paragraph(&first),
            heading.into(),
            heading.replace("Heading", "Second heading"),
            paragraph(&field("TOC \\o \"1-1\" \\n", "second")),
        ]
        .concat();
        let bytes = package(&body, &[]);
        for (scope, first_selected, second_selected) in [
            (FieldScope::Document, true, true),
            (
                FieldScope::Selection(SelectionRange::collapsed(TextPosition::new(0, 1))),
                true,
                false,
            ),
            (
                FieldScope::Selection(SelectionRange::collapsed(TextPosition::new(3, 1))),
                false,
                true,
            ),
        ] {
            let mut doc = load(&bytes);
            update_fields(&mut doc, scope, &environment()).unwrap();
            let tocs: Vec<_> = saved_fields(&doc)
                .into_iter()
                .filter(|(code, _)| code.starts_with("TOC"))
                .collect();
            assert_eq!(tocs.len(), 2);
            if first_selected && !locked {
                assert!(
                    tocs[0].1.contains("Second heading") && tocs[0].1.contains('\t'),
                    "{locked} {scope:?}: {tocs:?}"
                );
            } else {
                assert_eq!(tocs[0].1, "first", "{locked} {scope:?}");
            }
            if second_selected {
                assert!(
                    tocs[1].1.contains("Second heading") && !tocs[1].1.contains('\t'),
                    "{locked} {scope:?}: {tocs:?}"
                );
            } else {
                assert_eq!(tocs[1].1, "second", "{locked} {scope:?}");
            }
        }
    }
}

#[test]
fn updating_a_multiline_field_preserves_the_ending_section_break() {
    for first_properties in ["", "<w:pPr><w:keepNext/></w:pPr>"] {
        let body = format!(concat!(
            "<w:p>{}<w:r><w:t>A</w:t><w:fldChar w:fldCharType=\"begin\"/>",
            "<w:instrText> NUMPAGES </w:instrText><w:fldChar w:fldCharType=\"separate\"/><w:t>old</w:t></w:r></w:p>",
            "<w:p><w:pPr><w:sectPr><w:type w:val=\"continuous\"/><w:pgSz w:w=\"15840\" w:h=\"12240\" w:orient=\"landscape\"/></w:sectPr></w:pPr>",
            "<w:r><w:t>more</w:t><w:fldChar w:fldCharType=\"end\"/><w:t>Z</w:t></w:r></w:p>"
        ), first_properties);
        let mut doc = load(&package(&body, &[]));
        update_fields(&mut doc, FieldScope::Document, &environment()).unwrap();
        assert_eq!(saved_text(&doc), "A3Z");
        let files = unpack(&doc).unwrap();
        let xml = parse_part(&files, "word/document.xml")
            .unwrap()
            .to_string()
            .unwrap();
        assert!(xml.contains("<w:type w:val=\"continuous\"/>"));
        assert!(xml.contains("w:orient=\"landscape\""));
        assert_eq!(xml.matches("<w:sectPr>").count(), 2);
        if !first_properties.is_empty() {
            assert!(xml.contains("<w:keepNext/>"));
        }
        let doc = load(&doc.export_docx().unwrap());
        assert_eq!(saved_text(&doc), "A3Z");
    }
}

fn content_control(block: &str) -> String {
    format!(concat!(
        "<w:sdt w:rsidR=\"00112233\"><w:sdtPr><w:alias w:val=\"Contents control\"/>",
        "<w:tag w:val=\"keep-me\"/><w:id w:val=\"42\"/>",
        "<w:docPartObj><w:docPartGallery w:val=\"Table of Contents\"/><w:docPartUnique/></w:docPartObj>",
        "</w:sdtPr><w:sdtContent><w:p><w:r><w:t>Contents title</w:t></w:r></w:p>{}</w:sdtContent></w:sdt>"
    ), block)
}

#[test]
fn regenerated_field_blocks_preserve_their_section_break() {
    use crate::word_document::FieldBlockLine;
    let section = concat!(
        "<w:sectPr w:rsidSect=\"00AABBCC\"><w:type w:val=\"nextPage\"/>",
        "<w:pgSz w:w=\"15840\" w:h=\"12240\" w:orient=\"landscape\"/>",
        "<w:pgMar w:left=\"720\" w:right=\"720\" w:gutter=\"360\"/>",
        "<w:pgNumType w:fmt=\"lowerRoman\" w:start=\"1\"/></w:sectPr>"
    );
    for (prefix, section_index, first_width) in [
        ("", 0, 792.0),
        (
            "<w:p><w:pPr><w:sectPr><w:pgSz w:w=\"10000\" w:h=\"14000\"/></w:sectPr></w:pPr><w:r><w:t>Before</w:t></w:r></w:p>",
            1,
            500.0,
        ),
    ] {
    for wrapped in [false, true] {
        for headings in 0..=2 {
            for operation in [
                "TOC-update",
                "TOC-replace",
                "TOC-fields",
                "INDEX",
                "INDEX-empty",
            ] {
                let kind = if operation.starts_with("TOC") {
                    "TOC"
                } else {
                    "INDEX"
                };
                let heading = (0..headings).map(|index| format!(
                "<w:p><w:pPr><w:pStyle w:val=\"1\"/></w:pPr><w:r><w:t>Heading {index}</w:t></w:r></w:p>"
            )).collect::<String>();
                let block = paragraph(&format!(
                    "<w:pPr>{section}</w:pPr>{}",
                    field(kind, "cached")
                ));
                let body = format!(
                    "{prefix}{}{}{}",
                    if wrapped {
                        content_control(&block)
                    } else {
                        block
                    },
                    heading,
                    paragraph("<w:r><w:t>After</w:t></w:r>")
                );
                let mut doc = load(&package(&body, &[]));
                assert_eq!(doc.document.as_ref().unwrap().sections.len(), section_index + 2);
                for _ in 0..2 {
                    match operation {
                        "TOC-update" => {
                            doc.update_table_of_contents_at(0).unwrap();
                        }
                        "TOC-replace" => {
                            doc.replace_table_of_contents(
                                0,
                                &crate::document::TocOptions::default(),
                                "dot",
                            )
                            .unwrap();
                        }
                        "TOC-fields" => {
                            update_fields(&mut doc, FieldScope::Document, &environment()).unwrap();
                        }
                        _ => {
                            let block = doc.field_blocks().pop().unwrap();
                            let lines = [
                                FieldBlockLine {
                                    text: "Alpha".into(),
                                    page: Some("1".into()),
                                    ..FieldBlockLine::default()
                                },
                                FieldBlockLine {
                                    text: "Beta".into(),
                                    ..FieldBlockLine::default()
                                },
                            ];
                            doc.replace_field_block(
                                &block,
                                kind,
                                if operation == "INDEX-empty" {
                                    &[]
                                } else {
                                    &lines
                                },
                            )
                            .unwrap();
                        }
                    }
                    let files = unpack(&doc).unwrap();
                    let xml = parse_part(&files, "word/document.xml")
                        .unwrap()
                        .to_string()
                        .unwrap();
                    assert!(xml.contains(section), "{operation} lost section properties");
                    assert_eq!(doc.document.as_ref().unwrap().sections.len(), section_index + 2);
                    assert_eq!(
                        doc.document
                            .as_ref()
                            .unwrap()
                            .page_settings
                            .as_ref()
                            .unwrap()
                            .width,
                        Some(first_width)
                    );
                    let block = doc.field_blocks().pop().unwrap();
                    for index in block.start..=block.end {
                        for tab in doc
                            .paragraph(index)
                            .unwrap()
                            .properties
                            .iter()
                            .flat_map(|p| &p.tabs)
                        {
                            // Word sets a table of contents' tab half a
                            // point inside the margin.
                            assert_eq!(
                                tab.position,
                                Some(if kind == "TOC" { 701.5 } else { 702.0 }),
                                "{operation}: tab width changed during regeneration"
                            );
                        }
                    }
                    assert_eq!(
                        doc.document.as_ref().unwrap().sections[section_index].end,
                        block.end + 1
                    );
                    doc = load(&doc.export_docx().unwrap());
                    assert_eq!(doc.document.as_ref().unwrap().sections.len(), section_index + 2);
                }
            }
        }
    }
    }
}

#[test]
fn inserted_field_tabs_follow_their_own_section() {
    use crate::word_document::FieldBlockLine;
    let landscape = concat!(
        "<w:sectPr><w:pgSz w:w=\"15840\" w:h=\"12240\" w:orient=\"landscape\"/>",
        "<w:pgMar w:left=\"720\" w:right=\"720\" w:gutter=\"360\"/></w:sectPr>"
    );
    for (ending, expected, section_count) in [(landscape, 702.0, 3), ("", 451.3, 2)] {
        let body = format!(concat!(
            "<w:p><w:pPr><w:sectPr><w:pgSz w:w=\"10000\" w:h=\"14000\"/></w:sectPr></w:pPr><w:r><w:t>Before</w:t></w:r></w:p>",
            "<w:p><w:r><w:t>Anchor</w:t></w:r></w:p>",
            "<w:p><w:pPr>{}</w:pPr><w:r><w:t>Tail</w:t></w:r></w:p>",
            "<w:p><w:pPr><w:pStyle w:val=\"1\"/></w:pPr><w:r><w:t>Heading</w:t></w:r>{}</w:p>"
        ), ending, field("XE \"Term\"", ""));
        for operation in ["TOC", "TOC-leader", "INDEX", "manual"] {
            let mut doc = load(&package(&body, &[]));
            match operation {
                "TOC" => {
                    doc.insert_table_of_contents(1, &crate::document::TocOptions::default())
                        .unwrap();
                }
                "TOC-leader" => {
                    doc.insert_table_of_contents_with_leader(
                        1,
                        &crate::document::TocOptions::default(),
                        "dot",
                    )
                    .unwrap();
                }
                "INDEX" => {
                    doc.insert_field_block(
                        1,
                        "INDEX",
                        &[FieldBlockLine {
                            text: "Term".into(),
                            page: Some("1".into()),
                            ..FieldBlockLine::default()
                        }],
                    )
                    .unwrap();
                }
                _ => {
                    doc.insert_manual_table_of_contents(
                        1,
                        "Contents",
                        &[(1, "Heading".into(), "1".into())],
                        "dot",
                    )
                    .unwrap();
                }
            }
            // Word sets a table of contents' tab half a point inside the
            // margin.
            let expected = if operation.contains("INDEX") {
                expected
            } else {
                expected - 0.5
            };
            for _ in 0..2 {
                assert_eq!(doc.document.as_ref().unwrap().sections.len(), section_count);
                let tabs = (0..doc.paragraph_count())
                    .filter_map(|index| doc.paragraph(index))
                    .flat_map(|p| p.properties.iter().flat_map(|p| &p.tabs))
                    .collect::<Vec<_>>();
                assert!(!tabs.is_empty(), "{operation}");
                for tab in tabs {
                    assert!(
                        tab.position
                            .is_some_and(|position| (position - expected).abs() < 0.001),
                        "{operation}: {tab:?} should end at {expected}"
                    );
                }
                doc = load(&doc.export_docx().unwrap());
            }
        }
    }
}

#[test]
fn updating_a_toc_preserves_its_original_instruction() {
    for headings in [false, true] {
        let code = "TOC \\o \"1-1\" \\h \\* MERGEFORMAT \\z";
        let heading = if headings {
            "<w:p><w:pPr><w:pStyle w:val=\"1\"/></w:pPr><w:r><w:t>Heading</w:t></w:r></w:p>"
        } else {
            ""
        };
        let mut doc = load(&package(
            &format!("{}{heading}", paragraph(&field(code, "cached"))),
            &[],
        ));
        for _ in 0..2 {
            update_fields(&mut doc, FieldScope::Document, &environment()).unwrap();
            assert_eq!(doc.tables_of_contents()[0].instruction, code);
            doc = load(&doc.export_docx().unwrap());
        }
    }
}

#[test]
fn invalid_field_block_replacement_keeps_the_original_document() {
    let mut doc = load(&package(&paragraph(&field("INDEX", "cached")), &[]));
    let before = saved_text(&doc);
    for instruction in ["", "  ", "INDEX\ninvalid"] {
        let block = doc.field_blocks().pop().unwrap();
        assert!(doc.replace_field_block(&block, instruction, &[]).is_err());
        assert_eq!(saved_text(&doc), before);
        assert_eq!(doc.field_blocks().len(), 1);
    }
}

#[test]
fn block_regeneration_rejects_destructive_ranges_and_keeps_other_fields_updatable() {
    let section = "<w:pPr><w:sectPr><w:type w:val=\"continuous\"/></w:sectPr></w:pPr>";
    let toc = field("TOC", "cached");
    for block in [
        paragraph(&format!("{toc}{}", field("NUMPAGES", "old"))),
        format!("<w:p>{section}<w:r><w:fldChar w:fldCharType=\"begin\"/><w:instrText> TOC </w:instrText><w:fldChar w:fldCharType=\"separate\"/><w:t>cached</w:t></w:r></w:p><w:p><w:r><w:fldChar w:fldCharType=\"end\"/></w:r></w:p>"),
        paragraph(&format!("<w:moveFromRangeStart w:id=\"9\" w:name=\"MovedText\"/>{toc}<w:moveFromRangeEnd w:id=\"9\"/>")),
    ] {
        let mut doc = load(&package(&format!("{block}{}", paragraph(&field("NUMPAGES", "old"))), &[]));
        let xml = || parse_part(&unpack(&doc).unwrap(), "word/document.xml").unwrap().to_string().unwrap();
        let before = xml();
        assert!(doc.update_table_of_contents_at(0).is_err());
        assert!(doc.replace_table_of_contents(0, &crate::document::TocOptions::default(), "dot").is_err());
        let block = doc.field_blocks()[0].clone();
        assert!(doc.replace_field_block(&block, "INDEX", &[]).is_err());
        let after = parse_part(&unpack(&doc).unwrap(), "word/document.xml").unwrap().to_string().unwrap();
        assert_eq!(after, before);
        update_fields(&mut doc, FieldScope::Document, &environment()).unwrap();
        assert_eq!(saved_fields(&doc)[0], ("TOC".into(), "cached".into()));
        assert_eq!(saved_fields(&doc).last().unwrap().1, environment().page_count.unwrap().to_string());
    }
}

#[test]
fn regenerated_fields_preserve_boundary_bookmark_ranges() {
    let body = paragraph(&format!(
        "<w:bookmarkStart w:id=\"7\" w:name=\"Around\"/><w:bookmarkStart w:id=\"8\" w:name=\"Prefix\"/><w:r><w:t>前</w:t></w:r><w:bookmarkEnd w:id=\"8\"/>{}<w:bookmarkStart w:id=\"9\" w:name=\"Suffix\"/><w:r><w:t>後</w:t></w:r><w:bookmarkEnd w:id=\"9\"/><w:bookmarkEnd w:id=\"7\"/>",
        field("TOC", "cached")
    ));
    let body = format!(
        "{body}{}",
        paragraph(&format!(
            "{}{}",
            field("REF Prefix", "old"),
            field("REF Suffix", "old")
        ))
    );
    for texts in [vec!["One"], vec!["One", "Two"]] {
        let mut doc = load(&package(&body, &[]));
        let block = doc.field_blocks()[0].clone();
        let lines: Vec<_> = texts
            .iter()
            .map(|text| crate::word_document::FieldBlockLine {
                text: (*text).into(),
                ..Default::default()
            })
            .collect();
        doc.replace_field_block(&block, "TOC", &lines).unwrap();
        let reopened = load(&doc.export_docx().unwrap());
        for document in [&doc, &reopened] {
            let model = document.document.as_ref().unwrap();
            assert_eq!(model.bookmarks.len(), 3);
            for (name, text) in [("Prefix", "前"), ("Suffix", "後")] {
                let bookmark = model.bookmarks.iter().find(|b| b.name == name).unwrap();
                assert_eq!(model.bookmark_display_text(bookmark).as_deref(), Some(text));
            }
            let around = model.bookmarks.iter().find(|b| b.name == "Around").unwrap();
            assert_eq!((around.start_paragraph, around.start_offset), (0, 0));
            assert_eq!(
                (around.end_paragraph, around.end_offset),
                (
                    texts.len() - 1,
                    texts.last().unwrap().len()
                        + "後".len()
                        + if texts.len() == 1 { "前".len() } else { 0 }
                )
            );
        }
        let xml = parse_part(&unpack(&doc).unwrap(), "word/document.xml")
            .unwrap()
            .to_string()
            .unwrap();
        for id in [7, 8, 9] {
            assert_eq!(
                xml.matches(&format!("w:bookmarkStart w:id=\"{id}\""))
                    .count(),
                1
            );
            assert_eq!(
                xml.matches(&format!("w:bookmarkEnd w:id=\"{id}\"")).count(),
                1
            );
        }
        update_fields(&mut doc, FieldScope::Document, &environment()).unwrap();
        let references: Vec<_> = saved_fields(&doc)
            .into_iter()
            .filter(|(code, _)| code.starts_with("REF "))
            .collect();
        assert_eq!(
            references,
            vec![
                ("REF Prefix".into(), "前".into()),
                ("REF Suffix".into(), "後".into())
            ]
        );
    }
}

#[test]
fn regenerated_fields_preserve_editing_exceptions_and_restrictions() {
    use crate::word_document::{EditingKind, EditingRestriction};
    for (attributes, editor) in [
        ("w:edGrp=\"everyone\"", "everyone"),
        (
            "w:ed=\"reviewer@example.com\" w:colFirst=\"2\" w:colLast=\"4\"",
            "reviewer@example.com",
        ),
    ] {
        for neighboring in [false, true] {
            let start = format!("<w:permStart w:id=\"7\" {attributes}/>");
            let end = "<w:permEnd w:id=\"7\"/>";
            let cached = field("TOC", "cached").replace("<w:r><w:t xml:space=\"preserve\">cached</w:t></w:r>", "<w:bookmarkStart w:id=\"7\" w:name=\"OldResult\"/><w:r><w:t>cached</w:t></w:r><w:bookmarkEnd w:id=\"7\"/>");
            let toc = paragraph(&format!(
                "{}<w:r><w:t>前</w:t></w:r>{cached}<w:r><w:t>後</w:t></w:r>{}",
                if neighboring { "" } else { &start },
                if neighboring { "" } else { end }
            ));
            let body = if neighboring {
                format!("{}{toc}{}", paragraph(&start), paragraph(end))
            } else {
                toc
            };
            let body = format!("{body}{}", paragraph("<w:r><w:t>Locked</w:t></w:r>"));
            for texts in [vec!["One"], vec!["One", "Two"]] {
                let mut doc = load(&package(&body, &[]));
                let restriction = EditingRestriction {
                    kind: Some(EditingKind::ReadOnly),
                    formatting: false,
                    enforced: true,
                    password: None,
                };
                doc.set_editing_restriction(Some(&restriction)).unwrap();
                let block = doc.field_blocks()[0].clone();
                let lines: Vec<_> = texts
                    .iter()
                    .map(|text| crate::word_document::FieldBlockLine {
                        text: (*text).into(),
                        ..Default::default()
                    })
                    .collect();
                doc.replace_field_block(&block, "TOC", &lines).unwrap();
                let reopened = load(&doc.export_docx().unwrap());
                for document in [&doc, &reopened] {
                    assert_eq!(document.editing_restriction(), Some(restriction.clone()));
                    let ranges = document.editable_ranges();
                    assert_eq!(ranges.len(), 1);
                    assert_eq!(ranges[0].id, "7");
                    assert_eq!(ranges[0].editors, editor);
                    assert_eq!(ranges[0].start, (0, 0));
                    let end = if neighboring {
                        (texts.len() + 1, 0)
                    } else {
                        (
                            texts.len() - 1,
                            texts.last().unwrap().len()
                                + "後".len()
                                + if texts.len() == 1 { "前".len() } else { 0 },
                        )
                    };
                    assert_eq!(ranges[0].end, end);
                    assert!(document
                        .restriction_allows("insert_text", Some((end.0 + 1, 0)))
                        .is_err());
                    assert!(document.document.as_ref().unwrap().bookmarks.is_empty());
                }
                let xml = parse_part(&unpack(&doc).unwrap(), "word/document.xml")
                    .unwrap()
                    .to_string()
                    .unwrap();
                assert!(xml.contains(&start));
                assert_eq!(xml.matches("<w:permStart ").count(), 1);
                assert_eq!(xml.matches("<w:permEnd ").count(), 1);
            }
        }
    }
}

#[test]
fn regenerating_a_field_rejects_removing_only_one_permission_endpoint() {
    let start = "<w:permStart w:id=\"7\" w:edGrp=\"everyone\"/>";
    let end = "<w:permEnd w:id=\"7\"/>";
    for body in [
        paragraph(&format!(
            "{start}{}",
            field("TOC", "cached").replace(
                "<w:r><w:fldChar w:fldCharType=\"end\"/>",
                &format!("{end}<w:r><w:fldChar w:fldCharType=\"end\"/>")
            )
        )),
        paragraph(&format!(
            "{}{end}",
            field("TOC", "cached").replace(
                "<w:r><w:t xml:space=\"preserve\">cached",
                &format!("{start}<w:r><w:t xml:space=\"preserve\">cached")
            )
        )),
        format!(
            "{}{}",
            paragraph(start),
            paragraph(&field("TOC", "cached").replace(
                "<w:r><w:fldChar w:fldCharType=\"end\"/>",
                &format!("{end}<w:r><w:fldChar w:fldCharType=\"end\"/>")
            ))
        ),
        format!(
            "{}{}",
            paragraph(&field("TOC", "cached").replace(
                "<w:r><w:t xml:space=\"preserve\">cached",
                &format!("{start}<w:r><w:t xml:space=\"preserve\">cached")
            )),
            paragraph(end)
        ),
    ] {
        let mut doc = load(&package(&body, &[]));
        let before = doc.export_docx().unwrap();
        assert!(doc
            .update_table_of_contents_at(0)
            .unwrap_err()
            .contains("one end"));
        assert_eq!(doc.export_docx().unwrap(), before);
    }
}

#[test]
fn regenerated_fields_preserve_surrounding_comments_and_their_metadata() {
    let comments = format!("<w:comments {W}><w:comment w:id=\"7\" w:author=\"Reviewer\" w:initials=\"R\"><w:p><w:r><w:t>Keep this comment</w:t></w:r></w:p></w:comment></w:comments>");
    let start = "<w:commentRangeStart w:id=\"7\"/>";
    let end = "<w:commentRangeEnd w:id=\"7\"/><w:r><w:rPr><w:rStyle w:val=\"CommentReference\"/></w:rPr><w:commentReference w:id=\"7\"/></w:r>";
    for neighboring in [false, true] {
        let cached = field("TOC", "cached").replace("<w:r><w:t xml:space=\"preserve\">cached</w:t></w:r>", "<w:bookmarkStart w:id=\"7\" w:name=\"OldResult\"/><w:r><w:t>cached</w:t></w:r><w:bookmarkEnd w:id=\"7\"/>");
        let toc = paragraph(&format!(
            "{}<w:r><w:t>前</w:t></w:r>{cached}<w:r><w:t>後</w:t></w:r>{}",
            if neighboring { "" } else { start },
            if neighboring { "" } else { end }
        ));
        let body = if neighboring {
            format!("{}{toc}{}", paragraph(start), paragraph(end))
        } else {
            toc
        };
        for texts in [vec!["One"], vec!["One", "Two"]] {
            let mut doc = load(&package(&body, &[("word/comments.xml", &comments)]));
            let original_comment = doc.comments.get("7").unwrap().clone();
            let block = doc.field_blocks()[0].clone();
            let lines: Vec<_> = texts
                .iter()
                .map(|text| crate::word_document::FieldBlockLine {
                    text: (*text).into(),
                    ..Default::default()
                })
                .collect();
            doc.replace_field_block(&block, "TOC", &lines).unwrap();
            let reopened = load(&doc.export_docx().unwrap());
            for document in [&doc, &reopened] {
                assert_eq!(document.comments.get("7"), Some(&original_comment));
                assert!(document.document.as_ref().unwrap().bookmarks.is_empty());
                let body = document.document.as_ref().unwrap().body.as_ref().unwrap();
                let last = body.elements.last().unwrap().as_paragraph().unwrap();
                assert_eq!(last.comment_markers.len(), 1);
                assert_eq!(last.comment_markers[0].id, "7");
                assert_eq!(
                    last.comment_markers[0].position,
                    if neighboring {
                        0
                    } else {
                        texts.last().unwrap().len()
                            + "後".len()
                            + if texts.len() == 1 { "前".len() } else { 0 }
                    }
                );
            }
            let xml = parse_part(&unpack(&doc).unwrap(), "word/document.xml")
                .unwrap()
                .to_string()
                .unwrap();
            for marker in ["commentRangeStart", "commentRangeEnd", "commentReference"] {
                assert_eq!(xml.matches(&format!("<w:{marker} w:id=\"7\"")).count(), 1);
            }
            assert!(xml.contains("CommentReference"));
        }
    }
}

#[test]
fn regenerated_fields_reject_detaching_a_comment_range_or_reference() {
    let start = "<w:commentRangeStart w:id=\"7\"/>";
    let end = "<w:commentRangeEnd w:id=\"7\"/>";
    let reference = "<w:r><w:commentReference w:id=\"7\"/></w:r>";
    for (prefix, cached, suffix) in [
        (start, format!("cached{end}"), reference.to_string()),
        ("", format!("{start}cached"), format!("{end}{reference}")),
        (start, format!("cached{reference}"), end.to_string()),
        ("", format!("{start}cached{end}"), reference.to_string()),
    ] {
        let body = paragraph(&format!(
            "{prefix}{}{suffix}",
            field("TOC", "cached").replace(
                "<w:r><w:t xml:space=\"preserve\">cached</w:t></w:r>",
                &format!(
                    "<w:r><w:t>cached</w:t></w:r>{}",
                    cached.replace("cached", "")
                )
            )
        ));
        let mut doc = load(&package(&body, &[]));
        let before = doc.export_docx().unwrap();
        assert!(doc
            .update_table_of_contents_at(0)
            .unwrap_err()
            .contains("one end or reference"));
        assert_eq!(doc.export_docx().unwrap(), before);
    }
}

#[test]
fn regenerated_toc_heading_anchors_do_not_reuse_retained_bookmark_ids_or_names() {
    for name in ["Around", "_Toc1"] {
        let body = format!(
            "{}<w:p><w:pPr><w:outlineLvl w:val=\"0\"/></w:pPr><w:r><w:t>Heading</w:t></w:r></w:p>",
            paragraph(&format!(
                "<w:bookmarkStart w:id=\"1\" w:name=\"{name}\"/>{}<w:bookmarkEnd w:id=\"1\"/>",
                field("TOC \\o \"1-3\" \\h \\u", "cached")
            ))
        );
        let mut doc = load(&package(&body, &[]));
        for _ in 0..2 {
            doc.update_table_of_contents_at(0).unwrap();
            doc = load(&doc.export_docx().unwrap());
            let model = doc.document.as_ref().unwrap();
            let retained = model.bookmarks.iter().find(|b| b.name == name).unwrap();
            assert_eq!(retained.id, "1");
            assert_eq!((retained.start_paragraph, retained.end_paragraph), (0, 0));
            let anchor = model
                .bookmarks
                .iter()
                .find(|b| b.start_paragraph == 1)
                .unwrap();
            assert_ne!(anchor.id, retained.id);
            assert_ne!(anchor.name, retained.name);
            let ids: std::collections::HashSet<_> = model.bookmarks.iter().map(|b| &b.id).collect();
            let names: std::collections::HashSet<_> =
                model.bookmarks.iter().map(|b| &b.name).collect();
            assert_eq!(ids.len(), model.bookmarks.len());
            assert_eq!(names.len(), model.bookmarks.len());
        }
    }
}

#[test]
fn regenerated_fields_keep_bookmark_endpoints_in_neighboring_paragraphs() {
    let body = format!(
        "{}{}{}",
        paragraph("<w:bookmarkStart w:id=\"7\" w:name=\"Across\"/><w:r><w:t>Before</w:t></w:r>"),
        paragraph(&format!(
            "<w:r><w:t>前</w:t></w:r>{}<w:r><w:t>後</w:t></w:r>",
            field("TOC", "cached")
        )),
        paragraph("<w:r><w:t>After</w:t></w:r><w:bookmarkEnd w:id=\"7\"/>")
    );
    let mut doc = load(&package(&body, &[]));
    let block = doc.field_blocks()[0].clone();
    let lines: Vec<_> = ["One", "Two"]
        .iter()
        .map(|text| crate::word_document::FieldBlockLine {
            text: (*text).into(),
            ..Default::default()
        })
        .collect();
    doc.replace_field_block(&block, "TOC", &lines).unwrap();
    let model = doc.document.as_ref().unwrap();
    let bookmark = model.bookmarks.iter().find(|b| b.name == "Across").unwrap();
    assert_eq!((bookmark.start_paragraph, bookmark.end_paragraph), (0, 3));
    let text = model.bookmark_display_text(bookmark).unwrap();
    for expected in ["Before", "前", "One", "Two", "後", "After"] {
        assert!(text.contains(expected), "{text}");
    }
    assert!(!text.contains("cached"));
}

#[test]
fn regenerating_a_field_rejects_removing_only_one_bookmark_endpoint() {
    let start = "<w:bookmarkStart w:id=\"7\" w:name=\"Partial\"/>";
    let end = "<w:bookmarkEnd w:id=\"7\"/>";
    for body in [
        paragraph(&format!(
            "{start}{}",
            field("TOC", "cached").replace(
                "<w:r><w:fldChar w:fldCharType=\"end\"/>",
                &format!("{end}<w:r><w:fldChar w:fldCharType=\"end\"/>")
            )
        )),
        paragraph(&format!(
            "{}{end}",
            field("TOC", "cached").replace(
                "<w:r><w:t xml:space=\"preserve\">cached",
                &format!("{start}<w:r><w:t xml:space=\"preserve\">cached")
            )
        )),
        format!(
            "{}{}",
            paragraph(start),
            paragraph(&field("TOC", "cached").replace(
                "<w:r><w:fldChar w:fldCharType=\"end\"/>",
                &format!("{end}<w:r><w:fldChar w:fldCharType=\"end\"/>")
            ))
        ),
        format!(
            "{}{}",
            paragraph(&field("TOC", "cached").replace(
                "<w:r><w:t xml:space=\"preserve\">cached",
                &format!("{start}<w:r><w:t xml:space=\"preserve\">cached")
            )),
            paragraph(end)
        ),
    ] {
        let mut doc = load(&package(&body, &[]));
        let before = doc.export_docx().unwrap();
        assert!(doc
            .update_table_of_contents_at(0)
            .unwrap_err()
            .contains("one end"));
        assert_eq!(doc.export_docx().unwrap(), before);
    }
}

#[test]
fn block_regeneration_keeps_surrounding_text_and_run_formatting() {
    for body in [
        format!("<w:p><w:pPr><w:jc w:val=\"center\"/></w:pPr><w:r><w:rPr><w:b/></w:rPr><w:t>前</w:t></w:r>{}<w:r><w:rPr><w:i/></w:rPr><w:t>後</w:t></w:r></w:p>", field("TOC", "cached")),
        paragraph("<w:r><w:rPr><w:b/></w:rPr><w:t>前</w:t><w:fldChar w:fldCharType=\"begin\"/><w:instrText> TOC </w:instrText><w:fldChar w:fldCharType=\"separate\"/><w:t>cached</w:t><w:fldChar w:fldCharType=\"end\"/><w:t>後</w:t></w:r>"),
        format!("<w:p><w:pPr><w:sectPr><w:type w:val=\"continuous\"/></w:sectPr></w:pPr><w:r><w:rPr><w:b/></w:rPr><w:t>前</w:t></w:r>{}<w:r><w:t>後</w:t></w:r></w:p>", field("TOC", "cached")),
    ] {
        for texts in [vec!["Entry one"], vec!["Entry one", "Entry two"]] {
            let mut doc = load(&package(&body, &[]));
            let block = doc.field_blocks()[0].clone();
            let lines: Vec<_> = texts.iter().map(|text| crate::word_document::FieldBlockLine {
                text: (*text).into(), ..Default::default()
            }).collect();
            let caret = doc.replace_field_block(&block, "TOC", &lines).unwrap();
            assert_eq!(saved_text(&doc), format!("前{}後", texts.join("\n")));
            let last_len = texts.last().unwrap().len() + if texts.len() == 1 { "前".len() } else { 0 };
            assert_eq!(caret.focus, TextPosition::new(texts.len() - 1, last_len));
            let xml = parse_part(&unpack(&doc).unwrap(), "word/document.xml").unwrap().to_string().unwrap();
            assert!(xml.contains("<w:b/>"));
            if body.contains("<w:sectPr>") {
                // The package also has a final body-level section definition.
                assert_eq!(xml.matches("<w:sectPr>").count(), 2);
                let body = doc.document.as_ref().unwrap().body.as_ref().unwrap();
                for (index, element) in body.elements.iter().take(texts.len()).enumerate() {
                    let has_section = element.as_paragraph().unwrap().properties.as_ref()
                        .and_then(|p| p.section.as_ref()).is_some();
                    assert_eq!(has_section, index + 1 == texts.len());
                }
            }
            if body.contains("w:jc") { assert!(xml.contains("<w:jc w:val=\"center\"/>")); }
            let reopened = load(&doc.export_docx().unwrap());
            assert_eq!(saved_text(&reopened), saved_text(&doc));
            assert_eq!(saved_fields(&reopened), saved_fields(&doc));
            assert_eq!(saved_fields(&doc).len(), 1);
        }
    }
}

#[test]
fn regenerated_field_caret_counts_special_hyphens_before_the_field() {
    let body = paragraph(&format!(
        "<w:r><w:noBreakHyphen/><w:softHyphen/></w:r>{}",
        field("TOC", "cached")
    ));
    let mut doc = load(&package(&body, &[]));
    let block = doc.field_blocks()[0].clone();
    let caret = doc
        .replace_field_block(
            &block,
            "TOC",
            &[crate::word_document::FieldBlockLine {
                text: "Entry".into(),
                ..Default::default()
            }],
        )
        .unwrap();
    let text: String = doc
        .paragraph(0)
        .unwrap()
        .runs
        .iter()
        .map(|run| run.text.as_str())
        .collect();
    assert_eq!(text, "\u{2011}\u{00ad}Entry");
    assert_eq!(
        caret.focus,
        TextPosition::new(0, "\u{2011}\u{00ad}Entry".len())
    );
}

#[test]
fn direct_toc_update_respects_the_field_lock() {
    let toc = field("TOC", "cached").replace(
        "w:fldCharType=\"begin\"",
        "w:fldCharType=\"begin\" w:fldLock=\"true\"",
    );
    let mut doc = load(&package(&paragraph(&toc), &[]));
    assert!(doc
        .update_table_of_contents_at(0)
        .unwrap_err()
        .contains("locked"));
    assert_eq!(saved_fields(&doc), vec![("TOC".into(), "cached".into())]);
    assert!(fields_at(&doc, SelectionRange::collapsed(TextPosition::new(0, 0)))[0].locked);
}

fn assert_content_control(doc: &WordDocument, expected_result: &str) {
    let document = doc.document.as_ref().unwrap();
    assert_eq!(
        document.sections.last().unwrap().end,
        document.body.as_ref().unwrap().elements.len(),
        "section ranges must cover the regenerated field and following content"
    );
    let files = unpack(doc).unwrap();
    let xml = parse_part(&files, "word/document.xml")
        .unwrap()
        .to_string()
        .unwrap();
    for retained in [
        "<w:sdt w:rsidR=\"00112233\">",
        "<w:alias w:val=\"Contents control\"/>",
        "<w:tag w:val=\"keep-me\"/>",
        "<w:id w:val=\"42\"/>",
        "<w:docPartGallery w:val=\"Table of Contents\"/>",
        "<w:docPartUnique/>",
    ] {
        assert!(xml.contains(retained), "missing {retained}: {xml}");
    }
    let content = xml
        .split_once("<w:sdtContent>")
        .unwrap()
        .1
        .split_once("</w:sdtContent>")
        .unwrap()
        .0;
    assert!(content.contains("Contents title"));
    assert!(content.contains(expected_result));
    assert!(!content.contains("Before"));
    assert!(!content.contains("After"));
    assert_eq!(xml.matches("<w:sdt ").count(), 1);
    assert!(saved_text(doc).starts_with("Before\nContents title\n"));
    assert!(saved_text(doc).ends_with("After"));
}

#[test]
fn updates_and_replaces_toc_inside_content_control_without_losing_metadata() {
    for headings in [false, true] {
        let heading = if headings {
            "<w:p><w:pPr><w:pStyle w:val=\"1\"/></w:pPr><w:r><w:t>First heading</w:t></w:r></w:p><w:p><w:pPr><w:pStyle w:val=\"1\"/></w:pPr><w:r><w:t>Second heading</w:t></w:r></w:p>"
        } else {
            ""
        };
        let body = format!(
            "{}{}{}{}",
            paragraph("<w:r><w:t>Before</w:t></w:r>"),
            content_control(&paragraph(&field("TOC \\o \"1-1\" \\n", "cached"))),
            heading,
            paragraph("<w:r><w:t>After</w:t></w:r>")
        );
        let mut doc = load(&package(&body, &[]));
        assert_eq!(doc.tables_of_contents().len(), 1);
        for _ in 0..2 {
            update_fields(&mut doc, FieldScope::Document, &environment()).unwrap();
            assert_eq!(doc.tables_of_contents().len(), 1);
            assert_eq!(
                saved_fields(&doc)
                    .iter()
                    .filter(|(code, _)| code.starts_with("TOC"))
                    .count(),
                1
            );
            assert_content_control(
                &doc,
                if headings {
                    "Second heading"
                } else {
                    "w:fldCharType=\"begin\""
                },
            );
            assert!(!saved_text(&doc).contains("cached"));
            doc = load(&doc.export_docx().unwrap());
        }
        let options = crate::document::parse_toc_switches("TOC \\o \"1-1\" \\n");
        doc.replace_table_of_contents(0, &options, "hyphen")
            .unwrap();
        assert_content_control(
            &doc,
            if headings {
                "Second heading"
            } else {
                "w:fldCharType=\"begin\""
            },
        );
    }
}

#[test]
fn replacing_other_field_blocks_keeps_content_control() {
    use crate::word_document::FieldBlockLine;
    let body = format!(
        "{}{}{}",
        paragraph("<w:r><w:t>Before</w:t></w:r>"),
        content_control(&paragraph(&field("INDEX", "cached"))),
        paragraph("<w:r><w:t>After</w:t></w:r>")
    );
    let mut doc = load(&package(&body, &[]));
    let block = doc.field_blocks().pop().unwrap();
    doc.replace_field_block(
        &block,
        "INDEX \\h A",
        &[
            FieldBlockLine {
                text: "Alpha".into(),
                ..FieldBlockLine::default()
            },
            FieldBlockLine {
                text: "Beta".into(),
                ..FieldBlockLine::default()
            },
        ],
    )
    .unwrap();
    assert_content_control(&doc, "Beta");
    assert_eq!(
        saved_text(&doc),
        "Before\nContents title\nAlpha\nBeta\nAfter"
    );
    let mut doc = load(&doc.export_docx().unwrap());
    let block = doc.field_blocks().pop().unwrap();
    doc.replace_field_block(&block, "INDEX", &[]).unwrap();
    assert_content_control(&doc, "w:fldCharType=\"begin\"");
    assert_eq!(doc.field_blocks().len(), 1);
}

#[test]
fn update_evaluates_merge_fields_for_the_previewed_recipient() {
    use crate::word_document::mail_merge::{MergeData, MergeRequest};
    let body = [
        paragraph(&field("MERGEFIELD Name \\b \"Dear \"", "old")),
        paragraph(&field("MERGEREC", "old")),
    ]
    .concat();
    let mut doc = load(&package(&body, &[]));
    let data = MergeData::from_rows(vec![
        vec!["Name".to_string()],
        vec!["Aoki".to_string()],
        vec!["Baba".to_string()],
    ]);
    let env = FieldEnvironment {
        merge: Some((MergeRequest::all(data), 1)),
        ..environment()
    };
    update_fields(&mut doc, FieldScope::Document, &env).unwrap();
    assert_eq!(result_of(&doc, "MERGEFIELD"), "Dear Baba");
    assert_eq!(result_of(&doc, "MERGEREC"), "2");
}

#[test]
fn update_evaluates_each_kind_as_word_does() {
    let body = [
        paragraph(&field("AUTHOR", "old")),
        paragraph(&field("TITLE \\* Upper", "old")),
        paragraph(&field("DOCPROPERTY Company", "old")),
        paragraph(&field("DOCVARIABLE Client", "old")),
        paragraph(&field("DOCVARIABLE Missing", "old")),
        paragraph(&field("DATE \\@ \"ggge年M月d日\"", "old")),
        paragraph(&field("TIME \\@ \"H:mm\"", "old")),
        paragraph(&field("CREATEDATE \\@ \"yyyy/MM/dd HH:mm\"", "old")),
        paragraph(&field("USERNAME", "old")),
        paragraph(&field("USERINITIALS \\* Lower", "old")),
        paragraph(&field("FILENAME", "old")),
        paragraph(&field("FILENAME \\p", "old")),
        paragraph(&field("FILESIZE \\k", "old")),
        paragraph(&field("NUMPAGES \\* ROMAN", "old")),
        paragraph(&field("EDITTIME", "old")),
        paragraph(&field("REVNUM", "old")),
        paragraph(&field("LASTSAVEDBY", "old")),
        paragraph(&field("= 2 + 3 * 4", "old")),
        paragraph(&field("= 10 / 4 \\# \"0.00\"", "old")),
        paragraph(&field("= 1 / 0", "old")),
        paragraph(&field("QUOTE \"hello world\" \\* Caps", "old")),
        paragraph(&field("COMPARE 3 > 2", "old")),
        paragraph(&field("IF 3 > 2 \"yes\" \"no\"", "old")),
        paragraph(&field("SYMBOL 65", "old")),
        paragraph(&field("MERGEFIELD Name", "old")),
        paragraph(&field("SECTION", "old")),
        paragraph(&field("NUMWORDS", "old")),
        paragraph(&field("INFO Title", "old")),
        paragraph(&field("USERADDRESS", "old")),
        paragraph(&field("TEMPLATE", "old")),
        paragraph(&field("PRINTDATE", "old")),
        paragraph(&field("AUTOTEXTLIST \"pick one\" \\s Normal", "old")),
        paragraph(&field("Unknown", "old")),
    ]
    .concat();
    let mut doc = load(&package(&body, &[]));
    let written = update_fields(&mut doc, FieldScope::Document, &environment()).unwrap();
    assert!(written > 20, "{written}");
    let results = saved_fields(&doc);
    let expect = [
        ("AUTHOR", "山田 太郎"),
        ("TITLE", "業務委託契約書"),
        ("DOCPROPERTY Company", "Jade"),
        ("DOCVARIABLE Client", "ACME"),
        (
            "DOCVARIABLE Missing",
            "エラー! 文書変数が指定されていません。",
        ),
        ("DATE", "令和8年10月21日"),
        ("TIME", "14:05"),
        // 00:30 UTC is 09:30 in Tokyo.
        ("CREATEDATE", "2026/04/01 09:30"),
        ("USERNAME", "Jade User"),
        ("USERINITIALS", "ju"),
        ("FILENAME \\p", "/Users/jade/contract.docx"),
        ("FILENAME", "contract.docx"),
        ("FILESIZE", "20"),
        ("NUMPAGES", "III"),
        ("EDITTIME", "42"),
        ("REVNUM", "4"),
        ("LASTSAVEDBY", "佐藤"),
        ("= 2 + 3 * 4", "14"),
        ("= 10 / 4", "2.50"),
        ("= 1 / 0", "!0 で除算しました"),
        ("QUOTE", "Hello World"),
        ("COMPARE", "1"),
        ("IF", "yes"),
        ("SYMBOL", "A"),
        ("MERGEFIELD", "«Name»"),
        ("SECTION", "1"),
        ("INFO", "業務委託契約書"),
        ("USERADDRESS", "Tokyo"),
        ("TEMPLATE", "Normal.dotm"),
        ("PRINTDATE", "0000/00/00 0:00:00"),
        ("AUTOTEXTLIST", "pick one"),
        ("Unknown", "エラー! ブックマークが定義されていません。"),
    ];
    for (prefix, expected) in expect {
        let found = results
            .iter()
            .find(|(code, _)| {
                code.starts_with(prefix) && (prefix != "FILENAME" || !code.contains("\\p"))
            })
            .unwrap_or_else(|| panic!("no {prefix} in {results:?}"));
        assert_eq!(found.1, expected, "{prefix}");
    }
    let words = result_of(&doc, "NUMWORDS");
    assert!(words.parse::<usize>().is_ok(), "{words}");
}

#[test]
fn sequences_lists_styles_and_references_count_in_document_order() {
    let body = [
        "<w:p><w:pPr><w:pStyle w:val=\"1\"/></w:pPr><w:r><w:t>第一章</w:t></w:r></w:p>".to_string(),
        paragraph(&format!(
            "<w:r><w:t xml:space=\"preserve\">図 </w:t></w:r>{}",
            field("SEQ Figure \\* ARABIC", "9")
        )),
        paragraph(&format!(
            "<w:bookmarkStart w:id=\"1\" w:name=\"Second\"/>{}<w:bookmarkEnd w:id=\"1\"/>",
            field("SEQ Figure", "9")
        )),
        paragraph(&field("SEQ Figure \\c \\* roman", "9")),
        paragraph(&field("SEQ Figure \\r 10", "9")),
        paragraph(&field("SEQ Figure", "9")),
        paragraph(&field("SEQ Figure Second", "9")),
        paragraph(&field("SEQ Table \\h", "9")),
        paragraph(&format!(
            "{}{}",
            field("LISTNUM NumberDefault", "x"),
            field("LISTNUM", "x")
        )),
        paragraph(&field("LISTNUM LegalDefault \\l 2", "x")),
        paragraph(&field("STYLEREF \"見出し 1\"", "x")),
        paragraph(&field("STYLEREF 1", "x")),
        paragraph("<w:bookmarkStart w:id=\"2\" w:name=\"Price\"/><w:r><w:t>1,200</w:t></w:r><w:bookmarkEnd w:id=\"2\"/>"),
        paragraph(&field("REF Price", "x")),
        paragraph(&field("REF Price \\p", "x")),
        paragraph(&field("Price", "x")),
        paragraph(&field("= Price * 2 \\# \"#,##0\"", "x")),
        paragraph(&field("REF Nowhere", "x")),
        paragraph(&field("SET Greeting \"こんにちは\"", "")),
        paragraph(&field("REF Greeting", "x")),
        paragraph(&field("IF Greeting = \"こん*\" \"match\" \"none\"", "x")),
        paragraph(&field("AUTONUMLGL", "x")),
        paragraph(&field("AUTONUM", "x")),
    ]
    .concat();
    let mut doc = load(&package(&body, &[]));
    update_fields(&mut doc, FieldScope::Document, &environment()).unwrap();
    let results: Vec<String> = saved_fields(&doc).into_iter().map(|(_, r)| r).collect();
    assert_eq!(
        results,
        vec![
            "1",
            "2",
            "ii",
            "10",
            "11",
            "2",
            "",
            "1)",
            "a)",
            "1.1.",
            "第一章",
            "第一章",
            "1,200",
            "上",
            "1,200",
            "2,400",
            "エラー! 参照元が見つかりません。",
            "こんにちは",
            "こんにちは",
            "match",
            "1.",
            "2."
        ]
    );
}

#[test]
fn nested_fields_update_inside_out_and_tables_sum() {
    let table = concat!(
        "<w:tbl><w:tblGrid><w:gridCol/><w:gridCol/></w:tblGrid>",
        "<w:tr><w:tc><w:p><w:r><w:t>Item</w:t></w:r></w:p></w:tc><w:tc><w:p><w:r><w:t>Price</w:t></w:r></w:p></w:tc></w:tr>",
        "<w:tr><w:tc><w:p><w:r><w:t>A</w:t></w:r></w:p></w:tc><w:tc><w:p><w:r><w:t>100</w:t></w:r></w:p></w:tc></w:tr>",
        "<w:tr><w:tc><w:p><w:r><w:t>B</w:t></w:r></w:p></w:tc><w:tc><w:p><w:r><w:t>250</w:t></w:r></w:p></w:tc></w:tr>",
        "<w:tr><w:tc><w:p><w:r><w:t>Total</w:t></w:r></w:p></w:tc><w:tc><w:p>"
    )
    .to_string()
        + &field("=SUM(ABOVE) \\# \"¥#,##0\"", "0")
        + "</w:p></w:tc></w:tr></w:tbl>";
    let nested = format!(
        "<w:r><w:fldChar w:fldCharType=\"begin\"/></w:r><w:r><w:instrText xml:space=\"preserve\"> IF </w:instrText></w:r>{}<w:r><w:instrText xml:space=\"preserve\"> = 3 \"three pages\" \"other\" </w:instrText></w:r><w:r><w:fldChar w:fldCharType=\"separate\"/></w:r><w:r><w:t>stale</w:t></w:r><w:r><w:fldChar w:fldCharType=\"end\"/></w:r>",
        field("NUMPAGES", "1")
    );
    let body = format!("{table}{}", paragraph(&nested));
    let mut doc = load(&package(&body, &[]));
    update_fields(&mut doc, FieldScope::Document, &environment()).unwrap();
    // `#` with no digit reads as a space, as Word documents (`$###` → `$ 15`).
    assert_eq!(result_of(&doc, "=SUM(ABOVE)"), "¥  350");
    let fields = saved_fields(&doc);
    let outer = fields
        .iter()
        .find(|(code, _)| code.starts_with("IF"))
        .unwrap();
    assert_eq!(outer.0, "IF { NUMPAGES } = 3 \"three pages\" \"other\"");
    assert_eq!(outer.1, "three pages");
    // The nested result is written too.
    assert_eq!(result_of(&doc, "NUMPAGES"), "3");
}

#[test]
fn selection_updates_only_the_fields_it_touches() {
    let body = [
        paragraph(&format!(
            "<w:r><w:t xml:space=\"preserve\">A </w:t></w:r>{}",
            field("AUTHOR", "old")
        )),
        paragraph(&field("TITLE", "old")),
    ]
    .concat();
    let mut doc = load(&package(&body, &[]));
    let caret = SelectionRange::collapsed(TextPosition::new(0, 2));
    update_fields(&mut doc, FieldScope::Selection(caret), &environment()).unwrap();
    assert_eq!(result_of(&doc, "AUTHOR"), "山田 太郎");
    assert_eq!(result_of(&doc, "TITLE"), "old");
    let infos = fields_at(&doc, caret);
    assert_eq!(infos.len(), 1);
    assert_eq!(infos[0].name, "AUTHOR");
}

#[test]
fn locked_fields_keep_their_results_until_unlocked_and_unlink_leaves_text() {
    let body = paragraph(&field("AUTHOR", "old"));
    let mut doc = load(&package(&body, &[]));
    assert_eq!(
        set_fields_locked(&mut doc, FieldScope::Document, true).unwrap(),
        1
    );
    update_fields(&mut doc, FieldScope::Document, &environment()).unwrap();
    assert_eq!(result_of(&doc, "AUTHOR"), "old");
    assert!(fields_at(&doc, SelectionRange::collapsed(TextPosition::new(0, 0)))[0].locked);
    set_fields_locked(&mut doc, FieldScope::Document, false).unwrap();
    update_fields(&mut doc, FieldScope::Document, &environment()).unwrap();
    assert_eq!(result_of(&doc, "AUTHOR"), "山田 太郎");
    unlink_fields(&mut doc, FieldScope::Document).unwrap();
    assert!(saved_fields(&doc).is_empty());
    let text: String = doc
        .paragraph(0)
        .unwrap()
        .runs
        .iter()
        .map(|run| run.text.as_str())
        .collect();
    assert_eq!(text, "山田 太郎");
}

#[test]
fn inserts_and_edits_fields_from_their_codes() {
    let body = paragraph("<w:r><w:t xml:space=\"preserve\">Date: </w:t></w:r>");
    let mut doc = load(&package(&body, &[]));
    let mut selection = Some(SelectionRange::collapsed(TextPosition::new(0, 6)));
    insert_field(
        &mut doc,
        &mut selection,
        "DATE \\@ \"yyyy年M月d日\"",
        &environment(),
    )
    .unwrap();
    assert_eq!(result_of(&doc, "DATE"), "2026年10月21日");
    assert_eq!(selection.unwrap().focus, TextPosition::new(0, 6));
    // The saved code is the one typed.
    assert_eq!(saved_fields(&doc)[0].0, "DATE \\@ \"yyyy年M月d日\"");

    let mut selection = Some(SelectionRange::collapsed(TextPosition::new(0, 6)));
    insert_field(
        &mut doc,
        &mut selection,
        "IF { NUMPAGES } > 2 \"long\" \"short\"",
        &environment(),
    )
    .unwrap();
    assert_eq!(result_of(&doc, "IF"), "long");

    let caret = SelectionRange::collapsed(TextPosition::new(0, 6));
    let before = fields_at(&doc, caret);
    assert!(!before.is_empty());
    edit_field_code(&mut doc, caret, "USERNAME \\* Upper", &environment()).unwrap();
    let codes: Vec<String> = saved_fields(&doc)
        .into_iter()
        .map(|(code, _)| code)
        .collect();
    assert!(
        codes.iter().any(|code| code == "USERNAME \\* Upper"),
        "{codes:?}"
    );
    assert_eq!(result_of(&doc, "USERNAME"), "JADE USER");
}

#[test]
fn prompts_are_listed_and_answers_fill_ask_and_fillin() {
    let body = [
        paragraph(&field("ASK Name \"お名前は?\" \\d \"匿名\"", "")),
        paragraph(&field("REF Name", "x")),
        paragraph(&field("FILLIN \"部署は?\" \\d \"総務\"", "")),
    ]
    .concat();
    let mut doc = load(&package(&body, &[]));
    let prompts = field_prompts(&doc, FieldScope::Document);
    assert_eq!(prompts.len(), 2);
    assert_eq!(prompts[0].field, "ASK");
    assert_eq!(prompts[0].prompt, "お名前は?");
    assert_eq!(prompts[0].default, "匿名");
    assert_eq!(prompts[0].bookmark.as_deref(), Some("Name"));
    assert_eq!(prompts[1].prompt, "部署は?");
    let mut env = environment();
    env.prompt_answers
        .insert(prompts[0].key.clone(), "鈴木".into());
    env.prompt_answers
        .insert(prompts[1].key.clone(), "開発".into());
    update_fields(&mut doc, FieldScope::Document, &env).unwrap();
    assert_eq!(result_of(&doc, "REF Name"), "鈴木");
    assert_eq!(result_of(&doc, "FILLIN"), "開発");
}

#[test]
fn property_fields_read_and_write_document_properties() {
    let body = [
        paragraph(&field("AUTHOR \"Hanako\"", "old")),
        paragraph(&field("DOCPROPERTY \"Project Code\"", "old")),
        paragraph(&field("DOCPROPERTY Budget \\# \"#,##0\"", "old")),
    ]
    .concat();
    let mut doc = load(&package(&body, &[]));
    let mut properties = document_properties(&doc);
    assert_eq!(properties.title, "業務委託契約書");
    properties.custom.push(CustomProperty {
        name: "Project Code".into(),
        value: CustomValue::Text("JX-7".into()),
    });
    properties.custom.push(CustomProperty {
        name: "Budget".into(),
        value: CustomValue::Number(1500000.0),
    });
    set_document_properties(&mut doc, &properties).unwrap();
    update_fields(&mut doc, FieldScope::Document, &environment()).unwrap();
    assert_eq!(result_of(&doc, "AUTHOR"), "Hanako");
    assert_eq!(document_properties(&doc).author, "Hanako");
    assert_eq!(result_of(&doc, "DOCPROPERTY \"Project Code\""), "JX-7");
    assert_eq!(result_of(&doc, "DOCPROPERTY Budget"), "1,500,000");

    set_document_variables(&mut doc, &[("Client".into(), "Jade".into())]).unwrap();
    assert_eq!(
        document_variables(&doc),
        vec![("Client".to_string(), "Jade".to_string())]
    );
}

/// SUBJECT, KEYWORDS and COMMENTS read `dc:subject`, `cp:keywords` and
/// `dc:description`, honour `\*` case, and with an operand write the
/// property as Word does.
#[test]
fn subject_keywords_and_comments_fields_read_and_write_their_properties() {
    let body = [
        paragraph(&field("SUBJECT", "old")),
        paragraph(&field("KEYWORDS \\* Upper", "old")),
        paragraph(&field("COMMENTS", "old")),
    ]
    .concat();
    let mut doc = load(&package(&body, &[]));
    let mut properties = document_properties(&doc);
    properties.subject = "業務委託".into();
    properties.keywords = "contract, draft".into();
    properties.comments = "第2版".into();
    set_document_properties(&mut doc, &properties).unwrap();
    update_fields(&mut doc, FieldScope::Document, &environment()).unwrap();
    assert_eq!(result_of(&doc, "SUBJECT"), "業務委託");
    assert_eq!(result_of(&doc, "KEYWORDS"), "CONTRACT, DRAFT");
    assert_eq!(result_of(&doc, "COMMENTS"), "第2版");

    let rewrite = paragraph(&field("SUBJECT \"新しい件名\"", "old"));
    let mut doc = load(&package(&rewrite, &[]));
    update_fields(&mut doc, FieldScope::Document, &environment()).unwrap();
    assert_eq!(result_of(&doc, "SUBJECT"), "新しい件名");
    assert_eq!(document_properties(&doc).subject, "新しい件名");
}

/// AUTOTEXT shows a building block's text from the glossary document, and
/// Word's error for a name it does not hold.
#[test]
fn autotext_fields_show_glossary_entries() {
    let glossary = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?><w:glossaryDocument {W}><w:docParts><w:docPart><w:docPartPr><w:name w:val=\"Closing\"/></w:docPartPr><w:docPartBody><w:p><w:r><w:t>以上</w:t></w:r></w:p></w:docPartBody></w:docPart></w:docParts></w:glossaryDocument>"
    );
    let body = [
        paragraph(&field("AUTOTEXT Closing", "old")),
        paragraph(&field("AUTOTEXT Missing", "old")),
    ]
    .concat();
    let mut doc = load(&package(
        &body,
        &[("word/glossary/document.xml", &glossary)],
    ));
    update_fields(&mut doc, FieldScope::Document, &environment()).unwrap();
    assert_eq!(result_of(&doc, "AUTOTEXT Closing"), "以上");
    assert_eq!(
        result_of(&doc, "AUTOTEXT Missing"),
        "エラー! 定型句が定義されていません。"
    );
}

#[test]
fn headers_update_with_the_document_and_include_text_reads_local_files() {
    let header = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?><w:hdr {W}><w:p>{}</w:p></w:hdr>",
        field("STYLEREF 1", "old")
    );
    let body = [
        "<w:p><w:pPr><w:pStyle w:val=\"1\"/></w:pPr><w:r><w:t>概要</w:t></w:r></w:p>".to_string(),
        paragraph(&field("INCLUDETEXT \"notes.txt\"", "cached")),
        paragraph(&field("INCLUDETEXT \"missing.txt\"", "cached")),
        paragraph(&field("INCLUDEPICTURE \"logo.png\" \\d", "")),
    ]
    .concat();
    let mut doc = load(&package(&body, &[("word/header1.xml", &header)]));
    let mut env = environment();
    env.read_file = Some(Box::new(|path: &str| match path {
        "notes.txt" => Some("included line".as_bytes().to_vec()),
        "logo.png" => {
            let mut png = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".to_vec();
            png.extend_from_slice(&64u32.to_be_bytes());
            png.extend_from_slice(&32u32.to_be_bytes());
            Some(png)
        }
        _ => None,
    }));
    update_fields(&mut doc, FieldScope::Document, &env).unwrap();
    assert_eq!(
        result_of(&doc, "INCLUDETEXT \"notes.txt\""),
        "included line"
    );
    let files = unpack(&doc).unwrap();
    let body = String::from_utf8(files["word/document.xml"].clone()).unwrap();
    assert!(body.contains("r:embed="), "the picture is embedded");
    assert!(files
        .keys()
        .any(|path| path.starts_with("word/media/field")));
    assert_eq!(result_of(&doc, "INCLUDETEXT \"missing.txt\""), "cached");
    let files = unpack(&doc).unwrap();
    let header = String::from_utf8(files["word/header1.xml"].clone()).unwrap();
    assert!(header.contains(">概要<"), "{header}");
}

#[test]
fn field_commands_undo_and_redo_whole() {
    let body = paragraph(&field("AUTHOR", "old"));
    let mut doc = load(&package(&body, &[]));
    let mut selection = None;
    let mut executor = CommandExecutor::new();
    {
        let mut ctx = CommandContext::new(&mut doc, &mut selection);
        executor
            .execute(
                Box::new(FieldCommand::update(FieldScope::Document, environment())),
                &mut ctx,
            )
            .unwrap();
    }
    assert_eq!(result_of(&doc, "AUTHOR"), "山田 太郎");
    {
        let mut ctx = CommandContext::new(&mut doc, &mut selection);
        assert!(executor.undo(&mut ctx).unwrap());
    }
    assert_eq!(result_of(&doc, "AUTHOR"), "old");
    {
        let mut ctx = CommandContext::new(&mut doc, &mut selection);
        assert!(executor.redo(&mut ctx).unwrap());
    }
    assert_eq!(result_of(&doc, "AUTHOR"), "山田 太郎");
}

#[test]
fn code_display_shows_each_field_once_in_braces() {
    let body = paragraph(&format!(
        "<w:r><w:t xml:space=\"preserve\">p. </w:t></w:r>{}",
        field("PAGE \\* MERGEFORMAT", "3")
    ));
    let doc = load(&package(&body, &[]));
    let all = field_code_display(
        &doc,
        &FieldCodeView {
            all: true,
            toggled: HashSet::new(),
        },
    );
    let codes: HashSet<&str> = all.values().map(|(_, code)| &**code).collect();
    assert_eq!(codes, HashSet::from(["{ PAGE \\* MERGEFORMAT }"]));
    // Every run of the field maps to it: the markers, the code and the result.
    assert_eq!(all.len(), 5);
    // ⇧F9 on the field turns it back.
    let ids = field_toggle_ids(&doc, SelectionRange::collapsed(TextPosition::new(0, 3)));
    assert_eq!(ids.len(), 1);
    let toggled = field_code_display(
        &doc,
        &FieldCodeView {
            all: true,
            toggled: ids.iter().copied().collect(),
        },
    );
    assert!(toggled.is_empty());
    let one = field_code_display(
        &doc,
        &FieldCodeView {
            all: false,
            toggled: ids.into_iter().collect(),
        },
    );
    assert_eq!(one.len(), all.len());
}

/// A field over several paragraphs has its code in the first alone; the
/// others are in it to their last mark but one.
#[test]
fn code_display_shows_a_field_over_paragraphs_once() {
    let text = |text: &str| format!("<w:r><w:t>{text}</w:t></w:r>");
    let (open, close) = field("TOC \\o \"1-3\"", "一")
        .split_once(&text("一"))
        .map(|(open, close)| (open.to_string(), close.to_string()))
        .unwrap_or_else(|| {
            let whole = field("TOC \\o \"1-3\"", "一");
            let at = whole.rfind("<w:r><w:t").unwrap();
            let end = at + whole[at..].find("</w:r>").unwrap() + "</w:r>".len();
            (whole[..at].to_string(), whole[end..].to_string())
        });
    let body = [
        paragraph(&format!("{open}{}", text("一"))),
        paragraph(&text("二")),
        paragraph(&format!("{close}{}", text("後"))),
    ]
    .concat();
    let doc = load(&package(&body, &[]));
    let display = field_code_display(
        &doc,
        &FieldCodeView {
            all: true,
            toggled: HashSet::new(),
        },
    );
    let shown = |index: usize| -> Vec<Option<&str>> {
        doc.paragraph(index)
            .unwrap()
            .runs
            .iter()
            .map(|run| display.get(&run.node_id.unwrap()).map(|(_, code)| &**code))
            .collect()
    };
    let code = Some("{ TOC \\o \"1-3\" }");
    assert!(shown(0).iter().all(|text| *text == code), "{:?}", shown(0));
    assert_eq!(shown(1), [Some("")]);
    assert_eq!(shown(2), [Some(""), None]);
    let hides_mark: Vec<bool> = (0..3)
        .map(|index| display.contains_key(&doc.paragraph(index).unwrap().node_id.unwrap()))
        .collect();
    assert_eq!(hides_mark, [true, true, false]);
}

#[test]
fn shading_runs_are_those_of_the_field_the_selection_is_in() {
    let body = paragraph(concat!(
        "<w:r><w:t>前</w:t></w:r>",
        "<w:r><w:fldChar w:fldCharType=\"begin\"/></w:r>",
        "<w:r><w:instrText> USERNAME </w:instrText></w:r>",
        "<w:r><w:fldChar w:fldCharType=\"separate\"/></w:r>",
        "<w:r><w:t>two</w:t></w:r>",
        "<w:r><w:fldChar w:fldCharType=\"end\"/></w:r>",
        "<w:r><w:t>後</w:t></w:r>"
    ));
    let doc = load(&package(&body, &[]));
    let inside = SelectionRange::collapsed(TextPosition::new(0, "前".len()));
    let runs = field_shading_runs(&doc, inside);
    assert_eq!(runs.len(), 5, "begin, code, separate, result and end");
    // Every run the reader made of the field is among them.
    let paragraph = doc.paragraph(0).unwrap();
    assert!(paragraph
        .runs
        .iter()
        .filter(|run| run.field.is_some())
        .all(|run| run.node_id.is_some_and(|id| runs.contains(&id))));
    let outside = SelectionRange::collapsed(TextPosition::new(0, 0));
    assert!(field_shading_runs(&doc, outside).is_empty());
}

/// A header or a footer takes every reference the body does. An update finds
/// what it refers to in the body, and leaves it as it was inserted.
#[test]
fn a_header_takes_every_cross_reference() {
    use crate::word_document::{
        CrossReferenceForm, CrossReferenceKind as Kind, HeaderFooterRole, HeaderFooterVariant,
    };
    let body = concat!(
        "<w:p><w:pPr><w:pStyle w:val=\"1\"/></w:pPr><w:r><w:t>総則</w:t></w:r></w:p>",
        "<w:p><w:r><w:t>本文</w:t></w:r></w:p>",
    );
    let labels = HashMap::from([(0, "4".to_string())]);
    let pages = FieldEnvironment {
        japanese: false,
        paragraph_pages: HashMap::from([(0, 1), (1, 1)]),
        page_labels: vec![PageLabel {
            text: "4".into(),
            value: 4,
        }],
        ..environment()
    };
    for role in [HeaderFooterRole::Header, HeaderFooterRole::Footer] {
        let place = match role {
            HeaderFooterRole::Header => "below",
            HeaderFooterRole::Footer => "above",
        };
        for (kind, hyperlink, include_position, code, shown) in [
            (Kind::Text, true, false, "REF", "総則".to_string()),
            (Kind::Text, false, false, "REF", "総則".to_string()),
            (Kind::Page, true, false, "PAGEREF", "4".to_string()),
            (
                Kind::Page,
                true,
                true,
                "PAGEREF \\p",
                "on page 4".to_string(),
            ),
            (
                Kind::ParagraphNumber,
                true,
                false,
                "REF \\r",
                "0".to_string(),
            ),
            (
                Kind::ParagraphNumberAlone,
                false,
                true,
                "REF \\n \\p",
                format!("0 {place}"),
            ),
            (
                Kind::FullParagraphNumber,
                true,
                false,
                "REF \\w",
                "0".to_string(),
            ),
            (Kind::Position, false, false, "REF \\p", place.to_string()),
        ] {
            let context = format!("{role:?} {kind:?} link={hyperlink} position={include_position}");
            let mut doc = load(&package(body, &[]));
            let variant = HeaderFooterVariant::Default;
            doc.ensure_hf_part_for_edit(role, variant).unwrap();
            let target = doc.cross_reference_targets().remove(0);
            let end = doc
                .insert_hf_story_target_cross_reference(
                    role,
                    variant,
                    SelectionRange::collapsed(TextPosition::new(0, 0)),
                    &target,
                    kind,
                    CrossReferenceForm {
                        hyperlink,
                        include_position,
                        page_labels: Some(&labels),
                    },
                )
                .unwrap();
            assert_eq!(end, Some(TextPosition::new(0, shown.len())), "{context}");
            let saved = |doc: &WordDocument| {
                let files = unpack(doc).unwrap();
                let mut found: Vec<(String, String)> = Vec::new();
                for part in other_stories(&files) {
                    let story = scan::scan_story(parse_part(&files, &part).unwrap().root());
                    found.extend(story.fields.iter().map(|field| {
                        let code: String = field
                            .display_code(&story.fields)
                            .split_whitespace()
                            .filter(|word| !word.starts_with("_Ref"))
                            .collect::<Vec<_>>()
                            .join(" ");
                        (code, field.result_text.clone())
                    }));
                }
                found
            };
            let code = if hyperlink {
                format!("{code} \\h")
            } else {
                code.to_string()
            };
            let expected = vec![(code, shown)];
            assert_eq!(saved(&doc), expected, "{context}");
            update_fields(&mut doc, FieldScope::Document, &pages).unwrap();
            assert_eq!(saved(&doc), expected, "{context}: updated");
        }
    }
}
