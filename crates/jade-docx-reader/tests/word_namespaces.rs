use jade_docx_reader::{BodyElement, Document, DocumentParser};
use proptest::prelude::*;

const WORD: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";

fn text(document: &Document) -> String {
    document
        .body
        .as_ref()
        .expect("document body")
        .elements
        .iter()
        .flat_map(|element| match element {
            BodyElement::Paragraph(paragraph) => paragraph.runs.iter(),
            _ => panic!("paragraph expected"),
        })
        .map(|run| run.text.as_str())
        .collect()
}

#[test]
fn aliased_word_namespace_reads_text_and_raw_tree() {
    let xml = format!(
        r#"<ns0:document xmlns:ns0="{WORD}"><ns0:body><ns0:p><ns0:r><ns0:t xml:space="preserve"> 日本語 &amp; text </ns0:t></ns0:r></ns0:p></ns0:body></ns0:document>"#
    );
    let parser = DocumentParser::new();
    assert_eq!(
        text(&parser.parse_document_xml(&xml).unwrap()),
        " 日本語 & text "
    );
    let (document, tree) = parser.parse_document_xml_with_raw_tree(&xml).unwrap();
    assert_eq!(text(&document), " 日本語 & text ");
    assert_eq!(tree.unwrap().root().name, "w:document");
}

#[test]
fn default_namespace_and_scoped_alias_rebinding_are_resolved() {
    let xml = format!(
        r#"<document xmlns="{WORD}" xmlns:a="{WORD}"><body><a:p><a:r><a:t>Before</a:t></a:r></a:p><a:extension xmlns:a="urn:extension"><a:p><a:r><a:t>Hidden</a:t></a:r></a:p></a:extension><a:p><a:r><a:t>After</a:t></a:r></a:p></body></document>"#
    );
    assert_eq!(
        text(&DocumentParser::new().parse_document_xml(&xml).unwrap()),
        "BeforeAfter"
    );
}

#[test]
fn word_attribute_aliases_are_used_but_unqualified_attributes_are_not() {
    let xml = format!(
        r#"<document xmlns='{WORD}' xmlns:n='{WORD}'><body><p><pPr><jc val='left' n:val='right'/></pPr><r><t>Text</t></r></p></body></document>"#
    );
    let document = DocumentParser::new().parse_document_xml(&xml).unwrap();
    let BodyElement::Paragraph(paragraph) = &document.body.as_ref().unwrap().elements[0] else {
        panic!("paragraph expected");
    };
    assert_eq!(
        paragraph.properties.as_ref().unwrap().alignment.as_deref(),
        Some("right")
    );
}

#[test]
fn canonical_root_still_resolves_aliases_declared_in_the_body() {
    let xml = format!(
        r#"<w:document xmlns:w='{WORD}'><w:body><n:p xmlns:n='{WORD}'><n:r><n:t>Nested alias</n:t></n:r></n:p><p xmlns='{WORD}'><r><t xml:space='preserve'> and default</t></r></p></w:body></w:document>"#
    );
    let parser = DocumentParser::new();
    let (document, tree) = parser.parse_document_xml_with_raw_tree(&xml).unwrap();
    assert_eq!(text(&document), "Nested alias and default");
    assert!(tree
        .unwrap()
        .to_string()
        .unwrap()
        .contains("<w:t>Nested alias</w:t>"));
}

#[test]
fn inline_image_uses_scoped_drawing_and_relationship_namespace_aliases() {
    let xml = format!(
        r#"<w:document xmlns:w="{WORD}" xmlns:x="urn:extension" x:keep="img:custom">
        <w:body><w:p><w:r><w:drawing>
        <frame:inline xmlns:frame="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing">
            <frame:extent cx="914400" cy="457200"/>
            <img:graphic xmlns:img="http://schemas.openxmlformats.org/drawingml/2006/main">
                <img:graphicData><photo:pic xmlns:photo="http://schemas.openxmlformats.org/drawingml/2006/picture">
                    <photo:blipFill><img:blip xmlns:link="http://schemas.openxmlformats.org/officeDocument/2006/relationships" link:embed="rId7"/></photo:blipFill>
                </photo:pic></img:graphicData>
            </img:graphic>
        </frame:inline>
        </w:drawing></w:r></w:p></w:body></w:document>"#
    );
    let parser = DocumentParser::new();
    let (document, tree) = parser.parse_document_xml_with_raw_tree(&xml).unwrap();
    let body = document.body.unwrap();
    let image = body.elements[0]
        .as_paragraph()
        .unwrap()
        .runs
        .iter()
        .find_map(|run| run.image.as_ref())
        .expect("inline image");
    assert_eq!(image.relationship_id.as_deref(), Some("rId7"));
    assert_eq!((image.width_px, image.height_px), (Some(96.0), Some(48.0)));

    let raw = tree.unwrap().to_string().unwrap();
    assert!(raw.contains("<photo:pic"));
    assert!(raw.contains("x:keep=\"img:custom\""));
    assert_eq!(
        jade_docx_reader::DocxXmlDocument::parse(&xml)
            .unwrap()
            .to_string()
            .unwrap(),
        raw
    );
}

