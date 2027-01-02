//! A document opened for its first paint has no XML tree, so its runs have no
//! node ids yet. The caret must still step over each field at the length it
//! shows, before the tree is built and after.
use super::*;

const BODY: &str = r#"<w:p><w:r><w:t>at</w:t></w:r><w:fldSimple w:instr=" DATE \@ &quot;yyyy/MM/dd&quot; "><w:r><w:t>2026/01/01</w:t></w:r></w:fldSimple><w:r><w:t>tail</w:t></w:r></w:p><w:tbl><w:tblPr/><w:tblGrid><w:gridCol w:w="4000"/></w:tblGrid><w:tr><w:tc><w:tcPr><w:tcW w:w="4000" w:type="dxa"/></w:tcPr><w:p><w:r><w:t>p</w:t></w:r><w:fldSimple w:instr=" PAGE "><w:r><w:t>1</w:t></w:r></w:fldSimple><w:r><w:t>end</w:t></w:r></w:p></w:tc></w:tr></w:tbl><w:p><w:r><w:pict><v:shape xmlns:v="urn:schemas-microsoft-com:vml" style="width:200pt;height:60pt"><v:textbox><w:txbxContent><w:p><w:r><w:t>b</w:t></w:r><w:fldSimple w:instr=" PAGE "><w:r><w:t>1</w:t></w:r></w:fldSimple><w:r><w:t>x</w:t></w:r></w:p></w:txbxContent></v:textbox></v:shape></w:pict></w:r></w:p>"#;

fn painted(document: &WordDocument) -> CanvasRenderer<jade_painter::recording::RecordingPainter> {
    let (mut renderer, _) = recording_renderer();
    renderer.sync_word_document(document);
    renderer
        .render_with_numbering(
            document.document.as_ref().unwrap(),
            &Options::default(),
            None,
            None,
            None,
            None,
        )
        .unwrap();
    renderer
}

#[test]
fn a_field_counts_at_its_shown_length_before_the_first_edit() {
    let bytes = docx_with_body(BODY);
    let options = Options::default();
    let full = futures::executor::block_on(WordDocument::load(&bytes, &options)).unwrap();
    let mut opened =
        futures::executor::block_on(WordDocument::load_for_initial_render(&bytes, &options))
            .unwrap();
    assert!(opened.raw_document.is_none());
    painted(&full);
    painted(&opened);

    let caret = |document: &WordDocument| {
        [0, 1, 3]
            .map(|paragraph| {
                let length = document.paragraph_text_len_at(paragraph).unwrap();
                let rendered = document.rendered_paragraph_len(paragraph);
                let places = [0, 1, length].map(|at| {
                    document.model_to_rendered_text_position(TextPosition::new(paragraph, at))
                });
                let back = places.map(|at| document.rendered_to_model_text_position(at).offset);
                let text = document.rendered_paragraph_text(paragraph);
                (rendered, places.map(|at| at.offset), back, text)
            })
            .to_vec()
    };
    let expected = caret(&full);
    assert_eq!(expected[0].3.len(), "at2026/01/01tail".len());
    assert_eq!(expected[0].1, [0, 1, 16]);
    assert_eq!(expected[1].3, "p1end");
    assert_eq!(expected[2].3, "b1x");
    assert_eq!(caret(&opened), expected, "before the tree is built");
    opened.ensure_roundtrip_xml().unwrap();
    assert_eq!(caret(&opened), expected, "once it is");
}
