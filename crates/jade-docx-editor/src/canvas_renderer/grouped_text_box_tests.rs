//! A text box in a drawing group is laid out like a stand-alone one. Word for
//! Mac 16.118 prints both at the same coordinates.

use super::recording_host::RecordingHost;
use super::windows_layout_rule_tests::{package, Platform};
use super::*;
use crate::word_document::WordDocument;
use jade_docx_reader::word_platform::{set_word_layout_platform, WordLayoutPlatform};
use jade_painter::recording::{Op, RecordingPainter};

const EMU_PER_PT: i64 = 12_700;
const STYLES: &str = r#"<w:style w:type="paragraph" w:styleId="Tall"><w:name w:val="Tall"/><w:basedOn w:val="Normal"/><w:pPr><w:spacing w:before="100" w:line="400" w:lineRule="exact"/><w:jc w:val="center"/></w:pPr><w:rPr><w:sz w:val="28"/></w:rPr></w:style>"#;
const STORY: &str = r#"<w:p><w:r><w:t>Alpha</w:t></w:r></w:p><w:p><w:pPr><w:jc w:val="right"/></w:pPr><w:r><w:t>Right</w:t></w:r></w:p><w:p><w:pPr><w:spacing w:before="120" w:after="60"/><w:ind w:left="210" w:firstLine="100"/></w:pPr><w:r><w:t xml:space="preserve">Indented </w:t></w:r><w:r><w:rPr><w:sz w:val="36"/></w:rPr><w:t>big</w:t></w:r></w:p><w:p><w:pPr><w:pStyle w:val="Tall"/></w:pPr><w:r><w:t>Styled</w:t></w:r></w:p>"#;

/// Where a shape or a group is, in points: `(x, y, width, height)`.
type Rect = (i64, i64, i64, i64);

fn emu(value: i64) -> i64 {
    value * EMU_PER_PT
}

fn off_ext((x, y, width, height): Rect) -> String {
    format!(
        r#"<a:off x="{}" y="{}"/><a:ext cx="{}" cy="{}"/>"#,
        emu(x),
        emu(y),
        emu(width),
        emu(height)
    )
}

fn shape(rect: Rect, body: &str) -> String {
    format!(
        r#"<wps:wsp><wps:cNvSpPr txBox="1"/><wps:spPr><a:xfrm>{}</a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom></wps:spPr><wps:txbx><w:txbxContent>{STORY}</w:txbxContent></wps:txbx><wps:bodyPr {body}/></wps:wsp>"#,
        off_ext(rect)
    )
}

/// A `wpg:wgp` or `wpg:grpSp` at `rect` showing the `child` area of its own
/// coordinates.
fn group(tag: &str, flips: &str, rect: Rect, child: Rect, content: &str) -> String {
    let (x, y, width, height) = child;
    format!(
        r#"<wpg:{tag}><wpg:grpSpPr><a:xfrm {flips}>{}<a:chOff x="{}" y="{}"/><a:chExt cx="{}" cy="{}"/></a:xfrm></wpg:grpSpPr>{content}</wpg:{tag}>"#,
        off_ext(rect),
        emu(x),
        emu(y),
        emu(width),
        emu(height)
    )
}

/// A paragraph on an 18pt line grid anchoring `graphic` at `rect` of the page.
fn anchor((x, y, width, height): Rect, uri: &str, graphic: &str) -> String {
    format!(
        r#"<w:p><w:pPr><w:sectPr><w:pgSz w:w="12240" w:h="15840"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440" w:header="720" w:footer="720" w:gutter="0"/><w:docGrid w:type="lines" w:linePitch="360"/></w:sectPr></w:pPr><w:r><w:drawing><wp:anchor xmlns:wp="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:wps="http://schemas.microsoft.com/office/word/2010/wordprocessingShape" xmlns:wpg="http://schemas.microsoft.com/office/word/2010/wordprocessingGroup" distT="0" distB="0" distL="0" distR="0" simplePos="0" relativeHeight="1" behindDoc="0" locked="0" layoutInCell="1" allowOverlap="1"><wp:simplePos x="0" y="0"/><wp:positionH relativeFrom="page"><wp:posOffset>{}</wp:posOffset></wp:positionH><wp:positionV relativeFrom="page"><wp:posOffset>{}</wp:posOffset></wp:positionV><wp:extent cx="{}" cy="{}"/><wp:wrapNone/><wp:docPr id="1" name="Drawing"/><a:graphic><a:graphicData uri="http://schemas.microsoft.com/office/word/2010/{uri}">{graphic}</a:graphicData></a:graphic></wp:anchor></w:drawing></w:r></w:p>"#,
        emu(x),
        emu(y),
        emu(width),
        emu(height)
    )
}

