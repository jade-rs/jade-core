//! A table or picture edit shows what the saved file shows once reopened.
//! Each case edits a document, saves and reopens it, and compares what the
//! layout reads: cell widths, new rows' formatting, where a nested table
//! goes, and how many pictures a paragraph holds.

use jade_docx_editor::headless_api::apply_headless_commands_with_executor_to_document;
use jade_docx_editor::word_document::WordDocument;
use jade_docx_headless_api::HeadlessEditRequest;
use serde_json::{json, Value};

mod common;
use common::Session;

fn cell(width: u32, text: &str) -> String {
    format!(
        r#"<w:tc><w:tcPr><w:tcW w:w="{width}" w:type="dxa"/></w:tcPr><w:p><w:r><w:t>{text}</w:t></w:r></w:p></w:tc>"#
    )
}

fn table(grid: &[u32], row_properties: &str, rows: &[&[(u32, &str)]]) -> String {
    let grid: String = grid
        .iter()
        .map(|width| format!(r#"<w:gridCol w:w="{width}"/>"#))
        .collect();
    let rows: String = rows
        .iter()
        .map(|cells| {
            let cells: String = cells
                .iter()
                .map(|(width, text)| cell(*width, text))
                .collect();
            format!("<w:tr>{row_properties}{cells}</w:tr>")
        })
        .collect();
    format!(
        r#"<w:tbl><w:tblPr><w:tblW w:w="0" w:type="auto"/></w:tblPr><w:tblGrid>{grid}</w:tblGrid>{rows}</w:tbl><w:p/>"#
    )
}

fn apply(session: &mut Session, command: Value) {
    let request: HeadlessEditRequest =
        serde_json::from_value(json!({ "commands": [command] })).expect("request");
    apply_headless_commands_with_executor_to_document(
        &mut session.document,
        &mut session.executor,
        session.selection.take(),
        &request,
    )
    .expect("command applies");
}

fn widths(document: &WordDocument) -> Vec<Vec<String>> {
    document
        .table_by_order(0)
        .expect("table")
        .rows
        .iter()
        .map(|row| {
            row.cells
                .iter()
                .map(|cell| format!("{:?}", cell.style.get("width")))
                .collect()
        })
        .collect()
}

#[test]
fn row_column_and_cell_edits_keep_the_widths_a_reopened_file_has() {
    // The cells' own widths are not the grid's: a rewrite used to replace
    // them with the grid's in the file and not on screen.
    let body = table(
        &[2000, 2000],
        "",
        &[&[(2600, "a"), (1400, "b")], &[(2600, "c"), (1400, "d")]],
    );
    for command in [
        json!({"type": "insert_table_row", "table_order_index": 0, "row_index": 1}),
        json!({"type": "insert_table_column", "table_order_index": 0, "column_index": 1, "width": null}),
        json!({"type": "delete_table_column", "table_order_index": 0, "column_index": 1}),
        json!({"type": "split_table_cell", "table_order_index": 0, "row": 0, "column": 0, "columns": 2, "rows": 1}),
    ] {
        let mut session = Session::open(&body, &[]);
        let before = session.xml();
        apply(&mut session, command.clone());
        assert_eq!(
            widths(&session.document),
            widths(&session.reopened()),
            "{command}"
        );
        session.undo();
        assert_eq!(session.xml(), before, "{command}");
    }
}

#[test]
fn an_untouched_cell_keeps_its_own_width() {
    let body = table(
        &[2000, 2000],
        "",
        &[&[(2600, "a"), (1400, "b")], &[(2600, "c"), (1400, "d")]],
    );
    let mut session = Session::open(&body, &[]);
    apply(
        &mut session,
        json!({"type": "insert_table_row", "table_order_index": 0, "row_index": 2}),
    );
    let xml = session.xml();
    assert!(xml.matches(r#"w:w="2600""#).count() >= 2, "{xml}");
    assert!(xml.matches(r#"w:w="1400""#).count() >= 2, "{xml}");
}

#[test]
fn a_new_row_takes_its_neighbours_spacing_and_exceptions() {
    let exceptions = r#"<w:tblPrEx><w:tblInd w:w="300" w:type="dxa"/></w:tblPrEx>"#;
    let spacing = r#"<w:trPr><w:tblCellSpacing w:w="60" w:type="dxa"/></w:trPr>"#;
    let body = table(
        &[2000, 2000],
        &format!("{exceptions}{spacing}"),
        &[&[(2000, "a"), (2000, "b")]],
    );
    let mut session = Session::open(&body, &[]);
    apply(
        &mut session,
        json!({"type": "insert_table_row", "table_order_index": 0, "row_index": 1, "template_row": 0}),
    );
    let xml = session.xml();
    assert_eq!(xml.matches("<w:tblPrEx>").count(), 2, "{xml}");
    assert_eq!(xml.matches("<w:tblCellSpacing ").count(), 2, "{xml}");
    let rows = |document: &WordDocument| {
        let table = document.table_by_order(0).unwrap();
        table
            .rows
            .iter()
            .map(|row| {
                format!(
                    "{:?} {:?}",
                    row.cell_spacing_exception, row.indentation_exception
                )
            })
            .collect::<Vec<_>>()
    };
    let live = rows(&session.document);
    assert_eq!(live[0], live[1]);
    assert_eq!(live, rows(&session.reopened()));
}

#[test]
fn a_table_inserted_in_a_cell_goes_to_the_caret_with_a_paragraph_after_it() {
    let body = format!(
        "<w:p><w:r><w:t>top</w:t></w:r></w:p>{}",
        table(&[6000], "", &[&[(6000, "before after")]])
    );
    for caret in [0, 7, 12] {
        let mut session = Session::open(&body, &[]);
        let original = session.xml();
        apply(
            &mut session,
            json!({"type": "insert_table", "after_paragraph": 1, "rows": 1, "columns": 2, "column_widths": [], "caret_offset": caret}),
        );
        let xml = session.xml();
        let outer = &xml[xml.find("<w:tbl>").unwrap()..xml.rfind("</w:tbl>").unwrap()];
        let inner = outer[1..].find("<w:tbl>").expect("a nested table") + 1;
        let inner_end = inner + outer[inner..].find("</w:tbl>").unwrap() + "</w:tbl>".len();
        // `w:tc` must end in a paragraph: Word calls the file damaged if not.
        let after = &outer[inner_end..];
        assert!(
            ["<w:p>", "<w:p ", "<w:p/>"]
                .iter()
                .any(|tag| after.starts_with(tag)),
            "{xml}"
        );
        assert_eq!(outer[..inner].contains("before"), caret > 0, "{xml}");
        assert_eq!(after.contains("after"), caret < 12, "{xml}");
        let reopened = session.reopened();
        assert_eq!(
            session.document.paragraph_count(),
            reopened.paragraph_count()
        );
        session.undo();
        assert_eq!(session.xml(), original);
        session.redo();
        assert_eq!(session.xml(), xml);
    }
}

#[test]
fn typing_beside_a_vml_picture_does_not_save_it_twice() {
    for wrapper in ["w:pict", "w:object"] {
        let body = format!(
            r##"<w:p><w:r><w:t xml:space="preserve">before </w:t></w:r><w:r><{wrapper}><v:shape xmlns:v="urn:schemas-microsoft-com:vml" id="s1" type="#_x0000_t75" style="width:72pt;height:36pt"><v:imagedata r:id="rId10"/></v:shape></{wrapper}></w:r></w:p>"##
        );
        let mut session = Session::open(&body, &[("image.png", common::png())]);
        apply(
            &mut session,
            json!({"type": "insert_text", "paragraph": 0, "offset": 0, "text": "new "}),
        );
        let xml = session.xml();
        assert!(xml.contains("new before"), "{xml}");
        assert_eq!(xml.matches("<v:imagedata ").count(), 1, "{xml}");
        assert!(!xml.contains("<w:drawing"), "{xml}");
        assert_eq!(
            session
                .reopened()
                .paragraph(0)
                .unwrap()
                .runs
                .iter()
                .filter(|run| run.image.is_some())
                .count(),
            1
        );
    }
}

/// Opens `body` with a styles and a numbering part beside it.
fn open_styled(body: &str, styles: &str, levels: &str) -> Session {
    use std::io::{Read, Write};
    const W: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
    const REL: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
    const TYPE: &str = "application/vnd.openxmlformats-officedocument.wordprocessingml";
    let plain = common::package(body, &[]);
    let mut source = zip::ZipArchive::new(std::io::Cursor::new(plain)).unwrap();
    let mut cursor = std::io::Cursor::new(Vec::new());
    {
        let mut zip = zip::ZipWriter::new(&mut cursor);
        let options = zip::write::SimpleFileOptions::default();
        for index in 0..source.len() {
            let mut file = source.by_index(index).unwrap();
            let name = file.name().unwrap().into_owned();
            let mut text = String::new();
            file.read_to_string(&mut text).unwrap();
            if name == "[Content_Types].xml" {
                text = text.replace(
                    "</Types>",
                    &format!(r#"<Override PartName="/word/styles.xml" ContentType="{TYPE}.styles+xml"/><Override PartName="/word/numbering.xml" ContentType="{TYPE}.numbering+xml"/></Types>"#),
                );
            } else if name == "word/_rels/document.xml.rels" {
                text = text.replace(
                    "</Relationships>",
                    &format!(r#"<Relationship Id="rId1" Type="{REL}/styles" Target="styles.xml"/><Relationship Id="rId2" Type="{REL}/numbering" Target="numbering.xml"/></Relationships>"#),
                );
            }
            zip.start_file(name, options).unwrap();
            zip.write_all(text.as_bytes()).unwrap();
        }
        for (name, text) in [
            (
                "word/styles.xml",
                format!(r#"<w:styles xmlns:w="{W}">{styles}</w:styles>"#),
            ),
            (
                "word/numbering.xml",
                format!(
                    r#"<w:numbering xmlns:w="{W}"><w:abstractNum w:abstractNumId="0">{levels}</w:abstractNum><w:num w:numId="1"><w:abstractNumId w:val="0"/></w:num></w:numbering>"#
                ),
            ),
        ] {
            zip.start_file(name, options).unwrap();
            zip.write_all(text.as_bytes()).unwrap();
        }
        zip.finish().unwrap();
    }
    Session::new(common::load(&cursor.into_inner()))
}

const TABLE_STYLE: &str = r#"<w:style w:type="paragraph" w:default="1" w:styleId="Normal"><w:name w:val="Normal"/><w:pPr><w:spacing w:after="200"/></w:pPr></w:style><w:style w:type="table" w:default="1" w:styleId="TableNormal"><w:name w:val="Normal Table"/><w:tblPr><w:tblCellMar><w:left w:w="108" w:type="dxa"/><w:right w:w="108" w:type="dxa"/></w:tblCellMar></w:tblPr></w:style><w:style w:type="table" w:styleId="Tight"><w:name w:val="Tight"/><w:basedOn w:val="TableNormal"/><w:pPr><w:spacing w:after="0" w:line="240" w:lineRule="auto"/></w:pPr></w:style>"#;

/// What each paragraph's indent and spacing come to.
fn paragraph_formats(document: &WordDocument) -> Vec<String> {
    (0..document.paragraph_count())
        .map(|index| {
            let props = document.paragraph(index).unwrap().properties.as_ref();
            format!(
                "{:?} {:?}",
                props.and_then(|props| props.indent.as_ref()),
                props.and_then(|props| props.spacing.as_ref())
            )
        })
        .collect()
}

#[test]
fn a_list_in_a_table_keeps_its_level_indent_after_a_row_is_added() {
    let styles = format!(
        r#"{TABLE_STYLE}<w:style w:type="paragraph" w:styleId="List"><w:name w:val="List Item"/><w:basedOn w:val="Normal"/><w:pPr><w:ind w:left="1400" w:firstLine="200"/></w:pPr></w:style>"#
    );
    let levels = r#"<w:lvl w:ilvl="0"><w:start w:val="1"/><w:numFmt w:val="decimal"/><w:lvlText w:val="%1."/><w:pPr><w:ind w:left="400" w:hanging="400"/></w:pPr></w:lvl>"#;
    let body = table(&[4000], "", &[&[(4000, "item")]]).replace(
        "<w:p><w:r>",
        r#"<w:p><w:pPr><w:pStyle w:val="List"/><w:numPr><w:ilvl w:val="0"/><w:numId w:val="1"/></w:numPr></w:pPr><w:r>"#,
    );
    let mut session = open_styled(&body, &styles, levels);
    let before = paragraph_formats(&session.document);
    apply(
        &mut session,
        json!({"type": "insert_table_row", "table_order_index": 0, "row_index": 1}),
    );
    let after = paragraph_formats(&session.document);
    assert_eq!(after[0], before[0]);
    assert_eq!(after, paragraph_formats(&session.reopened()));
}

#[test]
fn unmerged_cells_take_the_table_styles_spacing() {
    let body = r#"<w:tbl><w:tblPr><w:tblStyle w:val="Tight"/><w:tblW w:w="0" w:type="auto"/></w:tblPr><w:tblGrid><w:gridCol w:w="2000"/><w:gridCol w:w="2000"/></w:tblGrid><w:tr><w:tc><w:tcPr><w:tcW w:w="4000" w:type="dxa"/><w:gridSpan w:val="2"/></w:tcPr><w:p><w:r><w:t>a</w:t></w:r></w:p></w:tc></w:tr></w:tbl><w:p/>"#;
    let mut session = open_styled(body, TABLE_STYLE, "");
    apply(
        &mut session,
        json!({"type": "unmerge_table_cells", "table_order_index": 0, "target_cells": [{"row": 0, "column": 0, "column_span": 2}]}),
    );
    let formats = paragraph_formats(&session.document);
    assert_eq!(formats.len(), 3);
    assert_eq!(formats[0], formats[1]);
    assert_eq!(formats, paragraph_formats(&session.reopened()));
}

#[test]
fn text_turned_into_a_table_gets_table_grid() {
    let mut session = open_styled(
        "<w:p><w:r><w:t>a,b</w:t></w:r></w:p><w:p/>",
        TABLE_STYLE,
        "",
    );
    apply(
        &mut session,
        json!({"type": "convert_text_to_table", "start_paragraph": 0, "end_paragraph": 0, "separator": "comma"}),
    );
    for document in [&session.document, &session.reopened()] {
        let table = document.table_by_order(0).unwrap();
        assert!(
            table
                .resolved_style
                .as_ref()
                .is_some_and(|style| style.borders.is_some()),
            "{:?}",
            table.style_name
        );
    }
}

#[test]
fn a_heading_leaves_a_links_underline_its_own_colour() {
    // The document's defaults name an underline colour and no underline.
    let styles = r#"<w:docDefaults><w:rPrDefault><w:rPr><w:u w:color="000000"/></w:rPr></w:rPrDefault></w:docDefaults><w:style w:type="paragraph" w:default="1" w:styleId="Normal"><w:name w:val="Normal"/></w:style><w:style w:type="paragraph" w:styleId="Heading1"><w:name w:val="heading 1"/><w:basedOn w:val="Normal"/><w:rPr><w:sz w:val="40"/></w:rPr></w:style><w:style w:type="character" w:styleId="Link"><w:name w:val="Hyperlink"/><w:rPr><w:u w:val="single" w:color="0000FF"/></w:rPr></w:style>"#;
    let body = r#"<w:p><w:r><w:rPr><w:rStyle w:val="Link"/></w:rPr><w:t>link</w:t></w:r><w:r><w:rPr><w:u w:val="single" w:color="FF0000"/></w:rPr><w:t>own</w:t></w:r></w:p>"#;
    let mut session = open_styled(body, styles, "");
    apply(
        &mut session,
        json!({"type": "set_paragraph_style", "start_paragraph": 0, "end_paragraph": 0, "style_id": "Heading1"}),
    );
    let colours = |document: &WordDocument| {
        document
            .paragraph(0)
            .unwrap()
            .runs
            .iter()
            .map(|run| run.properties.as_ref().unwrap().underline_color.clone())
            .collect::<Vec<_>>()
    };
    let live = colours(&session.document);
    assert_ne!(live[0].as_deref(), Some("000000"));
    assert_eq!(live[1].as_deref(), Some("FF0000"));
    assert_eq!(live, colours(&session.reopened()));
}

#[test]
fn a_copied_row_keeps_the_source_rows_formatting_in_the_file() {
    let body = r#"<w:tbl><w:tblPr><w:tblW w:w="0" w:type="auto"/></w:tblPr><w:tblGrid><w:gridCol w:w="4000"/></w:tblGrid><w:tr><w:tblPrEx><w:tblInd w:w="300" w:type="dxa"/></w:tblPrEx><w:tc><w:tcPr><w:tcW w:w="4000" w:type="dxa"/><w:tcBorders><w:top w:val="double" w:sz="8" w:space="0" w:color="00AA00"/></w:tcBorders><w:shd w:val="clear" w:color="auto" w:fill="FFEEDD"/></w:tcPr><w:p><w:pPr><w:jc w:val="right"/></w:pPr><w:r><w:t>one</w:t></w:r></w:p><w:p><w:pPr><w:spacing w:before="120"/></w:pPr><w:r><w:t>two</w:t></w:r></w:p></w:tc></w:tr><w:tr><w:tc><w:tcPr><w:tcW w:w="4000" w:type="dxa"/></w:tcPr><w:p/></w:tc></w:tr></w:tbl><w:p/>"#;
    for target in [0, 2] {
        let mut session = Session::open(body, &[]);
        let before = session.xml();
        apply(
            &mut session,
            json!({"type": "clone_table_row", "table_order_index": 0, "source_row": 0, "target_row": target, "clear_text": true}),
        );
        let xml = session.xml();
        for tag in [
            "<w:tblPrEx>",
            r#"w:color="00AA00""#,
            r#"w:fill="FFEEDD""#,
            r#"<w:jc w:val="right"/>"#,
            r#"<w:spacing w:before="120"/>"#,
        ] {
            assert_eq!(xml.matches(tag).count(), 2, "{tag} in {xml}");
        }
        assert_eq!(xml.matches("<w:tcBorders>").count(), 2, "{xml}");
        assert_eq!(
            paragraph_formats(&session.document),
            paragraph_formats(&session.reopened())
        );
        session.undo();
        assert_eq!(session.xml(), before);
    }
}

#[test]
fn a_copied_row_keeps_the_tables_in_its_cells() {
    let body = r#"<w:tbl><w:tblPr><w:tblW w:w="0" w:type="auto"/></w:tblPr><w:tblGrid><w:gridCol w:w="6000"/></w:tblGrid><w:tr><w:tc><w:tcPr><w:tcW w:w="6000" w:type="dxa"/></w:tcPr><w:p><w:r><w:t>above</w:t></w:r></w:p><w:tbl><w:tblPr><w:tblW w:w="3000" w:type="dxa"/><w:jc w:val="center"/></w:tblPr><w:tblGrid><w:gridCol w:w="3000"/></w:tblGrid><w:tr><w:tc><w:tcPr><w:tcW w:w="3000" w:type="dxa"/><w:shd w:val="clear" w:color="auto" w:fill="FFEEDD"/></w:tcPr><w:p><w:r><w:t>inner</w:t></w:r></w:p></w:tc></w:tr></w:tbl><w:p><w:r><w:t>below</w:t></w:r></w:p></w:tc></w:tr></w:tbl><w:p/>"#;
    for clear in [false, true] {
        let mut session = Session::open(body, &[]);
        let before = session.xml();
        apply(
            &mut session,
            json!({"type": "clone_table_row", "table_order_index": 0, "source_row": 0, "target_row": 1, "clear_text": clear}),
        );
        let xml = session.xml();
        assert_eq!(xml.matches("<w:tbl>").count(), 3, "{xml}");
        assert_eq!(xml.matches(r#"<w:jc w:val="center"/>"#).count(), 2, "{xml}");
        assert_eq!(xml.matches(r#"w:fill="FFEEDD""#).count(), 2, "{xml}");
        assert_eq!(xml.matches("inner").count(), if clear { 1 } else { 2 });
        let texts = |document: &WordDocument| {
            (0..document.paragraph_count())
                .map(|index| {
                    let runs = &document.paragraph(index).unwrap().runs;
                    runs.iter().map(|run| run.text.as_str()).collect::<String>()
                })
                .collect::<Vec<_>>()
        };
        assert_eq!(texts(&session.document), texts(&session.reopened()));
        session.undo();
        assert_eq!(session.xml(), before);
    }
}

#[test]
fn a_position_tab_survives_a_note_or_a_format_beside_it() {
    let tab = r#"<w:ptab w:relativeTo="margin" w:alignment="right" w:leader="dot"/>"#;
    let clear = r#"<w:br w:clear="all"/>"#;
    let body =
        format!("<w:p><w:r><w:t>one</w:t>{tab}<w:t>two</w:t>{clear}<w:t>three</w:t></w:r></w:p>");
    for command in [
        json!({"type": "insert_footnote", "paragraph": 0, "offset": 2, "text": "note"}),
        json!({"type": "insert_footnote", "paragraph": 0, "offset": 3, "text": "note"}),
        json!({"type": "insert_footnote", "paragraph": 0, "offset": 5, "text": "note"}),
        json!({"type": "apply_bold", "start_paragraph": 0, "start_offset": 1, "end_paragraph": 0, "end_offset": 5, "enabled": true}),
        json!({"type": "insert_text", "paragraph": 0, "offset": 1, "text": "x"}),
    ] {
        let mut session = Session::open(&body, &[]);
        let before = session.xml();
        apply(&mut session, command.clone());
        let xml = session.xml();
        assert_eq!(xml.matches(tab).count(), 1, "{command}: {xml}");
        assert_eq!(xml.matches(clear).count(), 1, "{command}: {xml}");
        assert!(!xml.contains("<w:tab/>"), "{command}: {xml}");
        session.undo();
        assert_eq!(session.xml(), before, "{command}");
    }
}

#[test]
fn undoing_a_column_resize_leaves_cells_without_a_width_without_one() {
    let cell = "<w:tc><w:tcPr/><w:p><w:r><w:t>a</w:t></w:r></w:p></w:tc>";
    let body = format!(
        r#"<w:tbl><w:tblPr><w:tblW w:w="4968" w:type="dxa"/></w:tblPr><w:tblGrid><w:gridCol w:w="1440"/></w:tblGrid><w:tr>{cell}{cell}</w:tr></w:tbl><w:p/>"#
    );
    let mut session = Session::open(&body, &[]);
    let before = session.xml();
    apply(
        &mut session,
        json!({"type": "resize_table_column_right_edge", "table_order_index": 0, "column_index": 0, "new_width": 92.0}),
    );
    assert!(session.xml().contains("<w:tcW "), "{}", session.xml());
    session.undo();
    assert_eq!(session.xml(), before);
}

#[test]
fn a_table_in_a_text_box_keeps_its_styles_spacing_after_an_edit() {
    let table = r#"<w:tbl><w:tblPr><w:tblStyle w:val="Tight"/><w:tblW w:w="0" w:type="auto"/></w:tblPr><w:tblGrid><w:gridCol w:w="2000"/></w:tblGrid><w:tr><w:tc><w:tcPr><w:tcW w:w="2000" w:type="dxa"/></w:tcPr><w:p><w:r><w:t>boxed</w:t></w:r></w:p></w:tc></w:tr></w:tbl><w:p/>"#;
    let body = format!(
        r#"<w:p><w:r><w:drawing><wp:inline distT="0" distB="0" distL="0" distR="0"><wp:extent cx="2743200" cy="914400"/><wp:docPr id="1" name="Box"/><wp:cNvGraphicFramePr/><a:graphic><a:graphicData uri="http://schemas.microsoft.com/office/word/2010/wordprocessingShape"><wps:wsp><wps:cNvSpPr txBox="1"/><wps:spPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="2743200" cy="914400"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom></wps:spPr><wps:txbx><w:txbxContent>{table}</w:txbxContent></wps:txbx><wps:bodyPr/></wps:wsp></a:graphicData></a:graphic></wp:inline></w:drawing></w:r></w:p>"#
    );
    let mut session = open_styled(&body, TABLE_STYLE, "");
    let boxed = (0..session.document.paragraph_count())
        .find(|&index| {
            let runs = &session.document.paragraph(index).unwrap().runs;
            runs.iter().any(|run| run.text == "boxed")
        })
        .expect("the cell in the text box");
    let before = paragraph_formats(&session.document);
    apply(
        &mut session,
        json!({"type": "set_paragraph_style", "start_paragraph": boxed, "end_paragraph": boxed, "style_id": "Normal"}),
    );
    let after = paragraph_formats(&session.document);
    assert_eq!(after, paragraph_formats(&session.reopened()));
    assert_eq!(after[boxed], before[boxed]);
}

#[test]
fn a_cleared_copy_of_a_row_has_no_field_result_left() {
    let body = r#"<w:tbl><w:tblPr/><w:tblGrid><w:gridCol w:w="2000"/></w:tblGrid><w:tr><w:tc><w:tcPr><w:tcW w:w="2000" w:type="dxa"/></w:tcPr><w:p><w:r><w:t>a</w:t></w:r><w:fldSimple w:instr=" DOCVARIABLE Channel "><w:r><w:t>saved</w:t></w:r></w:fldSimple></w:p></w:tc></w:tr></w:tbl><w:p/>"#;
    let mut session = Session::open(body, &[]);
    apply(
        &mut session,
        json!({"type": "clone_table_row", "table_order_index": 0, "source_row": 0, "target_row": 1, "clear_text": true}),
    );
    let xml = session.xml();
    assert_eq!(xml.matches("saved").count(), 1, "{xml}");
    let copy = session.document.paragraph(1).unwrap();
    assert!(
        copy.runs.iter().all(|run| run.field.is_none()),
        "{:?}",
        copy.runs
    );
}

#[test]
fn a_copy_of_a_row_keeps_the_code_of_its_fields() {
    let complex = |code: &str| {
        format!(
            r#"<w:p><w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText xml:space="preserve">{code}</w:instrText></w:r><w:r><w:fldChar w:fldCharType="separate"/></w:r><w:r><w:t>1</w:t></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r></w:p>"#
        )
    };
    let codes = [
        " DOCVARIABLE Channel ",
        r" PAGE \* ROMAN ",
        r" REF mark \r \h ",
        " NUMWORDS ",
    ];
    let paragraphs: String = codes.iter().map(|code| complex(code)).collect();
    let body = format!(
        r#"<w:tbl><w:tblPr/><w:tblGrid><w:gridCol w:w="2000"/></w:tblGrid><w:tr><w:tc><w:tcPr><w:tcW w:w="2000" w:type="dxa"/></w:tcPr><w:p><w:fldSimple w:instr=" DOCVARIABLE Simple "><w:r><w:t>saved</w:t></w:r></w:fldSimple></w:p>{paragraphs}</w:tc></w:tr></w:tbl><w:p/>"#
    );
    let mut session = Session::open(&body, &[]);
    apply(
        &mut session,
        json!({"type": "clone_table_row", "table_order_index": 0, "source_row": 0, "target_row": 1, "clear_text": false}),
    );
    let xml = session.xml();
    for code in codes.iter().chain([&" DOCVARIABLE Simple "]) {
        assert_eq!(xml.matches(code.trim()).count(), 2, "{code}: {xml}");
    }
}

#[test]
fn undoing_a_row_height_leaves_the_row_as_it_was() {
    let body = r#"<w:tbl><w:tblPr/><w:tblGrid><w:gridCol w:w="2000"/></w:tblGrid><w:tr><w:tblPrEx><w:jc w:val="left"/></w:tblPrEx><w:tc><w:tcPr><w:tcW w:w="2000" w:type="dxa"/></w:tcPr><w:p/></w:tc></w:tr></w:tbl><w:p/>"#;
    let mut session = Session::open(body, &[]);
    let opened = session.xml();
    apply(
        &mut session,
        json!({"type": "set_table_row_properties", "table_order_index": 0, "row": 0, "repeat_header": false, "cant_split": false}),
    );
    let before = session.xml();
    apply(
        &mut session,
        json!({"type": "resize_table_row_bottom_edge", "table_order_index": 0, "row_index": 0, "new_height": 67.0}),
    );
    let resized = session.xml();
    assert!(
        resized.contains("</w:tblPrEx><w:trPr><w:trHeight"),
        "{resized}"
    );
    session.undo();
    assert_eq!(session.xml(), before);
    session.undo();
    assert_eq!(session.xml(), opened);
}

#[test]
fn a_changed_table_style_brings_its_cell_margins() {
    let style = |id: &str, left: u32| {
        format!(
            r#"<w:style w:type="table" w:styleId="{id}"><w:name w:val="{id}"/><w:tblPr><w:tblCellMar><w:top w:w="40" w:type="dxa"/><w:left w:w="{left}" w:type="dxa"/></w:tblCellMar></w:tblPr></w:style>"#
        )
    };
    let styles = style("Narrow", 20) + &style("Wide", 400);
    let body = r#"<w:tbl><w:tblPr><w:tblStyle w:val="Narrow"/><w:tblCellMar><w:top w:w="100" w:type="dxa"/></w:tblCellMar></w:tblPr><w:tblGrid><w:gridCol w:w="2000"/></w:tblGrid><w:tr><w:tc><w:tcPr><w:tcW w:w="2000" w:type="dxa"/></w:tcPr><w:p/></w:tc></w:tr></w:tbl><w:p/>"#;
    let mut session = Session::new(common::load(&common::styled_package(body, &styles)));
    let margins =
        |document: &WordDocument| document.table_by_order(0).unwrap().cell_margins.clone();
    for (style, left) in [(json!("Wide"), Some(20.0)), (json!(null), None)] {
        apply(
            &mut session,
            json!({"type": "apply_table_named_style", "table_order_index": 0, "style_id": style}),
        );
        let live = margins(&session.document);
        assert_eq!(live, margins(&session.reopened()));
        let live = live.expect("the table's own margin stays");
        assert_eq!((live.top, live.left), (Some(5.0), left));
    }
}

#[test]
fn a_new_table_does_not_style_one_that_names_an_undefined_style() {
    let body = r#"<w:tbl><w:tblPr><w:tblStyle w:val="TableGrid"/></w:tblPr><w:tblGrid><w:gridCol w:w="2000"/></w:tblGrid><w:tr><w:tc><w:tcPr><w:tcW w:w="2000" w:type="dxa"/></w:tcPr><w:p/></w:tc></w:tr></w:tbl><w:p/>"#;
    let styles = r#"<w:style w:type="paragraph" w:default="1" w:styleId="Normal"><w:name w:val="Normal"/></w:style>"#;
    let mut session = Session::new(common::load(&common::styled_package(body, styles)));
    for after in [1, 1] {
        apply(
            &mut session,
            json!({"type": "insert_table", "after_paragraph": after, "rows": 1, "columns": 1}),
        );
    }
    for document in [&session.document, &session.reopened()] {
        let table = |order: usize| document.table_by_order(order).unwrap();
        assert_eq!(table(0).resolved_style, None);
        assert!(table(0).cell_margins.is_none());
        // Both new ones share the added Table Grid.
        assert!(table(1).resolved_style.is_some());
        assert_eq!(table(1).style_name, table(2).style_name);
    }
}

#[test]
fn a_merged_cell_turned_into_text_leaves_a_line_with_the_default_spacing() {
    let body = table(&[2000], "", &[&[(2000, "a")], &[(2000, "b")]]);
    let mut session = open_styled(&body, TABLE_STYLE, "");
    apply(
        &mut session,
        json!({"type": "merge_table_cells", "table_order_index": 0, "selected_cells": [
            {"row": 0, "column": 0, "column_span": 1}, {"row": 1, "column": 0, "column_span": 1}]}),
    );
    apply(
        &mut session,
        json!({"type": "convert_table_to_text", "table_order_index": 0, "separator": "tab"}),
    );
    let spacing = |document: &WordDocument| -> Vec<Option<f64>> {
        (0..document.paragraph_count())
            .map(|index| {
                let properties = document.paragraph(index)?.properties.as_ref()?;
                properties.spacing.as_ref()?.after.map(f64::from)
            })
            .collect()
    };
    let live = spacing(&session.document);
    assert!(live.iter().all(|after| *after == Some(10.0)), "{live:?}");
    assert_eq!(live, spacing(&session.reopened()));
}