#[test]
fn aliased_wordprocessing_shape_keeps_its_anchor_and_text_frame() {
    use jade_docx_reader::document::{RunImageKind, TextBoxVerticalAlignment};

    let xml = format!(
        r#"<w:document xmlns:w="{WORD}">
        <w:body><w:p><w:r><w:drawing>
        <frame:anchor xmlns:frame="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing">
            <frame:positionH relativeFrom="page"><frame:posOffset>609600</frame:posOffset></frame:positionH>
            <frame:positionV relativeFrom="paragraph"><frame:posOffset>304800</frame:posOffset></frame:positionV>
            <frame:extent cx="914400" cy="457200"/><frame:wrapNone/>
            <frame:docPr id="1" name="Text Box 1"/>
            <art:graphic xmlns:art="http://schemas.openxmlformats.org/drawingml/2006/main">
              <art:graphicData uri="http://schemas.microsoft.com/office/word/2010/wordprocessingShape">
                <shape:wsp xmlns:shape="http://schemas.microsoft.com/office/word/2010/wordprocessingShape">
                  <shape:cNvSpPr txBox="1"/>
                  <shape:spPr><art:prstGeom prst="rect"><art:avLst/></art:prstGeom></shape:spPr>
                  <shape:txbx><w:txbxContent><w:p><w:r><w:t>Editable text</w:t></w:r></w:p></w:txbxContent></shape:txbx>
                  <shape:bodyPr lIns="114300" anchor="ctr"/>
                </shape:wsp>
              </art:graphicData>
            </art:graphic>
        </frame:anchor>
        </w:drawing></w:r></w:p></w:body></w:document>"#
    );
    let parser = DocumentParser::new();
    let (document, tree) = parser.parse_document_xml_with_raw_tree(&xml).unwrap();
    let body = document.body.unwrap();
    let text_box = body.elements[0]
        .as_paragraph()
        .unwrap()
        .runs
        .iter()
        .find_map(|run| run.text_box.as_ref())
        .expect("text box");
    assert_eq!(text_box.text, "Editable text");
    assert_eq!(text_box.layout.kind, RunImageKind::Floating);
    assert_eq!(
        (text_box.width_px, text_box.height_px),
        (Some(96.0), Some(48.0))
    );
    let horizontal = text_box.layout.position_h.as_ref().unwrap();
    let vertical = text_box.layout.position_v.as_ref().unwrap();
    assert_eq!(
        (horizontal.relative_from.as_deref(), horizontal.offset_px),
        (Some("page"), Some(64.0))
    );
    assert_eq!(
        (vertical.relative_from.as_deref(), vertical.offset_px),
        (Some("paragraph"), Some(32.0))
    );
    assert_eq!(text_box.insets.left_px, 12.0);
    assert_eq!(
        text_box.vertical_alignment,
        TextBoxVerticalAlignment::Center
    );

    let raw = tree.unwrap().to_string().unwrap();
    assert!(raw.contains("<frame:anchor"));
    assert!(raw.contains("<art:graphic"));
    assert!(raw.contains("<shape:bodyPr"));
    assert_eq!(
        jade_docx_reader::DocxXmlDocument::parse(&xml)
            .unwrap()
            .to_string()
            .unwrap(),
        raw
    );
}