fn grouped(rect: Rect, graphic: &str) -> String {
    anchor(rect, "wordprocessingGroup", graphic)
}

fn stand_alone(rect: Rect, body: &str) -> String {
    let (_, _, width, height) = rect;
    anchor(
        rect,
        "wordprocessingShape",
        &shape((0, 0, width, height), body),
    )
}

/// Renders `drawing` and a paragraph after it.
fn render(
    platform: WordLayoutPlatform,
    drawing: &str,
) -> (CanvasRenderer<RecordingPainter>, WordDocument, Vec<Op>) {
    let _restore = Platform;
    set_word_layout_platform(platform);
    let body = format!("{drawing}<w:p><w:r><w:t>After</w:t></w:r></w:p>");
    let model = futures::executor::block_on(WordDocument::load(
        &package(&body, "", STYLES, Some(15)),
        &Options::default(),
    ))
    .expect("load");
    let painter = RecordingPainter::with_width_per_char(10.0);
    let mut renderer = CanvasRenderer::with_host(
        Box::new(RecordingHost {
            painter: painter.clone(),
        }),
        false,
    )
    .expect("paged recording renderer");
    renderer.set_style_context(model.styles_part.clone().map(Rc::new), None);
    renderer.mark_full_repaint();
    renderer
        .render_with_numbering(
            model.document.as_ref().expect("document"),
            &Options::default(),
            model.numbering_part.as_ref(),
            None,
            None,
            None,
        )
        .expect("render");
    (renderer, model, painter.ops())
}

/// Every text drawn, with the page point its origin lands on and the
/// horizontal and vertical scale it is drawn at.
fn drawn(platform: WordLayoutPlatform, drawing: &str) -> Vec<(String, [i64; 4])> {
    let (_, _, ops) = render(platform, drawing);
    let mut stack = Vec::new();
    // x' = scale_x * x + dx, y' = scale_y * y + dy.
    let (mut scale, mut shift) = ((1.0, 1.0), (0.0, 0.0));
    let mut texts = Vec::new();
    let mut record = |text: &String, x: f64, y: f64, scale: (f64, f64), shift: (f64, f64)| {
        texts.push((
            text.clone(),
            [
                scale.0 * x + shift.0,
                scale.1 * y + shift.1,
                scale.0,
                scale.1,
            ]
            .map(|value| (value * 100.0).round() as i64),
        ));
    };
    for op in &ops {
        match op {
            Op::Save => stack.push((scale, shift)),
            Op::Restore => (scale, shift) = stack.pop().expect("balanced restore"),
            Op::Translate(x, y) => {
                shift = (shift.0 + scale.0 * x, shift.1 + scale.1 * y);
            }
            Op::Scale(x, y) => scale = (scale.0 * x, scale.1 * y),
            Op::Rotate(_) => panic!("no rotation expected"),
            Op::FillText(text, x, y) => record(text, *x, *y, scale, shift),
            Op::FillShapedText(text, clusters, y) => {
                record(text, clusters[0].1, *y, scale, shift);
            }
            _ => {}
        }
    }
    assert!(
        texts.iter().any(|(text, _)| text.contains('S')),
        "{texts:?}"
    );
    texts
}

