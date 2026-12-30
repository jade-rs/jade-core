//! An edit that keeps its paragraph's geometry keeps the completed pagination
//! in a document with floating objects. Pages, objects and paragraph positions
//! must then be the ones a layout of the edited document gives.
use super::*;
use jade_painter::recording::{Op, RecordingPainter};
use proptest::prelude::*;

const PARAGRAPHS: usize = 90;
const HOST_PAGES: usize = 60;

#[derive(Clone, Copy, Debug)]
struct Object {
    anchor: usize,
    wrap: WrapMode,
    from: &'static str,
    offset: f64,
    behind: bool,
}

#[derive(Clone, Copy, Debug)]
struct Edit {
    paragraph: usize,
    /// Characters typed: one keeps most paragraphs' lines, many add lines.
    typed: usize,
}

fn text_box(index: usize, object: Object) -> RunTextBox {
    RunTextBox {
        width_px: Some(170.0),
        height_px: Some(70.0),
        fill_color: Some("#FFEE00".into()),
        layout: RunImageLayout {
            kind: RunImageKind::Floating,
            wrap: object.wrap,
            behind_doc: object.behind,
            relative_height: Some(100 - index as u32),
            position_h: Some(ImagePosition {
                relative_from: Some("margin".into()),
                offset_px: Some(120.0),
                align: None,
            }),
            position_v: Some(ImagePosition {
                relative_from: Some(object.from.into()),
                offset_px: Some(object.offset),
                align: None,
            }),
            ..RunImageLayout::default()
        },
        blocks: vec![BodyElement::from_paragraph(Paragraph {
            runs: vec![Run {
                text: format!("box {index}"),
                ..band_plain_run()
            }],
            properties: None,
            node_id: None,
            comment_ranges: Vec::new(),
            comment_markers: Vec::new(),
        })],
        ..RunTextBox::default()
    }
}

fn paragraph_mut(document: &mut Document, index: usize) -> &mut Paragraph {
    let BodyElement::Paragraph(paragraph) = &mut document.body.as_mut().unwrap().elements[index]
    else {
        unreachable!("the test document has only paragraphs")
    };
    paragraph
}

fn document(objects: &[Object], mode: Option<u32>) -> Document {
    let texts: Vec<_> = (0..PARAGRAPHS)
        .map(|index| {
            format!(
                "p{index} {}",
                "word ".repeat([2, 45, 9, 130, 20][index % 5])
            )
        })
        .collect();
    let mut document =
        doc_with_paragraph_texts(&texts.iter().map(String::as_str).collect::<Vec<_>>());
    document.east_asian_line_breaking.compatibility_mode = mode;
    for (index, &object) in objects.iter().enumerate() {
        let mut run = band_plain_run();
        run.text = String::new();
        run.text_box = Some(text_box(index, object));
        paragraph_mut(&mut document, object.anchor)
            .runs
            .insert(0, run);
    }
    document
}

fn painted(page: &RecordingPainter) -> Vec<Op> {
    page.ops()
        .into_iter()
        .filter(|op| {
            matches!(
                op,
                Op::FillText(..) | Op::FillShapedText(..) | Op::FillRect(..)
            )
        })
        .collect()
}

fn objects(renderer: &CanvasRenderer<RecordingPainter>) -> serde_json::Value {
    serde_json::to_value(&*renderer.object_debug_regions.borrow()).unwrap()
}

/// Whether two positions are equal, but for the rounding of sums taken in a
/// different order.
fn close(actual: f64, expected: f64) -> bool {
    (actual - expected).abs() < 1e-6
}

/// Whether two of the ops `painted` keeps are equal, but for the rounding of
/// their coordinates.
fn same_op_but_for_rounding(actual: &Op, expected: &Op) -> bool {
    match (actual, expected) {
        (Op::FillText(text, x, y), Op::FillText(other, other_x, other_y)) => {
            text == other && close(*x, *other_x) && close(*y, *other_y)
        }
        (
            Op::FillShapedText(text, clusters, y),
            Op::FillShapedText(other, other_clusters, other_y),
        ) => {
            text == other
                && close(*y, *other_y)
                && clusters.len() == other_clusters.len()
                && clusters.iter().zip(other_clusters).all(
                    |((start, x), (other_start, other_x))| {
                        start == other_start && close(*x, *other_x)
                    },
                )
        }
        (Op::FillRect(x, y, w, h), Op::FillRect(other_x, other_y, other_w, other_h)) => {
            close(*x, *other_x) && close(*y, *other_y) && close(*w, *other_w) && close(*h, *other_h)
        }
        _ => actual == expected,
    }
}

