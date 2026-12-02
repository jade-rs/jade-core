//! `w:br w:clear` around a left square-wrapped shape
//! (`floating-square-wrap-clear-break.docx`): two short lines beside the
//! shape, a clearing break, then text.

use super::recording_host::recording_renderer;
use super::*;
use crate::word_document::WordDocument;
use jade_docx_reader::BreakClear;

const FIXTURE: &str = "floating-square-wrap-clear-break.docx";
/// The body paragraph that anchors the shape and holds the breaks.
const ANCHOR_PARAGRAPH: usize = 1;

fn fixture_document() -> Document {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../public/fixtures")
        .join(FIXTURE);
    let bytes = std::fs::read(path).expect(FIXTURE);
    let model =
        futures::executor::block_on(WordDocument::load(&bytes, &Options::default())).expect("load");
    (**model.document.as_ref().expect("document")).clone()
}

/// Replaces the clear side of the fixture's only clearing break.
fn with_clear(mut document: Document, clear: BreakClear) -> Document {
    let paragraph = document.body.as_mut().expect("body").elements[ANCHOR_PARAGRAPH]
        .as_paragraph_mut()
        .expect("anchor paragraph");
    let run = paragraph
        .runs
        .iter_mut()
        .find(|run| run.break_clear_at(0) != BreakClear::None)
        .expect("the reader keeps the clearing break");
    let controls = run.text_controls.as_mut().expect("controls");
    if clear == BreakClear::None {
        controls.break_clears.clear();
    } else {
        controls.break_clears[0].1 = clear;
    }
    document
}

struct Rendered {
    /// Bottom of the shape's exclusion (`distB` is zero).
    float_bottom: f64,
    float_right: f64,
    lines: Vec<LayoutLineDebug>,
}

fn render(document: &Document) -> Rendered {
    let mut renderer = recording_renderer();
    renderer
        .render(document, &Options::default())
        .expect("render");
    let region = renderer
        .text_box_debug_regions
        .borrow()
        .first()
        .cloned()
        .expect("the shape is rendered");
    Rendered {
        float_bottom: region.y + region.height,
        float_right: region.x + region.width,
        lines: renderer
            .layout_debug_lines()
            .into_iter()
            .filter(|line| line.paragraph == ANCHOR_PARAGRAPH)
            .collect(),
    }
}

/// The first line after the clearing break.
fn after_break(lines: &[LayoutLineDebug]) -> &LayoutLineDebug {
    lines
        .iter()
        .find(|line| line.text.starts_with("This text follows"))
        .unwrap_or_else(|| panic!("line after the break: {lines:#?}"))
}

#[test]
fn clear_all_starts_the_next_line_below_the_shape() {
    let plain = render(&with_clear(fixture_document(), BreakClear::None));
    let cleared = render(&fixture_document());

    // Both short lines sit beside the shape, which reaches below them.
    for rendered in [&plain, &cleared] {
        let beside: Vec<_> = rendered
            .lines
            .iter()
            .filter(|line| line.text.starts_with("Short line"))
            .collect();
        assert_eq!(beside.len(), 2, "{:#?}", rendered.lines);
        for line in beside {
            assert!(line.start_x >= rendered.float_right - 0.5, "{line:?}");
            assert!(line.top < rendered.float_bottom, "{line:?}");
        }
    }
    let plain_after = after_break(&plain.lines);
    assert!(
        plain_after.start_x >= plain.float_right - 0.5 && plain_after.top < plain.float_bottom,
        "without w:clear the text keeps wrapping beside the shape: {plain_after:?}"
    );

    let after = after_break(&cleared.lines);
    assert!(
        after.top >= cleared.float_bottom - 0.01,
        "w:clear=\"all\" starts the next line below the shape ({}): {after:?}",
        cleared.float_bottom
    );
    assert!(after.baseline >= cleared.float_bottom, "{after:?}");
    assert!(after.start_x < cleared.float_right - 0.5, "{after:?}");
}

#[test]
fn clear_left_clears_a_left_shape() {
    let left = render(&with_clear(fixture_document(), BreakClear::Left));
    let all = render(&fixture_document());
    let after = after_break(&left.lines);
    assert!(after.baseline >= left.float_bottom, "{after:?}");
    assert_eq!(after.top, after_break(&all.lines).top);
}

#[test]
fn clear_right_and_none_leave_a_left_shape_alone() {
    let plain = render(&with_clear(fixture_document(), BreakClear::None));
    let right = render(&with_clear(fixture_document(), BreakClear::Right));
    let expected = after_break(&plain.lines);
    let after = after_break(&right.lines);
    assert_eq!(
        (after.top, after.baseline, after.start_x),
        (expected.top, expected.baseline, expected.start_x),
        "w:clear=\"right\" does not move a line beside a left shape"
    );
    assert_eq!(plain.lines.len(), right.lines.len());
}

/// A late edit after the clearing break relayouts from a seek snapshot to
/// the same lines as a full layout of the edited document.
#[test]
fn late_edit_after_a_clearing_break_matches_a_full_layout() {
    let mut document = fixture_document();
    let last = document.body.as_ref().expect("body").elements.len() - 1;
    let mut renderer = recording_renderer();
    renderer
        .render(&document, &Options::default())
        .expect("first render");
    let paragraph = document.body.as_mut().expect("body").elements[last]
        .as_paragraph_mut()
        .expect("last paragraph");
    paragraph.runs[0].text.push_str(" Edited.");
    renderer.set_incremental_dirty_from(last);
    renderer
        .render(&document, &Options::default())
        .expect("edit render");
    let incremental = renderer.layout_debug_lines();

    let mut fresh = recording_renderer();
    fresh
        .render(&document, &Options::default())
        .expect("fresh render");
    let full = fresh.layout_debug_lines();
    let geometry = |lines: &[LayoutLineDebug]| {
        lines
            .iter()
            .map(|line| (line.paragraph, line.text.clone(), line.top, line.start_x))
            .collect::<Vec<_>>()
    };
    assert_eq!(geometry(&incremental), geometry(&full));
    assert!(
        after_break(&full).top >= render(&fixture_document()).float_bottom - 0.01,
        "{full:#?}"
    );
}