#[test]
fn grouped_text_box_is_laid_out_like_a_stand_alone_one() {
    let rect = (100, 200, 180, 220);
    for body in [
        r#"lIns="74295" tIns="8890" rIns="74295" bIns="8890" anchor="t""#,
        r#"anchor="ctr""#,
        r#"anchor="b""#,
    ] {
        let child = shape((30, 50, 180, 220), body);
        let group = grouped(
            (90, 180, 300, 400),
            &group("wgp", "", (0, 0, 300, 400), (20, 30, 300, 400), &child),
        );
        for platform in [WordLayoutPlatform::Mac, WordLayoutPlatform::Windows] {
            assert_eq!(
                drawn(platform, &group),
                drawn(platform, &stand_alone(rect, body)),
                "{platform:?} {body}"
            );
        }
    }
}

#[test]
fn mac_group_scales_the_box_but_not_its_insets() {
    let nested = group(
        "grpSp",
        "",
        (20, 40, 90, 110),
        (0, 0, 45, 55),
        &shape((0, 0, 45, 55), ""),
    );
    let group = grouped(
        (60, 120, 400, 400),
        &group("wgp", "", (0, 0, 400, 400), (0, 0, 200, 200), &nested),
    );
    assert_eq!(
        drawn(WordLayoutPlatform::Mac, &group),
        drawn(
            WordLayoutPlatform::Mac,
            &stand_alone((100, 200, 180, 220), "")
        ),
    );
}

#[test]
fn mac_flipped_group_turns_its_text_only_upside_down() {
    let rect = (100, 200, 180, 220);
    let flipped = |flips: &str| {
        let child = shape((0, 0, 180, 220), "");
        drawn(
            WordLayoutPlatform::Mac,
            &grouped(
                rect,
                &group("wgp", flips, (0, 0, 180, 220), (0, 0, 180, 220), &child),
            ),
        )
    };
    let upright = drawn(WordLayoutPlatform::Mac, &stand_alone(rect, ""));
    assert_eq!(flipped(r#"flipH="1""#), upright);
    // Turned about the middle of the box, in hundredths of a pixel.
    let (sum_x, sum_y) = (50_667, 82_667);
    for ((text, [x, y, _, _]), (turned_text, turned)) in upright.iter().zip(flipped(r#"flipV="1""#))
    {
        assert_eq!(*text, turned_text);
        // The anchor's own marks stay where they are.
        if *x < sum_x / 4 || *y < sum_y / 4 {
            continue;
        }
        assert!(
            (x + turned[0] - sum_x).abs() <= 1 && (y + turned[1] - sum_y).abs() <= 1,
            "{text}: {turned:?}"
        );
        assert_eq!(turned[2..], [-100, -100], "{text}");
    }
}

#[test]
fn grouped_text_box_takes_no_paragraph_surface() {
    let group = grouped(
        (90, 180, 300, 400),
        &group(
            "wgp",
            "",
            (0, 0, 300, 400),
            (0, 0, 300, 400),
            &shape((0, 0, 180, 220), ""),
        ),
    );
    let (renderer, model, _) = render(WordLayoutPlatform::Mac, &group);
    let texts: Vec<_> = renderer
        .selection
        .paragraphs()
        .iter()
        .map(|paragraph| paragraph.text.as_str())
        .collect();
    assert_eq!(texts, ["", "After"]);
    assert_eq!(model.paragraph_count(), texts.len());
}

/// Word for Mac 16.118 leaves out the text of a grouped box that starts below
/// the page.
#[test]
fn mac_grouped_box_below_the_page_has_no_text() {
    let texts = |platform, top: i64| {
        let area = (0, 0, 100, 60);
        let shapes = shape((0, 0, 100, 60), "");
        let drawing = grouped(
            (100, top, 100, 60),
            &group("wgp", "", (0, 0, 100, 60), area, &shapes),
        );
        let (_, _, ops) = render(platform, &drawing);
        ops.iter()
            .filter(|op| {
                matches!(op, Op::FillText(text, ..) | Op::FillShapedText(text, ..) if text.starts_with('R'))
            })
            .count()
    };
    assert_eq!(texts(WordLayoutPlatform::Mac, 780), 1);
    assert_eq!(texts(WordLayoutPlatform::Mac, 793), 0);
    assert_eq!(texts(WordLayoutPlatform::Windows, 793), 1);
}
