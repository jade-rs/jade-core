//! Every change a file can hold is listed, and goes when it is decided,
//! all at once or one by one, and no other goes with a chosen one.

use super::*;
use crate::headless_api::{
    apply_headless_commands_with_executor_to_document, revision_keys, revision_snapshots,
    revision_targets_among,
};
use crate::Options;
use jade_docx_headless_api::HeadlessRevisionTarget;

const BY: &str = r#"w:author="Counterparty" w:date="2026-01-01T00:00:00Z""#;

fn open(body: &str) -> WordDocument {
    let path =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../public/fixtures/header.docx");
    let mut document = rewrite::run_ready(WordDocument::load(
        &std::fs::read(path).unwrap(),
        &Options::default(),
    ))
    .unwrap();
    let body = body.replace("BY", BY);
    let mut write: rewrite::XmlRewrite = Box::new(move |xml, _| {
        let parsed = DocxXmlDocument::parse(&format!(
            r#"<w:body xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:m="http://schemas.openxmlformats.org/officeDocument/2006/math">{body}</w:body>"#
        ))
        .map_err(|error| error.to_string())?;
        let id = xml
            .root()
            .children
            .iter()
            .find_map(|node| match node {
                XmlNode::Element(body) if body.name == "w:body" => Some(body.id),
                _ => None,
            })
            .unwrap();
        xml.element_mut(id).unwrap().children = parsed.root().children.clone();
        Ok(rewrite::CaretAfter::Keep)
    });
    document.rewrite_document_xml(&mut write).unwrap();
    document
}

