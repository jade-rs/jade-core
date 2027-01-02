//! What a layout paints for a field, and what the document's offsets count
//! for it: the same text, whatever length the saved result has. A page number
//! or a date is worked out while painting, so the caret would otherwise be
//! off by the difference.

use super::recording_host::recording_renderer;
use super::*;
use crate::commands::CommandExecutor;
use jade_painter::recording::RecordingPainter;
use std::io::Write;

const NAMESPACES: &str = r#"xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" xmlns:wp="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:wps="http://schemas.microsoft.com/office/word/2010/wordprocessingShape" xmlns:mc="http://schemas.openxmlformats.org/markup-compatibility/2006""#;

/// A package whose pages start at 100, with one footnote, `note`.
fn package(body: &str, note: &str) -> Vec<u8> {
    const RELATIONSHIPS: &str = "http://schemas.openxmlformats.org/package/2006/relationships";
    const OFFICE: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
    let parts = [
        (
            "[Content_Types].xml",
            r#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="xml" ContentType="application/xml"/><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/><Override PartName="/word/footnotes.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.footnotes+xml"/></Types>"#.to_string(),
        ),
        (
            "_rels/.rels",
            format!(r#"<Relationships xmlns="{RELATIONSHIPS}"><Relationship Id="rId1" Type="{OFFICE}/officeDocument" Target="word/document.xml"/></Relationships>"#),
        ),
        (
            "word/_rels/document.xml.rels",
            format!(r#"<Relationships xmlns="{RELATIONSHIPS}"><Relationship Id="rN" Type="{OFFICE}/footnotes" Target="footnotes.xml"/></Relationships>"#),
        ),
        (
            "word/document.xml",
            format!(
                r#"<w:document {NAMESPACES}><w:body>{body}<w:sectPr><w:pgSz w:w="12240" w:h="15840"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440" w:header="720" w:footer="720" w:gutter="0"/><w:pgNumType w:start="100"/></w:sectPr></w:body></w:document>"#
            ),
        ),
        (
            "word/footnotes.xml",
            format!(r#"<w:footnotes {NAMESPACES}><w:footnote w:id="2">{note}</w:footnote></w:footnotes>"#),
        ),
    ];
    let mut cursor = std::io::Cursor::new(Vec::new());
    {
        let mut zip = zip::ZipWriter::new(&mut cursor);
        for (path, content) in parts {
            zip.start_file(path, zip::write::SimpleFileOptions::default())
                .expect("start entry");
            zip.write_all(content.as_bytes()).expect("write entry");
        }
        zip.finish().expect("finish package");
    }
    cursor.into_inner()
}

fn run(inner: &str) -> String {
    format!(r#"<w:r>{inner}</w:r>"#)
}

fn text(value: &str) -> String {
    run(&format!(r#"<w:t xml:space="preserve">{value}</w:t>"#))
}

fn field(code: &str, result: &str) -> String {
    [
        run(r#"<w:fldChar w:fldCharType="begin"/>"#),
        run(&format!(
            r#"<w:instrText xml:space="preserve"> {code} </w:instrText>"#
        )),
        run(r#"<w:fldChar w:fldCharType="separate"/>"#),
        result.to_string(),
        run(r#"<w:fldChar w:fldCharType="end"/>"#),
    ]
    .concat()
}

/// A paragraph with a page number saved as "1", a date saved short, and a
/// page number whose saved result is in two runs.
fn paragraph(extra: &str) -> String {
    format!(
        "<w:p>{}{}{}{}{}{}{}{extra}</w:p>",
        text("ab"),
        field("PAGE", &text("1")),
        text("cd"),
        field(r#"DATE \@ "yyyy""#, &text("9")),
        text("ef"),
        field("PAGE", &(text("1") + &text("234567"))),
        text("gh"),
    )
}

fn text_box(inner: &str) -> String {
    format!(
        r#"<w:p><w:r><w:drawing><wp:anchor behindDoc="0" simplePos="0" distT="0" distB="0" distL="0" distR="0" relativeHeight="1" locked="0" layoutInCell="1" allowOverlap="1"><wp:simplePos x="0" y="0"/><wp:positionH relativeFrom="column"><wp:posOffset>0</wp:posOffset></wp:positionH><wp:positionV relativeFrom="paragraph"><wp:posOffset>0</wp:posOffset></wp:positionV><wp:extent cx="2540000" cy="1270000"/><wp:wrapNone/><wp:docPr id="1" name="b"/><a:graphic><a:graphicData uri="http://schemas.microsoft.com/office/word/2010/wordprocessingShape"><wps:wsp><wps:cNvSpPr txBox="1"/><wps:spPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="2540000" cy="1270000"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom></wps:spPr><wps:txbx><w:txbxContent>{inner}</w:txbxContent></wps:txbx><wps:bodyPr/></wps:wsp></a:graphicData></a:graphic></wp:anchor></w:drawing></w:r></w:p>"#
    )
}

/// Every story's field paragraph, each after another paragraph.
fn every_story() -> Vec<u8> {
    let cell = format!(
        r#"<w:tbl><w:tblPr><w:tblW w:w="9000" w:type="dxa"/></w:tblPr><w:tblGrid><w:gridCol w:w="9000"/></w:tblGrid><w:tr><w:tc><w:tcPr><w:tcW w:w="9000" w:type="dxa"/></w:tcPr>{}</w:tc></w:tr></w:tbl>"#,
        paragraph("")
    );
    let body = [
        paragraph(""),
        cell,
        text_box(&paragraph("")),
        paragraph(r#"<w:r><w:footnoteReference w:id="2"/></w:r>"#),
    ]
    .concat();
    package(&body, &paragraph(""))
}

/// Renders as the browser view does: with the parts it installs one by one.
fn render(renderer: &mut CanvasRenderer<RecordingPainter>, model: &WordDocument) {
    renderer.set_current_datetime(Some(FieldDateTime {
        year: 2026,
        month: 8,
        day: 7,
        hour: 9,
        minute: 5,
        second: 3,
        weekday: 5,
    }));
    renderer.set_document_bookmarks(model, model.bookmark_render_map());
    renderer
        .render_with_numbering_rc(
            Rc::clone(model.document.as_ref().expect("document")),
            &Options::default(),
            None,
            None,
            None,
            None,
        )
        .expect("render");
}

/// The surfaces that hold a field, with the length painted and counted.
fn lengths(
    renderer: &CanvasRenderer<RecordingPainter>,
    model: &WordDocument,
) -> Vec<(usize, usize, usize)> {
    (0..model.paragraph_count())
        .filter(|index| {
            model
                .paragraph(*index)
                .is_some_and(|paragraph| paragraph.runs.iter().any(|run| run.field.is_some()))
        })
        .map(|index| {
            (
                index,
                renderer.selection.paragraph_end(index) - LayoutOffset::ZERO,
                model.rendered_paragraph_len(index),
            )
        })
        .collect()
}

#[test]
fn the_text_painted_for_a_field_is_the_text_offsets_count() {
    let package = every_story();
    for deferred in [true, false] {
        let mut model = futures::executor::block_on(async {
            if deferred {
                WordDocument::load_for_initial_render(&package, &Options::default()).await
            } else {
                WordDocument::load(&package, &Options::default()).await
            }
        })
        .expect("load");
        let mut renderer = recording_renderer();
        render(&mut renderer, &model);
        let painted = lengths(&renderer, &model);
        assert_eq!(painted.len(), 5, "body, cell, box, body and note");
        for (surface, painted, counted) in &painted {
            assert_eq!(painted, counted, "surface {surface}, deferred {deferred}");
        }
        // End, then typing, in every one of them.
        for (surface, end, _) in painted {
            let request = serde_json::from_value(serde_json::json!({ "commands": [
                { "type": "insert_text", "paragraph": surface, "offset": end, "text": "Z" }
            ]}))
            .expect("request");
            crate::headless_api::apply_headless_commands_with_executor_to_document(
                &mut model,
                &mut CommandExecutor::new(),
                None,
                &request,
            )
            .unwrap_or_else(|error| panic!("surface {surface}: {error:?}"));
            let runs = &model.paragraph(surface).expect("paragraph").runs;
            let saved: String = runs.iter().map(|run| run.text.as_str()).collect();
            assert!(saved.ends_with("ghZ"), "surface {surface}: {saved}");
            render(&mut renderer, &model);
            for (surface, painted, counted) in lengths(&renderer, &model) {
                assert_eq!(painted, counted, "surface {surface} after an edit");
            }
        }
    }
}
