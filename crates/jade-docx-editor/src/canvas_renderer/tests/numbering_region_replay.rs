//! A numbered paragraph keeps its marker's region when a pass draws it from
//! the paragraph cache.
use super::*;

#[test]
fn a_replayed_paragraph_keeps_its_marker_region() {
    let numbering = NumberingPart::from_xml(
        r#"<w:numbering xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:abstractNum w:abstractNumId="1"><w:lvl w:ilvl="0"><w:start w:val="1"/><w:numFmt w:val="decimal"/><w:lvlText w:val="%1."/></w:lvl></w:abstractNum><w:num w:numId="1"><w:abstractNumId w:val="1"/></w:num></w:numbering>"#,
    )
    .unwrap();
    let mut document = doc_with_paragraph_texts(&["first", "second", "third"]);
    for element in &mut document.body.as_mut().unwrap().elements {
        let BodyElement::Paragraph(paragraph) = element else {
            unreachable!()
        };
        paragraph.properties = Some(ParagraphProperties {
            numbering: Some(jade_docx_reader::document::Numbering {
                id: Some("1".into()),
                level: Some(0),
            }),
            ..Default::default()
        });
    }
    let regions = |renderer: &CanvasRenderer<_>| -> Vec<_> {
        renderer
            .numbering_debug_regions()
            .into_iter()
            .map(|region| {
                (
                    region.page,
                    region.paragraph,
                    region.text,
                    region.x,
                    region.y,
                    region.width,
                )
            })
            .collect()
    };
    let (mut renderer, _) = recording_renderer();
    renderer
        .render_with_numbering(
            &document,
            &options_for_seek_tests(),
            Some(&numbering),
            None,
            None,
            None,
        )
        .unwrap();
    let drawn = regions(&renderer);
    assert_eq!(drawn.len(), 3, "{drawn:?}");

    let hits = renderer.paragraph_render_cache_stats().hits;
    renderer.mark_full_repaint();
    renderer.skip_change_detection_once();
    renderer.rerender_with_cached_state().unwrap();
    assert!(renderer.paragraph_render_cache_stats().hits > hits);
    assert_eq!(regions(&renderer), drawn);
}