/// The path of the default header, holding `body` in place of its text.
fn put_in_header(document: &mut WordDocument, body: &str) -> String {
    let path = document
        .document_part
        .as_ref()
        .unwrap()
        .relationships
        .iter()
        .find(|relationship| relationship.r#type.ends_with("/header"))
        .map(|relationship| format!("word/{}", relationship.target))
        .unwrap();
    let body = body.replace("BY", BY);
    document.upsert_xml_part_content(
        &path,
        format!(
            r#"<w:hdr xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:m="http://schemas.openxmlformats.org/officeDocument/2006/math">{body}</w:hdr>"#
        ),
    );
    path
}

/// The text under `root` by paragraph, and the revision elements in it.
fn read(root: &XmlElement) -> (String, Vec<String>) {
    fn walk(element: &XmlElement, text: &mut String, marks: &mut Vec<String>) {
        let name = element.name.trim_start_matches("w:");
        if matches!(name, "ins" | "del" | "cellIns" | "cellDel")
            || name.starts_with("move")
            || name.ends_with("Change")
        {
            marks.push(name.to_string());
        }
        for node in &element.children {
            match node {
                XmlNode::Element(child) => walk(child, text, marks),
                XmlNode::Text(value) if matches!(name, "t" | "m:t") => text.push_str(value),
                _ => {}
            }
        }
        if name == "p" {
            text.push('/');
        }
    }
    let (mut text, mut marks) = (String::new(), Vec::new());
    walk(root, &mut text, &mut marks);
    (text, marks)
}

#[test]
fn a_decision_leaves_none_of_the_changes_it_takes() {
    let table = |properties: &str, second: &str| {
        format!(
            r#"<w:tbl><w:tblPr><w:tblW w:w="0" w:type="auto"/>{properties}</w:tblPr><w:tblGrid><w:gridCol w:w="3000"/><w:gridCol w:w="3000"/></w:tblGrid><w:tr><w:tc><w:p><w:r><w:t>a</w:t></w:r></w:p></w:tc>{second}</w:tr></w:tbl><w:p><w:r><w:t>end</w:t></w:r></w:p>"#
        )
    };
    let cell =
        |mark: &str, run: &str| format!(r#"<w:tc><w:tcPr>{mark}</w:tcPr><w:p>{run}</w:p></w:tc>"#);
    let plain = cell("", "<w:r><w:t>b</w:t></w:r>");
    let moved = r#"<w:moveFromRangeStart w:id="1" BY w:name="m"/><w:p><w:pPr><w:rPr><w:moveFrom w:id="2" BY/></w:rPr></w:pPr><w:moveFrom w:id="3" BY><w:r><w:t>moved</w:t></w:r></w:moveFrom></w:p><w:moveFromRangeEnd w:id="1"/><w:p><w:r><w:t>mid</w:t></w:r></w:p><w:moveToRangeStart w:id="4" BY w:name="m"/><w:p><w:pPr><w:rPr><w:moveTo w:id="5" BY/></w:rPr></w:pPr><w:moveTo w:id="6" BY><w:r><w:t>moved</w:t></w:r></w:moveTo></w:p><w:moveToRangeEnd w:id="4"/><w:p><w:r><w:t>end</w:t></w:r></w:p>"#;
    let equation = |change: &str| {
        format!(
            r#"<w:p><w:pPr><w:rPr><w:{change} w:id="1" BY/></w:rPr></w:pPr><w:{change} w:id="2" BY><m:oMathPara><m:oMath><m:r><m:t>x</m:t></m:r></m:oMath></m:oMathPara></w:{change}></w:p><w:p><w:r><w:t>end</w:t></w:r></w:p>"#
        )
    };
    let cases = [
        (
            "an inserted cell",
            table(
                "",
                &cell(
                    r#"<w:cellIns w:id="1" BY/>"#,
                    r#"<w:ins w:id="2" BY><w:r><w:t>b</w:t></w:r></w:ins>"#,
                ),
            ),
            "a/b/end/",
            "a/end/",
        ),
        (
            "a deleted cell",
            table(
                "",
                &cell(
                    r#"<w:cellDel w:id="1" BY/>"#,
                    r#"<w:del w:id="2" BY><w:r><w:delText>b</w:delText></w:r></w:del>"#,
                ),
            ),
            "a/end/",
            "a/b/end/",
        ),
        (
            "a table's formatting",
            table(
                r#"<w:jc w:val="center"/><w:tblPrChange w:id="1" BY><w:tblPr><w:tblW w:w="0" w:type="auto"/></w:tblPr></w:tblPrChange>"#,
                &plain,
            ),
            "a/b/end/",
            "a/b/end/",
        ),
        (
            "inserted numbering",
            r#"<w:p><w:pPr><w:numPr><w:ilvl w:val="0"/><w:numId w:val="1"/><w:ins w:id="1" BY/></w:numPr></w:pPr><w:r><w:t>item</w:t></w:r></w:p>"#.to_string(),
            "item/",
            "item/",
        ),
        ("a moved paragraph", moved.to_string(), "mid/moved/end/", "moved/mid/end/"),
        (
            "an inserted paragraph alone in a content control",
            r#"<w:sdt><w:sdtContent><w:p><w:pPr><w:rPr><w:ins w:id="1" BY/></w:rPr></w:pPr><w:ins w:id="2" BY><w:r><w:t>s</w:t></w:r></w:ins></w:p></w:sdtContent></w:sdt><w:p><w:r><w:t>end</w:t></w:r></w:p>"#.to_string(),
            "s/end/",
            "end/",
        ),
        (
            "an inserted equation of its own paragraph",
            equation("ins"),
            "x/end/",
            "end/",
        ),
        (
            "a deleted equation of its own paragraph",
            equation("del"),
            "end/",
            "x/end/",
        ),
    ];
    let mut failures = Vec::new();
    for (name, body, accepted, rejected) in &cases {
        for (in_header, accept, one_by_one) in (0..8).map(|n| (n & 1 > 0, n & 2 > 0, n & 4 > 0)) {
            let mut document = open(if in_header { "<w:p/>" } else { body });
            let header = in_header.then(|| put_in_header(&mut document, body));
            let next = |document: &WordDocument| {
                if in_header {
                    let listed = document.story_revisions();
                    listed.into_iter().find_map(|revision| revision.id)
                } else {
                    let listed = revision_snapshots(document);
                    listed.into_iter().find_map(|revision| revision.id)
                }
            };
            let decide = |document: &mut WordDocument, id: Option<&str>| {
                if accept {
                    document.accept_revisions(None, None, None, id)
                } else {
                    document.reject_revisions(None, None, None, id)
                }
                .unwrap();
            };
            assert!(next(&document).is_some(), "{name} is not listed");
            if one_by_one {
                for _ in 0..12 {
                    let Some(id) = next(&document) else { break };
                    decide(&mut document, Some(&id));
                }
            } else {
                decide(&mut document, None);
            }
            let (text, marks) = match &header {
                Some(path) => read(
                    DocxXmlDocument::parse(&document.read_xml_part_content(path).unwrap())
                        .unwrap()
                        .root(),
                ),
                None => read(document.raw_document.as_ref().unwrap().root()),
            };
            let expected = if accept { accepted } else { rejected };
            if text != **expected || !marks.is_empty() {
                failures.push(format!(
                    "{name}, header {in_header}, accept {accept}, one by one {one_by_one}: \
                     {text}, left {marks:?}"
                ));
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// A paragraph, a table and the rest, with every kind of change, all with one
/// `w:id`, as some tools write them.
fn with_one_id() -> String {
    let run = |tag: &str, text: &str| format!("<w:r><w:{tag}>{text}</w:{tag}></w:r>");
    let inserted = |text: &str| format!(r#"<w:ins w:id="0" BY>{}</w:ins>"#, run("t", text));
    let deleted = |text: &str| format!(r#"<w:del w:id="0" BY>{}</w:del>"#, run("delText", text));
    let other = |change: String| change.replace("BY", r#"w:author="Other""#);
    let picture = r#"<w:r><w:noBreakHyphen/></w:r><w:r><w:tab/></w:r>"#;
    let bold = r#"<w:r><w:rPr><w:b/><w:rPrChange w:id="0" BY><w:rPr/></w:rPrChange></w:rPr><w:t>bold</w:t></w:r>"#;
    let equation = |change: &str, text: &str| {
        format!(
            r#"<w:p><w:pPr><w:rPr><w:{change} w:id="0" BY/></w:rPr></w:pPr><w:{change} w:id="0" BY><m:oMathPara><m:oMath><m:r><m:t>{text}</m:t></m:r></m:oMath></m:oMathPara></w:{change}></w:p>"#
        )
    };
    let row = |mark: &str, cells: [String; 2]| {
        format!(
            r#"<w:tr><w:trPr>{mark}</w:trPr><w:tc><w:p>{}</w:p></w:tc><w:tc><w:p>{}</w:p></w:tc></w:tr>"#,
            cells[0], cells[1]
        )
    };
    let cell_change = |change: &str, text: &str| {
        format!(
            r#"<w:tr><w:tc><w:tcPr>{change}</w:tcPr><w:p>{}</w:p></w:tc><w:tc><w:p>{}</w:p></w:tc></w:tr>"#,
            run("t", text),
            inserted("beside")
        )
    };
    [
        format!(
            r#"<w:p><w:pPr><w:jc w:val="center"/><w:rPr><w:ins w:id="0" BY/></w:rPr><w:pPrChange w:id="0" BY><w:pPr/></w:pPrChange></w:pPr>{}{}{}{bold}{}{}</w:p>"#,
            inserted("first"),
            deleted("second"),
            other(inserted("third")),
            run("t", "kept"),
            inserted("last"),
        ),
        format!(
            r#"<w:p><w:pPr><w:numPr><w:ilvl w:val="0"/><w:numId w:val="1"/><w:ins w:id="0" BY/></w:numPr></w:pPr>{}<w:ins w:id="0" BY>{picture}</w:ins>{}</w:p>"#,
            run("t", "item"),
            deleted("gone"),
        ),
        format!(
            r#"<w:tbl><w:tblPr><w:tblW w:w="0" w:type="auto"/><w:jc w:val="center"/><w:tblPrChange w:id="0" BY><w:tblPr><w:tblW w:w="0" w:type="auto"/></w:tblPr></w:tblPrChange></w:tblPr><w:tblGrid><w:gridCol w:w="3000"/><w:gridCol w:w="3000"/></w:tblGrid>{}{}{}{}</w:tbl>"#,
            row(
                r#"<w:ins w:id="0" BY/><w:trPrChange w:id="0" BY><w:trPr/></w:trPrChange>"#,
                [
                    format!("{}{}", inserted("new"), deleted("cut")),
                    run("t", "plain")
                ]
            ),
            row(
                r#"<w:del w:id="0" BY/>"#,
                [deleted("old"), format!("{}{}", run("t", "x"), inserted("y"))]
            ),
            cell_change(r#"<w:cellDel w:id="0" BY/>"#, "cell"),
            cell_change(
                r#"<w:shd w:val="clear" w:fill="FF0000"/><w:tcPrChange w:id="0" BY><w:tcPr/></w:tcPrChange>"#,
                "red"
            ),
        ),
        format!("<w:p>{}</w:p>", run("t", "between")),
        equation("ins", "a"),
        equation("ins", "b"),
        equation("del", "c"),
        format!("<w:p>{}{}</w:p>", inserted("front"), run("t", "end")),
        r#"<w:sectPr><w:pgSz w:w="11906" w:h="16838"/><w:sectPrChange w:id="0" BY><w:sectPr><w:pgSz w:w="16838" w:h="11906"/></w:sectPr></w:sectPrChange></w:sectPr>"#.into(),
    ]
    .concat()
}

/// A change of the list decided alone: the others stay, whatever `w:id` they
/// have and however near they are.
#[test]
fn a_chosen_change_is_the_only_one_decided() {
    let named = |document: &WordDocument| -> Vec<String> {
        revision_snapshots(document)
            .iter()
            .map(|it| {
                // A row or a format is told by all the text it has.
                let text = match it.kind.as_str() {
                    "inserted" | "deleted" => it.text.as_str(),
                    _ => "",
                };
                format!("{} {text} {:?}", it.kind, it.author)
            })
            .collect()
    };
    let document = open(&with_one_id());
    let listed = named(&document);
    for kind in [
        "insertedRow",
        "deletedRow",
        "deletedCell",
        "tableFormat",
        "paragraphFormat",
        "runFormat",
        "sectionFormat",
        "inserted",
        "deleted",
    ] {
        assert!(
            listed.iter().any(|it| it.starts_with(kind)),
            "{kind}: {listed:#?}"
        );
    }
    let keys = revision_keys(&document, &revision_snapshots(&document));
    let unique: HashSet<_> = keys.iter().collect();
    assert_eq!(unique.len(), keys.len(), "{keys:#?}");

    let mut failures = Vec::new();
    for (index, chosen) in listed.iter().enumerate() {
        for accept in [true, false] {
            let mut document = open(&with_one_id());
            let mut executor = CommandExecutor::new();
            let snapshots = revision_snapshots(&document);
            decide_targets(
                &mut document,
                &mut executor,
                accept,
                revision_targets_among(&snapshots, |at| at == index),
            );
            let mut wanted = listed.clone();
            wanted.remove(index);
            // A row goes with what is in it, and the first paragraph, without
            // its mark, with the next one's properties.
            let first_mark = listed.iter().position(|it| it.starts_with("inserted ¶"));
            let gone: &[&str] = match (chosen.split(' ').next().unwrap(), accept) {
                ("insertedRow", false) => &["inserted new", "deleted cut", "tableFormat"],
                ("deletedRow", true) => &["deleted old", "inserted y"],
                ("inserted", false) if first_mark == Some(index) => &["paragraphFormat"],
                _ => &[],
            };
            for gone in gone {
                let at = wanted.iter().position(|it| it.starts_with(gone));
                wanted.remove(at.unwrap());
            }
            let (mut left, mut wanted) = (named(&document), wanted);
            left.sort();
            wanted.sort();
            if left != wanted {
                failures.push(format!(
                    "{chosen} ({index}), accept {accept}:\n  left {left:?}\n  wanted {wanted:?}"
                ));
            }
            let mut selection = None;
            assert!(executor
                .undo(&mut CommandContext::new(&mut document, &mut selection))
                .unwrap());
            if named(&document) != listed {
                failures.push(format!("{chosen} ({index}), accept {accept}: undo"));
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

fn decide_targets(
    document: &mut WordDocument,
    executor: &mut CommandExecutor,
    accept: bool,
    targets: Vec<HeadlessRevisionTarget>,
) {
    let decision = if accept { "accept" } else { "reject" };
    let request = serde_json::from_value(serde_json::json!({
        "commands": [{ "type": format!("{decision}_revisions"), "revision_targets": targets }]
    }))
    .unwrap();
    apply_headless_commands_with_executor_to_document(document, executor, None, &request).unwrap();
}

/// A header's changes by their names, where two have one `w:id`.
#[test]
fn a_header_change_is_decided_by_its_key() {
    let change = |tag: &str, text: &str| {
        let content = if tag == "del" { "delText" } else { "t" };
        format!(r#"<w:{tag} w:id="0" BY><w:r><w:{content}>{text}</w:{content}></w:r></w:{tag}>"#)
    };
    let content = format!(
        "<w:p>{}{}<w:r><w:t>-</w:t></w:r>{}</w:p>",
        change("ins", "a"),
        change("del", "b"),
        change("ins", "c")
    );
    for (index, accept, wanted) in [
        (0, true, ["b", "c"]),
        (0, false, ["b", "c"]),
        (1, true, ["a", "c"]),
        (1, false, ["a", "c"]),
        (2, true, ["a", "b"]),
        (2, false, ["a", "b"]),
    ] {
        let mut document = open(&content);
        put_in_header(&mut document, &content);
        let key = document.story_revisions()[index].key.clone();
        let decision = if accept { "accept" } else { "reject" };
        let request = serde_json::from_value(serde_json::json!({
            "commands": [{ "type": format!("{decision}_revisions"), "revision_ids": [&key] }]
        }))
        .unwrap();
        apply_headless_commands_with_executor_to_document(
            &mut document,
            &mut CommandExecutor::new(),
            None,
            &request,
        )
        .unwrap();
        let left = document.story_revisions();
        let texts: Vec<_> = left.iter().map(|it| it.text.as_str()).collect();
        assert_eq!(texts, wanted, "{key} {accept}");
        assert!(left.iter().all(|it| it.key != key), "{key} {accept}");
        assert_eq!(revision_snapshots(&document).len(), 3, "the body's stay");
    }
}
