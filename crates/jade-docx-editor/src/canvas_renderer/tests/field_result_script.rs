//! A paragraph is laid out by the characters it shows, whether they are in a
//! run or in a field's result.
use super::*;

#[test]
fn japanese_in_a_field_result_gets_east_asian_rules() {
    let rules = |body: &str| {
        let document = futures::executor::block_on(WordDocument::load(
            &docx_with_body(body),
            &Options::default(),
        ))
        .unwrap();
        let (mut renderer, _) = recording_renderer();
        renderer.sync_word_document(&document);
        let rules = renderer.paragraph_east_asian_rules(None, document.paragraph(0).unwrap());
        (rules.use_east_asian_layout, rules.auto_space_dn)
    };
    let field = |result: &str| {
        format!(
            r#"<w:p><w:r><w:t>at</w:t></w:r><w:fldSimple w:instr=" DATE "><w:r><w:t>{result}</w:t></w:r></w:fldSimple></w:p>"#
        )
    };
    let text = rules("<w:p><w:r><w:t>at1月2日</w:t></w:r></w:p>");
    assert_eq!(text, (true, Some(true)));
    assert_eq!(rules(&field("1月2日")), text);
    assert!(!rules(&field("2026/01/02")).0);
}