#[test]
fn root_drawing_aliases_preserve_shape_group_and_relationships() {
    let xml = format!(
        r#"<w:document xmlns:w="{WORD}"
            xmlns:frame="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing"
            xmlns:art="http://schemas.openxmlformats.org/drawingml/2006/main"
            xmlns:group="http://schemas.microsoft.com/office/word/2010/wordprocessingGroup"
            xmlns:shape="http://schemas.microsoft.com/office/word/2010/wordprocessingShape"
            xmlns:link="http://schemas.openxmlformats.org/officeDocument/2006/relationships">
        <w:body><w:p>
          <w:hyperlink link:id="rId7"><w:r><w:t>Link</w:t></w:r></w:hyperlink>
          <w:r><w:drawing><frame:inline>
            <frame:extent cx="914400" cy="457200"/>
            <frame:docPr id="1" name="Group 1"/>
            <art:graphic><art:graphicData uri="http://schemas.microsoft.com/office/word/2010/wordprocessingGroup">
              <group:wgp>
                <group:cNvGrpSpPr/>
                <group:grpSpPr><art:xfrm>
                  <art:off x="0" y="0"/><art:ext cx="914400" cy="457200"/>
                  <art:chOff x="0" y="0"/><art:chExt cx="1000" cy="500"/>
                </art:xfrm></group:grpSpPr>
                <shape:wsp>
                  <shape:cNvSpPr txBox="1"/>
                  <shape:spPr><art:xfrm><art:off x="50" y="30"/><art:ext cx="700" cy="300"/></art:xfrm></shape:spPr>
                  <shape:txbx><w:txbxContent><w:p><w:r><w:t>Grouped text</w:t></w:r></w:p></w:txbxContent></shape:txbx>
                  <shape:bodyPr/>
                </shape:wsp>
              </group:wgp>
            </art:graphicData></art:graphic>
          </frame:inline></w:drawing></w:r>
        </w:p></w:body></w:document>"#
    );
    let parser = DocumentParser::new();
    let (document, raw) = parser.parse_document_xml_with_raw_tree(&xml).unwrap();
    let body = document.body.unwrap();
    let group = body.elements[0]
        .as_paragraph()
        .unwrap()
        .runs
        .iter()
        .find_map(|run| run.image.as_ref()?.shape_group.as_ref())
        .expect("shape group");
    assert_eq!(group.children.len(), 1);
    assert_eq!(group.children[0].text, "Grouped text");
    assert_eq!((group.children[0].x, group.children[0].y), (50.0, 30.0));

    let normalized = jade_docx_reader::word_namespaces::normalize(&xml).unwrap();
    assert!(normalized.contains(r#"<w:hyperlink r:id="rId7">"#));
    let raw = raw.unwrap().to_string().unwrap();
    assert!(raw.contains("<group:wgp"));
    assert!(raw.contains(r#"<w:hyperlink link:id="rId7">"#));
}

proptest! {
    #[test]
    fn arbitrary_word_prefix_matches_canonical_document(prefix in "ns[A-Za-z0-9_]{0,12}") {
        let canonical = format!(r#"<w:document xmlns:w="{WORD}"><w:body><w:p><w:r><w:t>Stable text</w:t></w:r></w:p></w:body></w:document>"#);
        let aliased = canonical.replace("w:", &format!("{prefix}:")).replace("xmlns:w=", &format!("xmlns:{prefix}="));
        let parser = DocumentParser::new();
        prop_assert_eq!(text(&parser.parse_document_xml(&aliased).unwrap()), text(&parser.parse_document_xml(&canonical).unwrap()));
    }

    #[test]
    fn normalization_preserves_unicode_text_and_namespace_scope(
        prefix in "ns[A-Za-z0-9_]{0,12}",
        content in "[ぁ-ん一-龥a-zA-Z0-9 &<>]{0,80}",
    ) {
        let escaped = quick_xml::escape::escape(&content);
        let xml = format!(r#"<{prefix}:document xmlns:{prefix}='{WORD}'><{prefix}:body><{prefix}:p><{prefix}:r><{prefix}:t xml:space='preserve'>{escaped}</{prefix}:t></{prefix}:r></{prefix}:p><{prefix}:opaque xmlns:{prefix}='urn:foreign'><{prefix}:p>hidden</{prefix}:p></{prefix}:opaque><{prefix}:p><{prefix}:r><{prefix}:t>after</{prefix}:t></{prefix}:r></{prefix}:p></{prefix}:body></{prefix}:document>"#);
        let normalized = jade_docx_reader::word_namespaces::normalize(&xml).unwrap();
        prop_assert_eq!(text(&DocumentParser::new().parse_document_xml(&xml).unwrap()), format!("{content}after"));
        let foreign = format!("<{prefix}:p>hidden</{prefix}:p>");
        prop_assert!(normalized.contains(&foreign));
        let repeated = jade_docx_reader::word_namespaces::normalize(&normalized).unwrap();
        prop_assert_eq!(repeated.as_ref(), normalized.as_ref());
    }
}

#[test]
fn only_a_part_with_another_word_prefix_is_rewritten() {
    use jade_docx_reader::word_namespaces::with_word_prefix;
    use std::borrow::Cow;

    let usual = format!(r#"<w:p xmlns:w="{WORD}"><w:r/></w:p>"#);
    assert!(matches!(with_word_prefix(&usual), Cow::Borrowed(_)));

    let canonical = format!(r#"<w:p xmlns:w="{WORD}" xmlns="{WORD}"><w:r w:x="1"/></w:p>"#);
    let default = format!(r#"<p xmlns="{WORD}" xmlns:n="{WORD}"><r n:x="1"/></p>"#);
    let rewritten = with_word_prefix(&default);
    assert!(rewritten.contains(r#"<w:r w:x="1"/>"#), "{rewritten}");
    assert_eq!(with_word_prefix(&canonical), canonical);

    // `w` means something else here, so the part is left alone.
    let foreign = format!(r#"<n:p xmlns:n="{WORD}" xmlns:w="urn:other"/>"#);
    assert_eq!(with_word_prefix(&foreign), foreign);
}
