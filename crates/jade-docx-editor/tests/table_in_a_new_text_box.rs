//! A copied row writes its text boxes anew, with the tables inside them.

use jade_docx_editor::headless_api::apply_headless_commands_to_document;
use jade_docx_headless_api::{HeadlessCommand, HeadlessEditRequest};

mod common;
use common::Session;

const ROW: &str = r#"<w:tbl><w:tblPr/><w:tblGrid><w:gridCol w:w="5000"/></w:tblGrid><w:tr><w:tc><w:tcPr><w:tcW w:w="5000" w:type="dxa"/></w:tcPr><w:p><w:r><w:drawing><wp:anchor xmlns:wp="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing" distT="0" distB="0" distL="0" distR="0" simplePos="0" relativeHeight="1" behindDoc="0" locked="0" layoutInCell="1" allowOverlap="1"><wp:simplePos x="0" y="0"/><wp:positionH relativeFrom="column"><wp:posOffset>0</wp:posOffset></wp:positionH><wp:positionV relativeFrom="paragraph"><wp:posOffset>0</wp:posOffset></wp:positionV><wp:extent cx="2743200" cy="914400"/><wp:wrapNone/><wp:docPr id="3" name="Box"/><a:graphic xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"><a:graphicData uri="http://schemas.microsoft.com/office/word/2010/wordprocessingShape"><wps:wsp xmlns:wps="http://schemas.microsoft.com/office/word/2010/wordprocessingShape"><wps:cNvSpPr txBox="1"/><wps:spPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="2743200" cy="914400"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom></wps:spPr><wps:txbx><w:txbxContent><w:p><w:r><w:t>before</w:t></w:r></w:p><w:tbl><w:tblPr><w:tblStyle w:val="Grid"/></w:tblPr><w:tblGrid><w:gridCol w:w="1000"/><w:gridCol w:w="1000"/></w:tblGrid><w:tr><w:tc><w:tcPr><w:gridSpan w:val="2"/></w:tcPr><w:p><w:pPr><w:jc w:val="center"/></w:pPr><w:r><w:t>wide</w:t></w:r></w:p></w:tc></w:tr><w:tr><w:tc><w:p><w:r><w:t>left</w:t></w:r></w:p></w:tc><w:tc><w:tbl><w:tblPr/><w:tblGrid><w:gridCol w:w="500"/></w:tblGrid><w:tr><w:tc><w:p><w:r><w:t>inner</w:t></w:r></w:p></w:tc></w:tr></w:tbl><w:p/></w:tc></w:tr></w:tbl><w:p/></w:txbxContent></wps:txbx><wps:bodyPr/></wps:wsp></a:graphicData></a:graphic></wp:anchor></w:drawing></w:r></w:p></w:tc></w:tr></w:tbl><w:p/>"#;

/// The names of the blocks and the text in each text box.
fn boxes(xml: &str) -> Vec<String> {
    xml.split("<w:txbxContent>")
        .skip(1)
        .map(|rest| {
            let content = &rest[..rest.find("</w:txbxContent>").unwrap()];
            let mut shape = String::new();
            for part in content.split('<').skip(1) {
                let (tag, text) = part.split_once('>').unwrap();
                let name = tag.split([' ', '/']).next().unwrap();
                let closes = tag.starts_with('/');
                match tag.trim_start_matches('/').split([' ', '/']).next() {
                    Some("w:tbl") => shape.push(if closes { ']' } else { '[' }),
                    Some("w:tr") if !closes => shape.push('|'),
                    Some("w:tc") if !closes => shape.push(','),
                    Some("w:p") if !closes => shape.push('p'),
                    _ => {}
                }
                if name == "w:t" {
                    shape.push_str(text);
                }
            }
            shape
        })
        .collect()
}

#[test]
fn a_copied_row_keeps_the_table_in_its_text_box() {
    let mut session = Session::open(ROW, &[]);
    for clear_text in [false, true] {
        let request = HeadlessEditRequest {
            commands: vec![HeadlessCommand::CloneTableRow {
                table_order_index: 0,
                source_row: 0,
                target_row: 1,
                clear_text,
            }],
        };
        apply_headless_commands_to_document(&mut session.document, &request).unwrap();
    }
    let xml = session.xml();
    let full = "pbefore[|,pwide|,pleft,[|,pinner]p]p";
    let empty = "p[|,p|,p,[|,p]p]p";
    assert_eq!(boxes(&xml), [full, empty, full]);
    assert_eq!(xml.matches(r#"<w:tblStyle w:val="Grid"/>"#).count(), 3);
    assert_eq!(xml.matches(r#"<w:jc w:val="center"/>"#).count(), 3);
    assert_eq!(xml.matches(r#"<w:gridSpan w:val="2"/>"#).count(), 3);
}