/// Asserts that two screens have the same pages, and each page the same ops in
/// the same order, but for the rounding of coordinates.
fn assert_same_pages(actual: &[Vec<Op>], expected: &[Vec<Op>], label: &str) {
    assert_eq!(actual.len(), expected.len(), "{label}: page count");
    for (index, (actual, expected)) in actual.iter().zip(expected).enumerate() {
        let page = index + 1;
        for (op, (actual, expected)) in actual.iter().zip(expected).enumerate() {
            assert!(
                same_op_but_for_rounding(actual, expected),
                "{label}: page {page}, op {op}\n{actual:?}\n{expected:?}"
            );
        }
        assert_eq!(
            actual.len(),
            expected.len(),
            "{label}: page {page} op count"
        );
    }
}

/// Whether two values are equal, but for the rounding of positions.
fn same_but_for_rounding(actual: &serde_json::Value, expected: &serde_json::Value) -> bool {
    use serde_json::Value;
    match (actual, expected) {
        (Value::Number(actual), Value::Number(expected)) => {
            close(actual.as_f64().unwrap(), expected.as_f64().unwrap())
        }
        (Value::Array(actual), Value::Array(expected)) => {
            actual.len() == expected.len()
                && actual
                    .iter()
                    .zip(expected)
                    .all(|(actual, expected)| same_but_for_rounding(actual, expected))
        }
        (Value::Object(actual), Value::Object(expected)) => {
            actual.len() == expected.len()
                && actual.iter().all(|(key, actual)| {
                    expected
                        .get(key)
                        .is_some_and(|expected| same_but_for_rounding(actual, expected))
                })
        }
        _ => actual == expected,
    }
}

fn lay_out(document: &Document) -> (CanvasRenderer<RecordingPainter>, Vec<Vec<Op>>) {
    let (host, pages) = PerPageRecordingHost::new(HOST_PAGES);
    let mut renderer = CanvasRenderer::with_host(Box::new(host), false).unwrap();
    // A band paints only its lines, so whole pages are compared without it.
    renderer.band_redraw_enabled = false;
    renderer.render(document, &options()).unwrap();
    assert!(renderer.last_layout_complete);
    let painted = pages.iter().map(painted).collect();
    (renderer, painted)
}

fn options() -> Options {
    Options {
        show_crop_marks: false,
        ..options_for_seek_tests()
    }
}

/// The renderer's index of a body paragraph. A text box's own paragraph is
/// counted right after its anchor.
fn paragraph_index(objects: &[Object], element: usize) -> usize {
    element
        + objects
            .iter()
            .filter(|object| object.anchor < element)
            .count()
}

