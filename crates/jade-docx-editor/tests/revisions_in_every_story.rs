//! すべての変更を反映 / すべての変更を元に戻す and a decision on one change
//! reach every story of the document, as Word's do: the footnotes and
//! endnotes, the headers and footers, the text boxes and the comments.

mod common;

use std::io::{Read, Write};

use common::{load, NAMESPACES};
use jade_docx_editor::commands::{CommandContext, CommandExecutor};
use jade_docx_editor::headless_api::apply_headless_commands_with_executor_to_document;
use jade_docx_editor::word_document::WordDocument;
use jade_docx_headless_api::HeadlessEditRequest;

const STORIES: [&str; 6] = [
    "word/document.xml",
    "word/footnotes.xml",
    "word/endnotes.xml",
    "word/header1.xml",
    "word/footer1.xml",
    "word/comments.xml",
];

/// Two paragraphs with a change of every kind: kept text, an insertion, a
/// deletion, a run that turned bold, a centred paragraph and an inserted
/// paragraph mark between them.
fn changed(name: &str, id: usize, before: &str) -> String {
    let by = r#"w:author="A" w:date="2026-01-01T00:00:00Z""#;
    let mark = |place: usize| format!(r#"w:id="{}" {by}"#, id + place);
    format!(
        r#"<w:p><w:pPr><w:jc w:val="center"/><w:rPr><w:ins {}/></w:rPr><w:pPrChange {}><w:pPr/></w:pPrChange></w:pPr>{before}<w:r><w:t>{name}</w:t></w:r><w:ins {}><w:r><w:t>new</w:t></w:r></w:ins><w:del {}><w:r><w:delText>old</w:delText></w:r></w:del></w:p><w:p><w:r><w:rPr><w:b/><w:rPrChange {}><w:rPr/></w:rPrChange></w:rPr><w:t>end</w:t></w:r></w:p>"#,
        mark(0),
        mark(1),
        mark(2),
        mark(3),
        mark(4),
    )
}

fn text_box(content: &str) -> String {
    format!(
        r#"<w:p><w:r><mc:AlternateContent><mc:Choice Requires="wps"><w:drawing><wp:inline><wp:extent cx="1905000" cy="952500"/><wp:docPr id="7" name="Box"/><wp:cNvGraphicFramePr/><a:graphic><a:graphicData uri="http://schemas.microsoft.com/office/word/2010/wordprocessingShape"><wps:wsp><wps:cNvSpPr txBox="1"/><wps:spPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="1905000" cy="952500"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom></wps:spPr><wps:txbx><w:txbxContent>{content}</w:txbxContent></wps:txbx><wps:bodyPr/></wps:wsp></a:graphicData></a:graphic></wp:inline></w:drawing></mc:Choice></mc:AlternateContent></w:r></w:p>"#
    )
}

fn package() -> Vec<u8> {
    let body = format!(
        r#"{}{}<w:p><w:commentRangeStart w:id="0"/><w:r><w:t>notes</w:t></w:r><w:commentRangeEnd w:id="0"/><w:r><w:commentReference w:id="0"/></w:r><w:r><w:footnoteReference w:id="1"/></w:r><w:r><w:endnoteReference w:id="1"/></w:r></w:p><w:sectPr><w:headerReference w:type="default" r:id="rId3"/><w:footerReference w:type="default" r:id="rId4"/><w:pgSz w:w="11906" w:h="16838"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440" w:header="720" w:footer="720" w:gutter="0"/></w:sectPr>"#,
        changed("body", 100, ""),
        text_box(&changed("box", 200, "")),
    );
    let part = |root: &str, content: String| {
        format!(
            r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:{root} {NAMESPACES}>{content}</w:{root}>"#
        )
    };
    let relationships = [
        ("rId1", "footnotes"),
        ("rId2", "endnotes"),
        ("rId3", "header"),
        ("rId4", "footer"),
        ("rId5", "comments"),
    ]
    .map(|(id, kind)| {
        let target = match kind {
            "header" => "header1",
            "footer" => "footer1",
            _ => kind,
        };
        format!(r#"<Relationship Id="{id}" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/{kind}" Target="{target}.xml"/>"#)
    })
    .concat();
    let overrides = [
        ("document", "document.main"),
        ("footnotes", "footnotes"),
        ("endnotes", "endnotes"),
        ("header1", "header"),
        ("footer1", "footer"),
        ("comments", "comments"),
    ]
    .map(|(name, kind)| {
        format!(r#"<Override PartName="/word/{name}.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.{kind}+xml"/>"#)
    })
    .concat();
    let files = [
        ("[Content_Types].xml", format!(r#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="xml" ContentType="application/xml"/><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>{overrides}</Types>"#)),
        ("_rels/.rels", r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/></Relationships>"#.into()),
        ("word/_rels/document.xml.rels", format!(r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">{relationships}</Relationships>"#)),
        ("word/document.xml", part("document", format!("<w:body>{body}</w:body>"))),
        ("word/footnotes.xml", part("footnotes", format!(r#"<w:footnote w:id="1">{}</w:footnote>"#, changed("footnote", 300, "<w:r><w:footnoteRef/></w:r>")))),
        ("word/endnotes.xml", part("endnotes", format!(r#"<w:endnote w:id="1">{}</w:endnote>"#, changed("endnote", 400, "<w:r><w:endnoteRef/></w:r>")))),
        ("word/header1.xml", part("hdr", format!("{}{}", changed("header", 500, ""), text_box(&changed("hbox", 600, ""))))),
        ("word/footer1.xml", part("ftr", changed("footer", 700, ""))),
        ("word/comments.xml", part("comments", format!(r#"<w:comment w:id="0" w:author="A" w:initials="A">{}</w:comment>"#, changed("comment", 800, "")))),
    ];
    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    for (name, content) in files {
        zip.start_file::<_, ()>(name, zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.write_all(content.as_bytes()).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

fn stories(document: &WordDocument) -> Vec<(&'static str, String)> {
    let bytes = document.export_docx().unwrap();
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
    STORIES
        .map(|name| {
            let mut xml = String::new();
            zip.by_name(name).unwrap().read_to_string(&mut xml).unwrap();
            (name, xml)
        })
        .to_vec()
}

/// The text of the paragraphs of `xml` that hold any, with `*` before a bold
/// run and `=` before a centred paragraph.
fn paragraphs(xml: &str) -> Vec<String> {
    let parsed = roxmltree::Document::parse(xml).unwrap();
    let named = |node: &roxmltree::Node, name: &str| node.tag_name().name() == name;
    parsed
        .descendants()
        .filter(|node| named(node, "p"))
        .map(|paragraph| {
            let owned = |node: &roxmltree::Node| {
                node.ancestors().find(|node| named(node, "p")) == Some(paragraph)
            };
            let mut text = String::new();
            for node in paragraph.descendants().filter(owned) {
                if named(&node, "jc")
                    && node.attribute((node.tag_name().namespace().unwrap(), "val"))
                        == Some("center")
                {
                    text.push('=');
                }
                if named(&node, "t") || named(&node, "delText") {
                    let run = node.parent().unwrap();
                    if run.children().any(|child| {
                        named(&child, "rPr") && child.children().any(|child| named(&child, "b"))
                    }) {
                        text.push('*');
                    }
                    text.push_str(node.text().unwrap_or_default());
                }
            }
            text
        })
        .filter(|text| !text.is_empty())
        .collect()
}

/// The ids of the changes left in `xml`.
fn changes(xml: &str) -> Vec<String> {
    let parsed = roxmltree::Document::parse(xml).unwrap();
    parsed
        .descendants()
        .filter(|node| {
            matches!(
                node.tag_name().name(),
                "ins" | "del" | "rPrChange" | "pPrChange"
            )
        })
        .filter_map(|node| {
            node.attributes()
                .find(|attribute| attribute.name() == "id")
                .map(|attribute| attribute.value().to_string())
        })
        .collect()
}

fn decide(document: &mut WordDocument, executor: &mut CommandExecutor, command: serde_json::Value) {
    let request: HeadlessEditRequest =
        serde_json::from_value(serde_json::json!({ "commands": [command] })).unwrap();
    apply_headless_commands_with_executor_to_document(document, executor, None, &request).unwrap();
}

#[test]
fn deciding_all_changes_reaches_every_story() {
    for (command, expected) in [
        (
            "accept_revisions",
            (|name: &str| vec![format!("={name}new"), "*end".to_string()]) as fn(&str) -> _,
        ),
        ("reject_revisions", |name: &str| {
            vec![format!("{name}oldend")]
        }),
    ] {
        let mut document = load(&package());
        let mut executor = CommandExecutor::new();
        let before = stories(&document);
        decide(
            &mut document,
            &mut executor,
            serde_json::json!({ "type": command }),
        );
        let after = stories(&document);
        let mut failures = Vec::new();
        for (part, xml) in &after {
            if !changes(xml).is_empty() {
                failures.push(format!("{command} left {:?} in {part}", changes(xml)));
            }
            let names: &[&str] = match *part {
                "word/document.xml" => &["body", "box"],
                "word/footnotes.xml" => &["footnote"],
                "word/endnotes.xml" => &["endnote"],
                "word/header1.xml" => &["header", "hbox"],
                "word/footer1.xml" => &["footer"],
                _ => &["comment"],
            };
            let mut wanted: Vec<String> = names.iter().flat_map(|name| expected(name)).collect();
            if *part == "word/document.xml" {
                wanted.push("notes".into());
            }
            if paragraphs(xml) != wanted {
                failures.push(format!(
                    "{command} {part}: {:?}, wanted {wanted:?}",
                    paragraphs(xml)
                ));
            }
        }
        assert!(failures.is_empty(), "{}", failures.join("\n"));

        let mut selection = None;
        assert!(executor
            .undo(&mut CommandContext::new(&mut document, &mut selection))
            .unwrap());
        assert_eq!(stories(&document), before);
        assert!(executor
            .redo(&mut CommandContext::new(&mut document, &mut selection))
            .unwrap());
        assert_eq!(stories(&document), after);
    }
}

#[test]
fn one_header_footer_or_comment_change_is_decided_by_its_listed_id() {
    let listed = |document: &WordDocument| {
        document
            .story_revisions()
            .into_iter()
            .map(|revision| (revision.id.unwrap(), revision.kind, revision.text))
            .collect::<Vec<_>>()
    };
    let document = load(&package());
    let revisions = document.story_revisions();
    assert_eq!(
        revisions
            .iter()
            .filter(|revision| revision.story == "footer")
            .map(|revision| (
                revision.kind,
                revision.text.as_str(),
                revision.paragraph_mark
            ))
            .collect::<Vec<_>>(),
        [
            ("paragraphFormat", "footernewold", false),
            ("inserted", "¶", true),
            ("inserted", "new", false),
            ("deleted", "old", false),
            ("runFormat", "end", false),
        ]
    );
    // Five in the header, its text box, the footer and the comment each.
    assert_eq!(revisions.len(), 20);
    assert!(revisions
        .iter()
        .all(|revision| revision.author.as_deref() == Some("A")));

    for command in ["accept_revisions", "reject_revisions"] {
        for (id, _, _) in listed(&document) {
            let mut document = load(&package());
            let mut executor = CommandExecutor::new();
            let before = stories(&document);
            decide(
                &mut document,
                &mut executor,
                serde_json::json!({ "type": command, "revision_id": id }),
            );
            let left = listed(&document);
            assert_eq!(left.len(), 19, "{command} {id}: {left:?}");
            assert!(left.iter().all(|(left, _, _)| left != &id));
            let part = id.split('#').next().unwrap();
            for ((name, before), (_, after)) in before.iter().zip(&stories(&document)) {
                assert_eq!(before != after, *name == part, "{command} {id}: {name}");
            }
            let mut selection = None;
            assert!(executor
                .undo(&mut CommandContext::new(&mut document, &mut selection))
                .unwrap());
            assert_eq!(stories(&document), before, "undo of {command} {id}");
        }
    }
}

#[test]
fn a_body_change_leaves_a_header_change_with_the_same_id() {
    let bytes = package();
    let mut document = load(&bytes);
    let header = document
        .story_revisions()
        .iter()
        .filter(|revision| revision.story == "header")
        .count();
    decide(
        &mut document,
        &mut CommandExecutor::new(),
        serde_json::json!({ "type": "accept_revisions", "revision_id": "502" }),
    );
    assert_eq!(
        document
            .story_revisions()
            .iter()
            .filter(|revision| revision.story == "header")
            .count(),
        header
    );
}

#[test]
fn decided_comments_show_their_new_text() {
    let mut document = load(&package());
    decide(
        &mut document,
        &mut CommandExecutor::new(),
        serde_json::json!({ "type": "reject_revisions" }),
    );
    let comment = &document.comments["0"];
    assert_eq!(comment.author.as_deref(), Some("A"));
    assert!(!comment.text.contains("new"), "{}", comment.text);
    assert!(comment.text.contains("old"), "{}", comment.text);
}

/// Word gives an empty paragraph joined with the next one the next one's
/// alignment and style.
#[test]
fn a_header_line_replaced_whole_leaves_the_format_of_the_new_one() {
    let by = r#"w:author="A" w:date="2026-01-01T00:00:00Z""#;
    let header = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:hdr {NAMESPACES}><w:p><w:pPr><w:rPr><w:del w:id="1" {by}/></w:rPr></w:pPr><w:del w:id="2" {by}><w:r><w:delText>old</w:delText></w:r></w:del></w:p><w:p><w:pPr><w:jc w:val="center"/></w:pPr><w:ins w:id="3" {by}><w:r><w:t>new</w:t></w:r></w:ins></w:p></w:hdr>"#
    );
    let mut source = zip::ZipArchive::new(std::io::Cursor::new(package())).unwrap();
    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    for index in 0..source.len() {
        let mut file = source.by_index(index).unwrap();
        let name = file.name().unwrap().into_owned();
        let mut content = String::new();
        file.read_to_string(&mut content).unwrap();
        if name == "word/header1.xml" {
            content.clone_from(&header);
        }
        zip.start_file(name, zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.write_all(content.as_bytes()).unwrap();
    }
    let mut document = load(&zip.finish().unwrap().into_inner());
    decide(
        &mut document,
        &mut CommandExecutor::new(),
        serde_json::json!({ "type": "accept_revisions" }),
    );
    let stories = stories(&document);
    let (_, header) = stories
        .iter()
        .find(|(name, _)| *name == "word/header1.xml")
        .unwrap();
    let paragraph = &header[header.find("<w:p>").unwrap()..];
    assert_eq!(
        paragraph,
        r#"<w:p><w:pPr><w:jc w:val="center"/></w:pPr><w:r><w:t>new</w:t></w:r></w:p></w:hdr>"#
    );
}
