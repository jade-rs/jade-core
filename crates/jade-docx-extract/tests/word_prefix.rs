//! The Word namespace may be bound to any prefix, in every part read here.

use jade_docx_extract::extract_from_xml_parts;

const WORD: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";

#[test]
fn text_and_numbers_are_read_under_any_prefix() {
    let parts = |prefix: &str| {
        [
            r#"<w:document xmlns:w="NS"><w:body><w:p><w:pPr><w:pStyle w:val="Item"/></w:pPr><w:r><w:t>text</w:t></w:r></w:p></w:body></w:document>"#,
            r#"<w:numbering xmlns:w="NS"><w:abstractNum w:abstractNumId="0"><w:lvl w:ilvl="0"><w:start w:val="1"/><w:numFmt w:val="decimal"/><w:lvlText w:val="%1."/></w:lvl></w:abstractNum><w:num w:numId="1"><w:abstractNumId w:val="0"/></w:num></w:numbering>"#,
            r#"<w:styles xmlns:w="NS"><w:style w:type="paragraph" w:styleId="Item"><w:pPr><w:numPr><w:numId w:val="1"/></w:numPr></w:pPr></w:style></w:styles>"#,
        ]
        .map(|xml| {
            xml.replace("xmlns:w", &format!("xmlns:{prefix}"))
                .replace("w:", &format!("{prefix}:"))
                .replace("NS", WORD)
        })
    };
    let read = |prefix: &str| {
        let [document, numbering, styles] = parts(prefix);
        extract_from_xml_parts(&document, Some(&numbering), Some(&styles)).unwrap()
    };
    let usual = read("w");
    assert_eq!(usual[0].accepted_text, "text");
    assert!(usual[0].accepted_numbering_text.starts_with("1."));
    assert_eq!(read("ns0"), usual);
}