/// Returns how many edits kept the completed pagination.
fn check(objects_in: &[Object], mode: Option<u32>, edits: &[Edit]) -> usize {
    let mut document = document(objects_in, mode);
    let (host, pages) = PerPageRecordingHost::new(HOST_PAGES);
    let mut renderer = CanvasRenderer::with_host(Box::new(host), false).unwrap();
    renderer.band_redraw_enabled = false;
    renderer.render(&document, &options()).unwrap();
    let mut screen: Vec<_> = pages.iter().map(painted).collect();
    let mut kept = 0;

    for (step, edit) in edits.iter().enumerate() {
        let label = format!("step {step} {edit:?}, objects {objects_in:?}, mode {mode:?}");
        let run = paragraph_mut(&mut document, edit.paragraph)
            .runs
            .last_mut()
            .unwrap();
        run.text.insert_str(1, &"i".repeat(edit.typed));

        let edited = paragraph_index(objects_in, edit.paragraph);

        for page in &pages {
            page.clear();
        }
        renderer.clear_dirty_regions();
        let height = renderer.cached_paragraph_height(edited).unwrap();
        let page = renderer.cached_paragraph_start_page(edited).unwrap();
        renderer.set_visible_page_range(Some(page..=page + 1));
        renderer.set_layout_page_limit(Some(page + 1));
        renderer.set_incremental_dirty_from(edited);
        let prepared = renderer.prepare_completed_pagination_edit(edited, height);
        assert_eq!(
            prepared,
            objects_in
                .iter()
                .all(|object| object.anchor != edit.paragraph),
            "{label}"
        );
        if !prepared {
            renderer.invalidate_layout_from(edited);
        }
        renderer.invalidate_paragraph_wrap_cache_from(edited);
        renderer.mark_dirty_from_paragraph_to_end_bounded(edited, page + 1);
        renderer.render(&document, &options()).unwrap();

        let (fresh, expected) = lay_out(&document);
        if renderer.last_layout_complete {
            kept += usize::from(prepared);
            for (screen, page) in screen.iter_mut().zip(&pages) {
                let ops = painted(page);
                if !ops.is_empty() {
                    *screen = ops;
                }
            }
            assert_same_pages(&screen, &expected, &label);
            let (actual, expected) = (objects(&renderer), objects(&fresh));
            assert!(
                same_but_for_rounding(&actual, &expected),
                "{label}: objects\n{actual}\n{expected}"
            );
            for index in 0..PARAGRAPHS + objects_in.len() {
                assert_eq!(
                    renderer.cached_paragraph_start_page(index),
                    fresh.cached_paragraph_start_page(index),
                    "{label}: paragraph {index}"
                );
            }
        } else {
            // The edit moved what follows it: lay the document out to its end.
            for page in &pages {
                page.clear();
            }
            renderer.set_visible_page_range(None);
            renderer.set_layout_page_limit(None);
            renderer.invalidate_layout_from(0);
            renderer.mark_full_repaint();
            renderer.render(&document, &options()).unwrap();
            screen = pages.iter().map(painted).collect();
            assert_same_pages(&screen, &expected, &format!("{label}: laid out again"));
        }
    }
    kept
}

const LOGO: Object = Object {
    anchor: 0,
    wrap: WrapMode::None,
    from: "page",
    offset: 40.0,
    behind: false,
};

#[test]
fn typing_beside_and_after_floating_objects_keeps_every_later_page() {
    let around = Object {
        anchor: 7,
        wrap: WrapMode::Square,
        from: "paragraph",
        offset: 10.0,
        behind: false,
    };
    let behind = Object {
        anchor: 40,
        behind: true,
        ..LOGO
    };
    let edits = [5, 8, 1, 39, 41, 80].map(|paragraph| Edit {
        paragraph,
        typed: 1,
    });
    for mode in [None, Some(14), Some(15)] {
        assert!(check(&[LOGO, around, behind], mode, &edits) >= 4);
    }
}

#[test]
fn page_float_before_a_paragraph_float_keeps_text_at_the_same_position() {
    let objects = [
        Object {
            anchor: 63,
            wrap: WrapMode::TopAndBottom,
            from: "paragraph",
            offset: 0.0,
            behind: false,
        },
        Object {
            anchor: 54,
            wrap: WrapMode::TopAndBottom,
            from: "page",
            offset: 212.67209105112295,
            behind: false,
        },
    ];
    check(
        &objects,
        None,
        &[Edit {
            paragraph: 64,
            typed: 1,
        }],
    );
}

fn object() -> impl Strategy<Value = Object> {
    (
        0..PARAGRAPHS,
        prop_oneof![
            Just(WrapMode::None),
            Just(WrapMode::Square),
            Just(WrapMode::TopAndBottom)
        ],
        prop_oneof![Just("page"), Just("paragraph"), Just("margin")],
        -60.0..260.0f64,
        any::<bool>(),
    )
        .prop_map(|(anchor, wrap, from, offset, behind)| Object {
            anchor,
            wrap,
            from,
            offset,
            behind,
        })
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(24))]
    #[test]
    fn edits_among_floating_objects_match_a_full_layout(
        objects in proptest::collection::vec(object(), 1..5),
        mode in prop_oneof![Just(None), Just(Some(14)), Just(Some(15))],
        edits in proptest::collection::vec(
            (0..PARAGRAPHS, prop_oneof![4 => Just(1usize), 1 => Just(90usize)])
                .prop_map(|(paragraph, typed)| Edit { paragraph, typed }),
            1..5,
        ),
    ) {
        check(&objects, mode, &edits);
    }
}
