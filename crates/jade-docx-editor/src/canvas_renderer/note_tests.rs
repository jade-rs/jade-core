//! Footnote / endnote layout regressions (#294) run against generated
//! fixtures in `public/fixtures`, rendered on a recording painter.

use super::recording_host::{recording_renderer, RecordingHost};
use super::*;
use crate::word_document::WordDocument;
use jade_painter::recording::RecordingPainter;

fn load_fixture(name: &str) -> WordDocument {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../public/fixtures")
        .join(name);
    let bytes = std::fs::read(&path).unwrap_or_else(|error| panic!("read {name}: {error}"));
    futures::executor::block_on(WordDocument::load(&bytes, &Options::default()))
        .unwrap_or_else(|error| panic!("load {name}: {error}"))
}

fn render_fixture(name: &str) -> (WordDocument, CanvasRenderer<RecordingPainter>) {
    let (model, renderer, _) = render_fixture_recorded(name);
    (model, renderer)
}

fn render_fixture_recorded(
    name: &str,
) -> (
    WordDocument,
    CanvasRenderer<RecordingPainter>,
    RecordingPainter,
) {
    render_fixture_with_painter(name, RecordingPainter::new())
}

fn render_fixture_with_painter(
    name: &str,
    painter: RecordingPainter,
) -> (
    WordDocument,
    CanvasRenderer<RecordingPainter>,
    RecordingPainter,
) {
    let model = load_fixture(name);
    let mut renderer = CanvasRenderer::with_host(
        Box::new(RecordingHost {
            painter: painter.clone(),
        }),
        false,
    )
    .expect("paged recording renderer");
    let document = model.document.as_ref().expect("document").clone();
    renderer
        .render(&document, &Options::default())
        .unwrap_or_else(|error| panic!("render {name}: {error:?}"));
    (model, renderer, painter)
}

type Renderer = CanvasRenderer<RecordingPainter>;

#[test]
fn imported_note_markers_preserve_the_authored_separator_and_inline_text() {
    for (fixture, is_footnote, marker) in
        [("footnote.docx", true, "1"), ("endnote.docx", false, "i")]
    {
        let model = load_fixture(fixture);
        let document = model.document.as_ref().expect("document");
        let notes = if is_footnote {
            &document.footnotes
        } else {
            &document.endnotes
        };
        let original = notes["1"].body[0].as_paragraph().expect("note paragraph");
        for text in ["Body", " Body", "  Body", "\tBody", ""] {
            for combined in [false, true] {
                let mut paragraph = original.clone();
                paragraph.runs[1].text = text.into();
                if combined {
                    paragraph.runs[0].text = text.into();
                    paragraph.runs.remove(1);
                }
                Renderer::prepare_note_paragraph(&mut paragraph, marker, true, is_footnote);
                let rendered: String = paragraph.runs.iter().map(|run| run.text.as_str()).collect();
                assert_eq!(
                    rendered,
                    format!("{marker}{text}"),
                    "{fixture}, combined={combined}"
                );
                assert!(paragraph
                    .runs
                    .iter()
                    .all(|run| !run.has_footnote_ref && !run.has_endnote_ref));
            }
        }
    }
}

/// A host reads a note with `listFootnotes` / `listEndnotes` and configures a
/// text-keyed plugin with that text, which has neither the note's number nor
/// the separator after it. The marks go on the same characters on the page.
#[test]
fn decoration_plugins_mark_note_text_as_hosts_read_it() {
    use crate::plugins::{DecoratedRange, DecorationPlugin, DecorationStyle};
    use jade_painter::recording::Op;

    struct Asked;
    impl DecorationPlugin for Asked {
        fn name(&self) -> &str {
            "asked"
        }
        fn decorate(&self, _text: &str) -> Vec<DecoratedRange> {
            Vec::new()
        }
    }

    for fixture in ["footnote.docx", "endnote.docx"] {
        let (model, mut renderer, painter) = render_fixture_recorded(fixture);
        let document = model.document.as_ref().unwrap().clone();
        let notes = if fixture == "footnote.docx" {
            model.footnote_infos()
        } else {
            model.endnote_infos()
        };
        let text = notes[0].text.clone();
        assert!(
            text.ends_with("World") && !text.starts_with(' '),
            "{text:?}"
        );

        renderer.register_plugin(Box::new(Asked));
        // A paragraph replayed from the cache asks no plugin.
        renderer.clear_paragraph_render_cache();
        renderer.mark_full_repaint();
        renderer.render(&document, &Options::default()).unwrap();
        let asked = renderer.take_pending_decorations();
        assert!(
            asked.contains(&text),
            "{fixture}: {text:?} not in {asked:?}"
        );

        let mark = |start: usize, end: usize, color: &str| DecoratedRange {
            start,
            end,
            style: DecorationStyle::Highlight {
                color: color.into(),
            },
        };
        let world = text.len() - "World".len();
        renderer.apply_decoration_result(
            text.clone(),
            vec![
                mark(world, world + 1, "#ab12cd"),
                mark(world + 1, text.len(), "#12abcd"),
            ],
        );
        renderer.invalidate_render_cache_for_decoration_texts(std::slice::from_ref(&text));
        renderer.mark_full_repaint();
        painter.clear();
        renderer.render(&document, &Options::default()).unwrap();
        let ops = painter.ops();
        let rect = |color: &str| {
            let at = ops
                .iter()
                .rposition(|op| op == &Op::SetFillStyle(color.into()))
                .unwrap_or_else(|| panic!("{fixture}: {color} is drawn"));
            ops[at..]
                .iter()
                .find_map(|op| match op {
                    Op::FillRect(x, _, width, _) => Some((*x, *width)),
                    _ => None,
                })
                .unwrap()
        };
        let (first, rest) = (rect("#ab12cd"), rect("#12abcd"));
        assert!(
            (first.0 + first.1 - rest.0).abs() < 0.01,
            "{first:?} {rest:?}"
        );
        // The first mark is on the W, the widest letter of the word: not on
        // the number, the space after it or another letter.
        assert!(first.1 > rest.1 / 4.0 * 1.5, "{first:?} {rest:?}");
    }
}

/// Page of the first line registered for surface `index`.
fn surface_page(renderer: &Renderer, index: usize) -> Option<usize> {
    let line = renderer.selection.paragraphs().get(index)?.lines.first()?;
    Some(renderer.page_for_y(line.absolute_top))
}

/// A paragraph may start on one page and put its note mark on the next.
/// Compare the note with the actual mark, including all digits of the mark.
fn reference_mark_page(renderer: &Renderer, index: usize, id: &str) -> usize {
    let paragraph = &renderer.selection.paragraphs()[index];
    let mark = renderer.footnote_display_map[id].to_string();
    assert!(
        paragraph.text.as_str().ends_with(&mark),
        "{:?}",
        paragraph.text
    );
    let start = paragraph.text.end() - mark.len();
    let pages: Vec<_> = paragraph
        .lines
        .iter()
        .filter(|line| {
            line.fragments
                .iter()
                .any(|fragment| fragment.start < paragraph.text.end() && fragment.end > start)
        })
        .map(|line| renderer.page_for_y(line.absolute_top))
        .collect();
    let page = *pages.first().expect("reference mark is drawn");
    assert!(
        pages.iter().all(|other| *other == page),
        "split note mark {id}: {pages:?}"
    );
    page
}

/// Index of the first registered surface whose text starts with `prefix`.
fn surface_starting_with(renderer: &Renderer, prefix: &str) -> usize {
    renderer
        .selection
        .paragraphs()
        .iter()
        .position(|paragraph| paragraph.text.as_str().starts_with(prefix))
        .unwrap_or_else(|| panic!("no surface starts with {prefix:?}"))
}

fn display_numbers(map: &HashMap<String, usize>) -> Vec<(String, usize)> {
    let mut numbers: Vec<_> = map.iter().map(|(id, n)| (id.clone(), *n)).collect();
    numbers.sort_by(|(left_id, left), (right_id, right)| {
        left.cmp(right).then_with(|| left_id.cmp(right_id))
    });
    numbers
}

/// #294: notes are numbered by reference position — body paragraphs, table
/// cells row by row. Text-box references are retained but ignored by Word.
/// Note ids run backwards, so id order cannot pass for position order.
#[test]
fn body_and_table_references_number_without_text_box_notes() {
    let (model, renderer) = render_fixture("footnote-table-textbox-order.docx");
    let expected: Vec<(String, usize)> = [
        ("9", 1),
        ("8", 2),
        ("7", 3),
        ("6", 4),
        ("5", 5),
        ("3", 6),
        ("2", 7),
    ]
    .into_iter()
    .map(|(id, n)| (id.to_string(), n))
    .collect();
    assert_eq!(display_numbers(&renderer.footnote_display_map), expected);
    assert_eq!(
        display_numbers(&renderer.endnote_display_map),
        vec![("5".to_string(), 1), ("4".to_string(), 2)]
    );

    // Main-story marks render; the box keeps only its authored text.
    let texts: Vec<&str> = renderer
        .selection
        .paragraphs()
        .iter()
        .map(|paragraph| paragraph.text.as_str())
        .collect();
    for rendered in [
        "Intro1",
        "Cell A2",
        "Cell B3i",
        "Cell D4",
        "Host5 after box6",
        "Box text",
        "Tail7ii",
    ] {
        assert!(texts.contains(&rendered), "{rendered:?} not in {texts:?}");
    }

    // Every note body renders once, at the surface the model reserves for it,
    // led by the same number its reference shows.
    for (id, number) in &expected {
        let surface = model
            .footnote_paragraph_index(id)
            .unwrap_or_else(|| panic!("footnote {id} surface"));
        let text = &renderer.selection.paragraphs()[surface].text;
        assert!(
            text.as_str().starts_with(&format!("{number} ")),
            "footnote {id} at surface {surface}: {text:?}"
        );
        assert_eq!(
            texts
                .iter()
                .filter(|other| other.starts_with(&format!("{number} Note")))
                .count(),
            1,
            "footnote {id} rendered once"
        );
    }
    assert!(texts.contains(&"i Endnote for Cell B"), "{texts:?}");
    assert!(texts.contains(&"ii Endnote for Tail"), "{texts:?}");
    assert_surfaces_match_model("note order", &model, &renderer);
}

/// #294: with `w:numRestart="eachPage"` a table row continuing on a later
/// page numbers its references from that page's restart, and its notes are
/// registered there (so they are drawn at the bottom of that page) rather
/// than at the page where the table started. The next section restarts per
/// section (`eachSect`), whatever its first page.
#[test]
fn table_rows_number_notes_on_the_page_they_are_placed() {
    let (_model, renderer) = render_fixture("footnote-table-each-page.docx");
    // References in document order with the page their host lands on.
    let mut references: Vec<(String, usize)> = Vec::new();
    let page_of = |prefix: &str| {
        surface_page(&renderer, surface_starting_with(&renderer, prefix))
            .unwrap_or_else(|| panic!("{prefix:?} has no line"))
    };
    references.push(("1".into(), page_of("Before the table")));
    for row in 1..=60 {
        let id = (row + 1).to_string();
        let surface = surface_starting_with(&renderer, &format!("Row {row} "));
        references.push((id.clone(), reference_mark_page(&renderer, surface, &id)));
    }
    references.push(("70".into(), page_of("Last line of section one")));
    let first_page = references.first().unwrap().1;
    let last_page = references.last().unwrap().1;
    assert!(
        last_page > first_page,
        "the table must run over several pages ({first_page}..{last_page})"
    );

    let mut expected = HashMap::new();
    let mut previous_page = None;
    let mut ordinal = 0usize;
    for (id, page) in &references {
        if previous_page != Some(*page) {
            ordinal = 0;
            previous_page = Some(*page);
        }
        ordinal += 1;
        expected.insert(id.clone(), ordinal);
    }
    // Section two restarts per section even though it shares the page.
    expected.insert("71".into(), 1);
    expected.insert("72".into(), 2);
    let mut actual = renderer.footnote_display_map.clone();
    actual.retain(|id, _| expected.contains_key(id));
    assert_eq!(display_numbers(&actual), display_numbers(&expected));

    // The rendered marks agree with the numbering.
    for row in 1..=60 {
        let surface = surface_starting_with(&renderer, &format!("Row {row} "));
        let number = expected[&(row + 1).to_string()];
        let text = &renderer.selection.paragraphs()[surface].text;
        assert!(
            text.as_str().ends_with(&format!("space.{number}")),
            "row {row}: {text:?}"
        );
    }
}

/// A tentative row split can stop fitting once its notes reserve space.
/// Vary glyph advances to exercise those page-boundary placements.
#[test]
fn tentative_table_splits_keep_notes_on_the_reference_page() {
    for width in [4.0, 6.0, 8.0, 10.0] {
        let (model, renderer, _) = render_fixture_with_painter(
            "footnote-table-each-page.docx",
            RecordingPainter::with_width_per_char(width),
        );
        for row in 1..=60 {
            let reference = surface_starting_with(&renderer, &format!("Row {row} "));
            let note = model
                .footnote_paragraph_index(&(row + 1).to_string())
                .unwrap();
            let paragraph = &renderer.selection.paragraphs()[reference];
            let id = (row + 1).to_string();
            let mark = renderer.footnote_display_map[&id].to_string();
            assert!(
                paragraph.text.as_str().ends_with(&mark),
                "row {row}: {:?}",
                paragraph.text
            );
            let mark_start = paragraph.text.end() - mark.len();
            // A split paragraph can start on the previous page. Every fragment
            // of the actual reference mark must share its note's first page.
            let reference_pages = paragraph
                .lines
                .iter()
                .filter(|line| {
                    line.fragments.iter().any(|fragment| {
                        fragment.start < paragraph.text.end() && fragment.end > mark_start
                    })
                })
                .map(|line| renderer.page_for_y(line.absolute_top))
                .collect::<Vec<_>>();
            assert!(!reference_pages.is_empty(), "missing mark for row {row}");
            for page in reference_pages {
                assert_eq!(
                    surface_page(&renderer, note),
                    Some(page),
                    "row {row}, glyph advance {width}"
                );
            }
        }
    }
}

/// Page-local bottom of every line registered for `surface`.
fn surface_line_bottoms(renderer: &Renderer, surface: usize) -> Vec<(usize, f64)> {
    renderer.selection.paragraphs()[surface]
        .lines
        .iter()
        .map(|line| {
            (
                renderer.page_for_y(line.absolute_top),
                line.top + line.height,
            )
        })
        .collect()
}

/// #294: each page reserves its footnote area, so a note starts on the page
/// of its reference and every note line stays inside the body area.
#[test]
fn table_row_notes_stay_on_their_reference_page_inside_the_body() {
    let (model, renderer) = render_fixture("footnote-table-each-page.docx");
    let body_bottom = renderer.page_height - renderer.margin_bottom + 0.5;
    for row in 1..=60 {
        let id = (row + 1).to_string();
        let reference = reference_mark_page(
            &renderer,
            surface_starting_with(&renderer, &format!("Row {row} ")),
            &id,
        );
        let note = model.footnote_paragraph_index(&id).expect("note surface");
        let lines = surface_line_bottoms(&renderer, note);
        assert!(!lines.is_empty(), "note {id} renders");
        assert_eq!(
            lines[0].0, reference,
            "note {id} starts on its reference page"
        );
        for (page, bottom) in lines {
            assert!(
                bottom <= body_bottom,
                "note {id} line on page {page} ends at {bottom}"
            );
        }
    }
    // Rows never run into the area: on every page the last row ends above
    // the first note line drawn there.
    let mut note_tops: HashMap<usize, f64> = HashMap::new();
    for row in 1..=60 {
        let note = model
            .footnote_paragraph_index(&(row + 1).to_string())
            .expect("note surface");
        for line in &renderer.selection.paragraphs()[note].lines {
            let page = renderer.page_for_y(line.absolute_top);
            let top = note_tops.entry(page).or_insert(f64::MAX);
            *top = top.min(line.top);
        }
    }
    for row in 1..=60 {
        let surface = surface_starting_with(&renderer, &format!("Row {row} "));
        for (page, bottom) in surface_line_bottoms(&renderer, surface) {
            if let Some(top) = note_tops.get(&page) {
                assert!(
                    bottom <= *top + 0.5,
                    "row {row} overlaps the notes on page {page}"
                );
            }
        }
    }
}

/// #294: a footnote too long for the space left continues on the next
/// page's footnote area below the continuation separator (a rule across the
/// whole column), an unlisted continuation notice is ignored,
/// and every part registers once with its lines inside the body area.
#[test]
fn a_long_footnote_continues_on_the_next_page() {
    assert_long_footnote_continuation(jade_docx_layout::line_metrics::WordLayoutPlatform::Mac);
}

#[test]
fn windows_long_footnote_keeps_two_inch_separator_on_continuation_pages() {
    assert_long_footnote_continuation(jade_docx_layout::line_metrics::WordLayoutPlatform::Windows);
}

fn assert_long_footnote_continuation(platform: jade_docx_layout::line_metrics::WordLayoutPlatform) {
    use jade_docx_layout::line_metrics::{
        set_word_layout_platform, word_layout_platform, WordLayoutPlatform,
    };
    struct Restore(WordLayoutPlatform);
    impl Drop for Restore {
        fn drop(&mut self) {
            set_word_layout_platform(self.0);
        }
    }
    let _restore = Restore(word_layout_platform());
    set_word_layout_platform(platform);
    let (model, renderer, painter) = render_fixture_recorded("footnote-long-continuation.docx");
    let document = model.document.as_ref().expect("document");
    assert!(
        !document.footnotes.contains_key("1"),
        "unlisted notice is not loaded"
    );
    assert!(
        document.footnotes.contains_key("-1"),
        "listed separator is loaded"
    );
    assert!(
        document.footnotes.contains_key("0"),
        "listed continuation separator is loaded"
    );
    let exported = model.export_docx().expect("export unlisted notice");
    let reloaded = futures::executor::block_on(WordDocument::load(&exported, &Options::default()))
        .expect("reload unlisted notice");
    assert_eq!(
        reloaded.parts["word/footnotes.xml"].content, model.parts["word/footnotes.xml"].content,
        "all source stories survive export unchanged"
    );
    assert!(!reloaded
        .document
        .as_ref()
        .expect("document")
        .footnotes
        .contains_key("1"));
    let reference_surface = surface_starting_with(&renderer, "Reference to a long note");
    let reference_page = surface_page(&renderer, reference_surface).expect("reference line");
    let first = model
        .footnote_paragraph_index("2")
        .expect("long note surface");
    let body_bottom = renderer.page_height - renderer.margin_bottom + 0.5;

    let mut pages = Vec::new();
    for offset in 0..40 {
        let surface = first + offset;
        let paragraph = &renderer.selection.paragraphs()[surface];
        let expected = format!("Long note line {}.", offset + 1);
        assert!(
            paragraph.text.as_str().ends_with(&expected)
                && paragraph.text.as_str().matches(&expected).count() == 1,
            "surface {surface}: {:?}",
            paragraph.text
        );
        let lines = surface_line_bottoms(&renderer, surface);
        assert_eq!(lines.len(), 1, "surface {surface} lines: {lines:?}");
        let (page, bottom) = lines[0];
        assert!(
            bottom <= body_bottom,
            "line {} at {bottom} on page {page}",
            offset + 1
        );
        pages.push(page);
    }
    assert_eq!(
        pages[0], reference_page,
        "the note starts with its reference"
    );
    assert!(
        pages.iter().any(|page| *page > reference_page),
        "the note continues on a later page: {pages:?}"
    );
    assert!(pages.windows(2).all(|pair| pair[0] <= pair[1]), "{pages:?}");

    // The short note referenced after the long one shares a later page's
    // area with the continuation, after it.
    let short = model.footnote_paragraph_index("3").expect("short note");
    let short_lines = surface_line_bottoms(&renderer, short);
    assert!(!short_lines.is_empty(), "the short note is drawn");
    let short_reference = surface_page(
        &renderer,
        surface_starting_with(&renderer, "Page two reference"),
    )
    .unwrap();
    for (page, bottom) in short_lines {
        assert_eq!(
            page, short_reference,
            "every short-note line stays with its reference"
        );
        assert!(
            bottom <= body_bottom,
            "the short note stays inside the page"
        );
    }

    let ops = painter.ops();
    let column = renderer.page_width - renderer.margin_left - renderer.margin_right;
    let rules: Vec<f64> = ops
        .windows(2)
        .filter_map(|pair| match pair {
            [jade_painter::recording::Op::MoveTo(x0, y0), jade_painter::recording::Op::LineTo(x1, y1)]
                if (y0 - y1).abs() < 0.01 && (x0 - renderer.margin_left).abs() < 0.01 =>
            {
                Some(x1 - x0)
            }
            _ => None,
        })
        .collect();
    if platform == WordLayoutPlatform::Mac {
        assert!(
            rules.iter().any(|width| (width - column / 3.0).abs() < 0.5),
            "separator rule: {rules:?}"
        );
        assert!(
            rules.iter().any(|width| (width - column).abs() < 0.5),
            "continuation separator across the column: {rules:?}"
        );
    } else {
        // Original Word 16.0.19127.20936 PDF and EMFs use a two-inch
        // filled rule on each page, including the continued note's page.
        let rectangles: Vec<_> = ops
            .iter()
            .filter_map(|op| match op {
                jade_painter::recording::Op::Rect(x, _, width, height)
                    if (*x - renderer.margin_left).abs() < 0.01
                        && *height > 0.0
                        && *height < points_to_px(2.0) =>
                {
                    Some(*width)
                }
                _ => None,
            })
            .collect();
        assert!(
            rectangles.len() >= 2,
            "separator rectangles: {rectangles:?}"
        );
        assert!(
            rectangles
                .iter()
                .all(|width| (*width - points_to_px(144.0)).abs() < 0.01),
            "two-inch separator rectangles: {rectangles:?}"
        );
    }
    let drawn: String = ops
        .iter()
        .filter_map(|op| match op {
            jade_painter::recording::Op::FillText(text, _, _) => Some(text.as_str()),
            _ => None,
        })
        .collect();
    assert!(
        !drawn.contains("continued"),
        "unlisted continuation notice is not drawn"
    );
}

/// The rule above the notes is text of the page: dark on a light page, and
/// light in dark mode, where black on the page's dark background vanished.
#[test]
fn the_footnote_separator_takes_the_text_color() {
    use jade_docx_layout::line_metrics::{
        set_word_layout_platform, word_layout_platform, WordLayoutPlatform,
    };
    use jade_painter::recording::Op;
    // Word for Mac strokes the rule; Word for Windows fills it as text.
    let platform = word_layout_platform();
    set_word_layout_platform(WordLayoutPlatform::Mac);
    let model = load_fixture("footnote-long-continuation.docx");
    let rule_colors = |dark: bool| {
        let painter = RecordingPainter::new();
        let mut renderer = CanvasRenderer::with_host(
            Box::new(RecordingHost {
                painter: painter.clone(),
            }),
            false,
        )
        .expect("paged recording renderer");
        let mut options = Options::default();
        options.set_dark_mode(dark);
        renderer
            .render(model.document.as_ref().expect("document"), &options)
            .expect("render");
        let mut color = String::new();
        let mut from = None;
        let mut colors = Vec::new();
        for op in painter.ops() {
            match op {
                Op::SetStrokeStyle(style) => color = style,
                Op::MoveTo(x, y) => from = Some((x, y)),
                Op::LineTo(x, y)
                    if from.is_some_and(|(x0, y0): (f64, f64)| {
                        (y0 - y).abs() < 0.01
                            && (x0 - renderer.margin_left).abs() < 0.01
                            && x - x0 > 100.0
                    }) =>
                {
                    colors.push(color.clone());
                }
                _ => {}
            }
        }
        colors
    };
    let light = rule_colors(false);
    let dark = rule_colors(true);
    set_word_layout_platform(platform);
    assert!(
        !light.is_empty() && light.iter().all(|color| color == "#000000"),
        "{light:?}"
    );
    assert_eq!(dark.len(), light.len());
    assert!(
        dark.iter().all(|color| color == DARK_MODE_TEXT_COLOR),
        "{dark:?}"
    );
}

/// #294: whatever room a page has left when a reference line comes, the
/// reference and the start of its note share a page, the note stays inside
/// the body area, and body text ends above the footnote area. Sliding the
/// reference down the page walks it through every case: the note fits, the
/// note is split, and the reference line moves to the next page.
#[test]
fn a_reference_and_its_note_always_share_a_page() {
    let fixture = load_fixture("footnote-long-continuation.docx");
    let source = fixture.document.as_ref().expect("document");
    let elements = &source.body.as_ref().expect("body").elements;
    let filler = elements[0].clone();
    // "Page two reference" points at the one-line footnote 3.
    let reference = elements[39].clone();
    let trailing: Vec<BodyElement> = elements[31..35].to_vec();
    let mut outcomes = HashSet::new();
    for fillers in 40..60 {
        let mut document = (**source).clone();
        let body = document.body.as_mut().expect("body");
        body.elements = std::iter::repeat_n(filler.clone(), fillers)
            .chain(std::iter::once(reference.clone()))
            .chain(trailing.iter().cloned())
            .collect();
        let element_count = body.elements.len();
        assert_eq!(document.sections.len(), 1);
        document.sections[0].start = 0;
        document.sections[0].end = element_count;
        let model = WordDocument::from_document(document.clone());
        let mut renderer = CanvasRenderer::with_host(
            Box::new(RecordingHost {
                painter: RecordingPainter::new(),
            }),
            false,
        )
        .expect("paged recording renderer");
        renderer
            .render(&document, &Options::default())
            .expect("render");
        let body_bottom = renderer.page_height - renderer.margin_bottom + 0.5;
        let reference_surface = surface_starting_with(&renderer, "Page two reference");
        let reference_page = surface_page(&renderer, reference_surface).expect("reference line");
        let note = model.footnote_paragraph_index("3").expect("note surface");
        let lines = surface_line_bottoms(&renderer, note);
        assert_eq!(lines.len(), 1, "{fillers} fillers: {lines:?}");
        let (note_page, note_bottom) = lines[0];
        assert_eq!(note_page, reference_page, "{fillers} fillers");
        assert!(
            note_bottom <= body_bottom,
            "{fillers} fillers: note ends at {note_bottom}"
        );
        let note_top = renderer.selection.paragraphs()[note].lines[0].top;
        for (index, paragraph) in renderer.selection.paragraphs().iter().enumerate() {
            if index == note {
                continue;
            }
            for line in &paragraph.lines {
                if renderer.page_for_y(line.absolute_top) == note_page {
                    assert!(
                        line.top + line.height <= note_top + 0.5,
                        "{fillers} fillers: surface {index} runs into the notes"
                    );
                }
            }
        }
        let filler_pages: HashSet<_> = (0..fillers)
            .filter_map(|index| surface_page(&renderer, index))
            .collect();
        outcomes.insert(if filler_pages.contains(&reference_page) {
            "same page as the fillers"
        } else {
            "moved to the next page"
        });
    }
    assert_eq!(
        outcomes.len(),
        2,
        "both outcomes are exercised: {outcomes:?}"
    );
}

/// Every model surface is registered by the renderer at the same index with
/// the same text (reference marks and note numbers aside).
fn assert_surfaces_match_model(label: &str, model: &WordDocument, renderer: &Renderer) {
    let strip = |text: &str| -> String {
        text.chars()
            .filter(|ch| !ch.is_ascii_digit() && *ch != '\t')
            .collect()
    };
    let registered = renderer.selection.paragraphs();
    for index in 0..model.paragraph_count() {
        let Some(paragraph) = model.paragraph(index) else {
            continue;
        };
        // Notes without a main-story reference keep editable model surfaces
        // but do not have a painted Word story.
        if model.document.as_ref().is_some_and(|document| {
            document.footnotes.keys().any(|id| {
                model.footnote_paragraph_index(id) == Some(index)
                    && model.footnote_reference_mark(id).is_none()
            })
        }) {
            continue;
        }
        let text: String = paragraph.runs.iter().map(|run| run.text.as_str()).collect();
        if text.trim().is_empty() {
            continue;
        }
        let rendered = registered
            .get(index)
            .map(|paragraph| paragraph.text.as_str())
            .unwrap_or_default();
        assert!(
            strip(rendered).contains(&strip(&text)),
            "{label}: surface {index} is {rendered:?}, the model has {text:?}"
        );
    }
}

/// Re-ids the footnote references of a cloned table so each copy points at
/// its own notes.
fn retarget_table_notes(table: &mut jade_docx_reader::document::Table, offset: usize) {
    for row in &mut table.rows {
        for cell in &mut row.cells {
            for block in &mut cell.blocks {
                if let BodyElement::Paragraph(paragraph) = block {
                    for run in &mut paragraph.runs {
                        for id in &mut run.footnote_reference_ids {
                            *id = (id.parse::<usize>().unwrap() + offset).to_string();
                        }
                    }
                }
            }
        }
    }
}

/// #294: drawing a page's footnotes must not move the body's surface
/// counter. Once rows register their notes on later pages, a page break deep
/// in a table used to bump the counter by the notes drawn on earlier pages,
/// and every following surface registered at the wrong index.
#[test]
fn page_footnotes_leave_body_surface_indices_alone() {
    let fixture = load_fixture("footnote-table-each-page.docx");
    let mut document = (**fixture.document.as_ref().expect("document")).clone();
    let body = document.body.as_mut().expect("body");
    let BodyElement::Table(table) = body.elements[1].clone() else {
        panic!("table");
    };
    // Three more copies of the 60-row table, each with its own notes, so the
    // notes are drawn over several page breaks inside tables.
    for copy in 1..=3 {
        let mut clone = (*table).clone();
        retarget_table_notes(&mut clone, copy * 1000);
        body.elements
            .insert(1 + copy, BodyElement::Table(Box::new(clone)));
        for row in 1..=60 {
            let id = row + 1;
            let note = document.footnotes[&id.to_string()].clone();
            document
                .footnotes
                .insert((id + copy * 1000).to_string(), note);
        }
    }
    // Sections address body elements: shift the ranges past the copies.
    for section in &mut document.sections {
        if section.start > 1 {
            section.start += 3;
        }
        if section.end > 1 {
            section.end += 3;
        }
    }
    let model = WordDocument::from_document(document.clone());
    let mut renderer = CanvasRenderer::with_host(
        Box::new(RecordingHost {
            painter: RecordingPainter::new(),
        }),
        false,
    )
    .expect("paged recording renderer");
    renderer
        .render(&document, &Options::default())
        .expect("render");
    assert!(renderer.current_page_number > 3, "several pages");
    assert_surfaces_match_model("tables", &model, &renderer);

    // The note-order fixture surfaces too, with body text following the
    // text box over a page break: its note is reserved after the body.
    let fixture = load_fixture("footnote-table-textbox-order.docx");
    let mut document = (**fixture.document.as_ref().expect("document")).clone();
    let body = document.body.as_mut().expect("body");
    let filler = body.elements[0].clone();
    let at = body.elements.len() - 1;
    for _ in 0..90 {
        body.elements.insert(at, filler.clone());
    }
    let count = body.elements.len();
    document.sections[0].end = count;
    let model = WordDocument::from_document(document.clone());
    let mut renderer = CanvasRenderer::with_host(
        Box::new(RecordingHost {
            painter: RecordingPainter::new(),
        }),
        false,
    )
    .expect("paged recording renderer");
    renderer
        .render(&document, &Options::default())
        .expect("render");
    assert!(renderer.current_page_number > 1, "several pages");
    assert_surfaces_match_model("text box", &model, &renderer);
}

/// The continuation notice is page furniture laid out under a placeholder
/// surface index; no per-index cache may grow to that index (a render-cache
/// entry there would allocate `usize::MAX / 2` slots and abort the render).
#[test]
fn continuation_notice_leaves_per_surface_caches_alone() {
    // The editor renders without formatting marks, which makes plain
    // paragraphs eligible for the paragraph render cache.
    let mut model = load_fixture("footnote-long-continuation.docx");
    // Activate the source notice through the package settings. This must
    // still exercise the furniture cache guard after filtering unlisted notes.
    let settings = &mut model
        .parts
        .get_mut("word/settings.xml")
        .expect("settings")
        .content;
    assert!(settings.contains("</w:footnotePr>"));
    *settings = settings
        .replace(
            "</w:footnotePr>",
            r#"<w:footnote w:id="1"/></w:footnotePr>"#,
        )
        .into();
    let bytes = model.export_docx().expect("export selected notice");
    let model = futures::executor::block_on(WordDocument::load(&bytes, &Options::default()))
        .expect("reload selected notice");
    assert_eq!(
        model.document.as_ref().expect("document").footnotes["1"]
            .note_type
            .as_deref(),
        Some("continuationNotice")
    );
    let painter = RecordingPainter::new();
    let mut renderer = CanvasRenderer::with_host(
        Box::new(RecordingHost {
            painter: painter.clone(),
        }),
        false,
    )
    .expect("paged recording renderer");
    let options = Options {
        show_formatting_marks: false,
        ..Options::default()
    };
    renderer
        .render(model.document.as_ref().expect("document"), &options)
        .expect("render");
    let drawn: String = painter
        .ops()
        .iter()
        .filter_map(|op| match op {
            jade_painter::recording::Op::FillText(text, _, _) => Some(text.as_str()),
            _ => None,
        })
        .collect();
    assert!(drawn.contains("continued"), "the notice was laid out");
    let surfaces = model.paragraph_count();
    let render_cache = renderer.paragraph_render_cache.borrow();
    assert!(
        render_cache.entries.len() <= surfaces,
        "render cache spans {} slots for {surfaces} surfaces",
        render_cache.entries.len()
    );
    assert!(renderer.selection.paragraphs().len() <= surfaces);
}

/// #294: with a footer taller than the bottom margin the body (and with it
/// the footnote area) ends above the footer. Table rows must stop at the same
/// footer-aware edge the area is reserved against, or the rows after the
/// referencing ones run into the notes.
#[test]
fn table_rows_stay_above_the_footnote_area_under_a_tall_footer() {
    let fixture = load_fixture("footnote-table-each-page.docx");
    let mut document = (**fixture.document.as_ref().expect("document")).clone();
    // Only the first three rows reference notes; the rest fill the page.
    if let BodyElement::Table(table) = &mut document.body.as_mut().expect("body").elements[1] {
        for row in table.rows.iter_mut().skip(3) {
            for cell in &mut row.cells {
                for block in &mut cell.blocks {
                    if let BodyElement::Paragraph(paragraph) = block {
                        for run in &mut paragraph.runs {
                            run.footnote_reference_ids.clear();
                        }
                    }
                }
            }
        }
    } else {
        panic!("table");
    }
    let model = WordDocument::from_document(document.clone());
    let mut renderer = CanvasRenderer::with_host(
        Box::new(RecordingHost {
            painter: RecordingPainter::new(),
        }),
        false,
    )
    .expect("paged recording renderer");
    let footer: Vec<HeaderLine> = (0..8)
        .map(|index| HeaderLine {
            left: Some(format!("footer {index}")),
            ..HeaderLine::default()
        })
        .collect();
    renderer
        .render_with_numbering(
            &document,
            &Options::default(),
            None,
            None,
            Some(&footer),
            None,
        )
        .expect("render");
    assert!(
        renderer.unreserved_body_bottom() < renderer.page_height - renderer.margin_bottom - 1.0,
        "the footer must reach above the bottom margin"
    );
    let footer_top = renderer.unreserved_body_bottom() + 0.5;
    let notes: Vec<usize> = ["1", "2", "3", "4"]
        .iter()
        .map(|id| model.footnote_paragraph_index(id).expect("note surface"))
        .collect();
    let mut note_tops: HashMap<usize, f64> = HashMap::new();
    for note in &notes {
        for line in &renderer.selection.paragraphs()[*note].lines {
            assert!(
                line.top + line.height <= footer_top,
                "a note runs into the footer"
            );
            let top = note_tops
                .entry(renderer.page_for_y(line.absolute_top))
                .or_insert(f64::MAX);
            *top = top.min(line.top);
        }
    }
    let mut checked = 0;
    for row in 1..=60 {
        let surface = surface_starting_with(&renderer, &format!("Row {row} "));
        for (page, bottom) in surface_line_bottoms(&renderer, surface) {
            if let Some(top) = note_tops.get(&page) {
                checked += 1;
                assert!(
                    bottom <= *top + 0.5,
                    "row {row} ends at {bottom}, notes start at {top} on page {page}"
                );
            }
        }
    }
    assert!(checked > 3, "rows share the notes' page");
}

fn plain_run(text: &str) -> Run {
    Run {
        text: text.to_string(),
        properties: None,
        image: None,
        text_box: None,
        math: None,
        field: None,
        hyperlink: None,
        node_id: None,
        text_node_id: None,
        text_controls: None,
        revision_node_id: None,
        comment_reference_ids: Vec::new(),
        footnote_reference_ids: Vec::new(),
        endnote_reference_ids: Vec::new(),
        note_separator: None,
        has_footnote_ref: false,
        has_endnote_ref: false,
        revision: None,
    }
}

/// A table-cell text box cannot affect the main-story note sequence. Its
/// authored reference and editable surface remain in the model.
#[test]
fn cell_text_box_references_do_not_number_main_story_notes() {
    use jade_docx_reader::document::{Note, Table, TableCell, TableRow};
    let reference = |text: &str, id: &str| {
        let mut run = plain_run(text);
        run.footnote_reference_ids.push(id.to_string());
        run
    };
    let paragraph = |runs: Vec<Run>| Paragraph {
        runs,
        properties: None,
        node_id: None,
        comment_ranges: Vec::new(),
        comment_markers: Vec::new(),
    };
    let mut anchor = plain_run("");
    let mut boxed_reference = reference("in box", "box");
    boxed_reference.footnote_reference_ids.push("a".into());
    boxed_reference
        .endnote_reference_ids
        .push("boxed-endnote".into());
    anchor.text_box = Some(RunTextBox {
        blocks: vec![BodyElement::from_paragraph(paragraph(vec![
            boxed_reference,
        ]))],
        ..Default::default()
    });
    let cell = |blocks: Vec<BodyElement>| TableCell {
        blocks,
        ..Default::default()
    };
    let table = Table {
        rows: vec![TableRow {
            cells: vec![
                cell(vec![BodyElement::from_paragraph(paragraph(vec![
                    reference("Cell A", "a"),
                    anchor,
                ]))]),
                cell(vec![BodyElement::from_paragraph(paragraph(vec![
                    reference("Cell B", "b"),
                ]))]),
            ],
            ..Default::default()
        }],
        ..Default::default()
    };
    let mut document = Document {
        body: Some(jade_docx_reader::document::Body {
            elements: vec![BodyElement::Table(Box::new(table))],
        }),
        ..Default::default()
    };
    for id in ["a", "box", "b"] {
        document.footnotes.insert(
            id.to_string(),
            Note {
                id: id.to_string(),
                body: vec![BodyElement::from_paragraph(paragraph(vec![plain_run(
                    &format!("note {id}"),
                )]))],
                ..Default::default()
            },
        );
    }
    document.endnotes.insert(
        "boxed-endnote".into(),
        Note {
            id: "boxed-endnote".into(),
            body: vec![BodyElement::from_paragraph(paragraph(vec![plain_run(
                "boxed endnote body",
            )]))],
            ..Default::default()
        },
    );
    let model = WordDocument::from_document(document.clone());
    let mut renderer = CanvasRenderer::with_host(
        Box::new(RecordingHost {
            painter: RecordingPainter::new(),
        }),
        false,
    )
    .expect("paged recording renderer");
    renderer
        .render(&document, &Options::default())
        .expect("render");
    for (id, number) in [("a", 1), ("b", 2)] {
        assert_eq!(renderer.footnote_display_map.get(id), Some(&number), "{id}");
        assert_eq!(
            model.footnote_reference_mark(id),
            Some(number.to_string()),
            "model mark for {id}"
        );
    }
    assert!(!renderer.footnote_display_map.contains_key("box"));
    assert_eq!(model.footnote_reference_mark("box"), None);
    assert!(model.footnote_paragraph_index("box").is_some());
    assert!(renderer.endnote_display_map.is_empty());
    let boxed_surface = (0..model.paragraph_count())
        .find(|&i| {
            model.paragraph(i).is_some_and(|p| {
                p.runs.iter().map(|r| r.text.as_str()).collect::<String>() == "in box"
            })
        })
        .unwrap();
    assert!(
        model.reference_marker_spans(boxed_surface).is_empty(),
        "a repeated body ID must not paint a marker in the box"
    );
}

/// #294: the area a continued footnote takes on the next page is measured
/// against that page. Here the reference ends a section with a small top
/// margin and the next section's pages have a much shorter body; the
/// continuation must use its actual section geometry. Keep the measured Mac
/// behavior, and check Windows' outgoing note pages before the new section.
#[test]
fn carried_footnote_area_is_measured_on_the_page_it_continues_on() {
    check_carried_footnote_section(jade_docx_layout::line_metrics::WordLayoutPlatform::Mac);
}

#[test]
fn windows_section_starts_after_the_outgoing_sections_footnote_pages() {
    check_carried_footnote_section(jade_docx_layout::line_metrics::WordLayoutPlatform::Windows);
}

fn check_carried_footnote_section(platform: jade_docx_layout::line_metrics::WordLayoutPlatform) {
    use jade_docx_layout::line_metrics::{
        set_word_layout_platform, word_layout_platform, WordLayoutPlatform,
    };
    struct Restore(WordLayoutPlatform);
    impl Drop for Restore {
        fn drop(&mut self) {
            set_word_layout_platform(self.0);
        }
    }
    let _restore = Restore(word_layout_platform());
    set_word_layout_platform(platform);
    use jade_docx_reader::document::{PageSettings, SectionRange};
    let fixture = load_fixture("footnote-long-continuation.docx");
    let mut document = (**fixture.document.as_ref().expect("document")).clone();
    let note = document.footnotes.get_mut("2").expect("long note");
    let lines = note.body.clone();
    for _ in 0..3 {
        note.body.extend(lines.iter().skip(1).cloned());
    }
    let base = document.default_section.clone().unwrap_or_default();
    let settings = base.page_settings.clone().unwrap_or_default();
    let element_count = document.body.as_ref().expect("body").elements.len();
    document.sections = vec![
        SectionRange {
            start: 0,
            end: 31,
            properties: Some(base.clone()),
        },
        SectionRange {
            start: 31,
            end: element_count,
            properties: Some(SectionProperties {
                section_type: Some("nextPage".into()),
                page_settings: Some(PageSettings {
                    margin_top: Some(300.0),
                    ..settings
                }),
                ..base
            }),
        },
    ];
    let model = WordDocument::from_document(document.clone());
    let mut renderer = CanvasRenderer::with_host(
        Box::new(RecordingHost {
            painter: RecordingPainter::new(),
        }),
        false,
    )
    .expect("paged recording renderer");
    renderer
        .render(&document, &Options::default())
        .expect("render");
    let first = model.footnote_paragraph_index("2").expect("note surface");
    let count = document.footnotes["2"].body.len();
    let mut pages = HashSet::new();
    for surface in first..first + count {
        for line in &renderer.selection.paragraphs()[surface].lines {
            pages.insert(renderer.page_for_y(line.absolute_top));
        }
    }
    assert!(
        pages.len() > 2,
        "the note runs over several pages: {pages:?}"
    );
    let reference = surface_starting_with(&renderer, "Reference to a long note");
    let following = surface_starting_with(&renderer, "Following paragraph 1.");
    if platform == WordLayoutPlatform::Mac {
        // Measured independently on unchanged ac9fbd1e with this explicit Mac
        // harness. The former default-Windows test had no Mac expectation.
        assert_eq!(surface_page(&renderer, reference), Some(0));
        assert_eq!(surface_page(&renderer, following), Some(5));
    } else {
        // Windows Word 16.0.19127.20936, capture 20261114T121138495Z-3fe33843:
        // both original PDF and EMF place all outgoing notes before the
        // incoming section. Its 300pt top margin must not shorten their pages.
        let following_page = surface_page(&renderer, following).expect("following body page");
        assert_eq!(following_page, pages.iter().max().unwrap() + 1);
        assert!(following_page > surface_page(&renderer, reference).unwrap() + 1);
    }
}

/// A body paragraph cloned from the fixture's "Page two reference"
/// paragraph, with its text replaced and its reference pointed at `id`.
fn reference_paragraph(source: &BodyElement, text: &str, id: &str) -> BodyElement {
    let mut element = source.clone();
    if let BodyElement::Paragraph(paragraph) = &mut element {
        paragraph.runs[0].text = text.to_string();
        for run in &mut paragraph.runs {
            if !run.footnote_reference_ids.is_empty() {
                run.footnote_reference_ids = vec![id.to_string()];
            }
        }
    }
    element
}

/// #294: under `w:numRestart="eachPage"` a reference takes the number of the
/// page its line lands on. A paragraph that starts on one page and carries
/// its reference over to the next (by wrapping, or because the reference
/// line moved with its note) used to keep the first page's number.
#[test]
fn each_page_numbers_follow_the_reference_line_across_pages() {
    use jade_docx_reader::document::NoteNumbering;
    let fixture = load_fixture("footnote-long-continuation.docx");
    let source = fixture.document.as_ref().expect("document");
    let elements = &source.body.as_ref().expect("body").elements;
    let filler = elements[0].clone();
    let host = elements[39].clone();
    let short_note = source.footnotes["3"].clone();
    let long_text = (0..60)
        .map(|index| format!("word{index}"))
        .collect::<Vec<_>>()
        .join(" ");
    let mut outcomes = HashSet::new();
    for fillers in 30..58 {
        let mut document = (**source).clone();
        let each_page = Some(NoteNumbering {
            number_restart: Some("eachpage".into()),
            ..Default::default()
        });
        document.footnote_properties = each_page.clone();
        for id in ["10", "11"] {
            let mut note = short_note.clone();
            note.id = id.to_string();
            document.footnotes.insert(id.to_string(), note);
        }
        let body = document.body.as_mut().expect("body");
        body.elements = std::iter::once(reference_paragraph(&host, "Early reference", "10"))
            .chain(std::iter::repeat_n(filler.clone(), fillers))
            .chain(std::iter::once(reference_paragraph(
                &host, &long_text, "11",
            )))
            .chain(elements[31..35].iter().cloned())
            .collect();
        let count = body.elements.len();
        document.sections[0].start = 0;
        document.sections[0].end = count;
        if let Some(properties) = document.sections[0].properties.as_mut() {
            properties.footnote_properties = each_page.clone();
        }
        if let Some(section) = document.default_section.as_mut() {
            section.footnote_properties = each_page;
        }
        let mut renderer = recording_renderer();
        renderer
            .render(&document, &Options::default())
            .expect("render");

        let early = surface_starting_with(&renderer, "Early reference");
        let early_page = surface_page(&renderer, early).expect("early line");
        let long = surface_starting_with(&renderer, "word0 ");
        let paragraph = &renderer.selection.paragraphs()[long];
        let first_page = renderer.page_for_y(paragraph.lines[0].absolute_top);
        let last_page = renderer.page_for_y(paragraph.lines.last().expect("lines").absolute_top);
        let expected = if last_page == early_page { 2 } else { 1 };
        assert_eq!(
            renderer.footnote_display_map.get("11"),
            Some(&expected),
            "{fillers} fillers: reference line on page {last_page}, early reference on {early_page}"
        );
        assert!(
            paragraph
                .text
                .as_str()
                .ends_with(&format!("word59{expected}")),
            "{fillers} fillers: {:?}",
            &paragraph.text.as_str()[paragraph.text.as_str().len().saturating_sub(12)..]
        );
        // The paragraph's text is laid out exactly once across its pages.
        let laid_out: String = renderer
            .layout_debug_lines_for_paragraphs(&[long])
            .iter()
            .map(|line| line.text.as_str())
            .collect::<String>()
            .split_whitespace()
            .collect();
        let registered: String = paragraph.text.as_str().split_whitespace().collect();
        assert_eq!(laid_out, registered, "{fillers} fillers");
        outcomes.insert((first_page != last_page, last_page != early_page));
    }
    assert!(
        outcomes.contains(&(true, true)),
        "a paragraph carrying its reference onto the next page is exercised: {outcomes:?}"
    );
}

/// #294: a footnote continued on a page of a different width resumes at the
/// text it did not place, re-wrapped for the new width — nothing dropped,
/// nothing repeated (it used to skip the number of lines placed before).
#[test]
fn a_continued_footnote_rewraps_for_a_wider_page() {
    use jade_docx_reader::document::{PageSettings, SectionRange};
    let fixture = load_fixture("footnote-long-continuation.docx");
    let mut document = (**fixture.document.as_ref().expect("document")).clone();
    let words = (0..500)
        .map(|index| format!("w{index}"))
        .collect::<Vec<_>>()
        .join(" ");
    let note = document.footnotes.get_mut("2").expect("long note");
    note.body.truncate(1);
    if let BodyElement::Paragraph(paragraph) = &mut note.body[0] {
        if let Some(run) = paragraph
            .runs
            .iter_mut()
            .rev()
            .find(|run| !run.text.is_empty())
        {
            run.text = words.clone();
        }
    }
    let base = document.default_section.clone().unwrap_or_default();
    let settings = base.page_settings.clone().unwrap_or_default();
    let element_count = document.body.as_ref().expect("body").elements.len();
    document.sections = vec![
        SectionRange {
            start: 0,
            end: 31,
            properties: Some(base.clone()),
        },
        SectionRange {
            start: 31,
            end: element_count,
            properties: Some(SectionProperties {
                section_type: Some("nextPage".into()),
                page_settings: Some(PageSettings {
                    margin_left: Some(20.0),
                    margin_right: Some(20.0),
                    ..settings
                }),
                ..base
            }),
        },
    ];
    let model = WordDocument::from_document(document.clone());
    let mut renderer = recording_renderer();
    renderer
        .render(&document, &Options::default())
        .expect("render");
    let surface = model.footnote_paragraph_index("2").expect("note surface");
    let lines = renderer.layout_debug_lines_for_paragraphs(&[surface]);
    let pages: HashSet<_> = lines.iter().map(|line| line.page).collect();
    assert!(pages.len() > 1, "the note continues: {pages:?}");
    // Lines may break inside a word on the measuring host; compare the text
    // without whitespace, after the note number.
    let laid_out: String = lines
        .iter()
        .flat_map(|line| line.text.chars())
        .filter(|ch| !ch.is_whitespace())
        .collect();
    let expected: String = words.chars().filter(|ch| !ch.is_whitespace()).collect();
    assert_eq!(
        laid_out.trim_start_matches(|ch: char| ch.is_ascii_digit()),
        expected,
        "every character laid out once, in order"
    );
}

/// #294 performance guard: reserving each page's footnote area measures every
/// note once per render pass (plus once per page for the area actually
/// drawn), not every pending note again for each reference line or row.
#[test]
fn footnote_area_measures_each_note_once_per_render() {
    for name in [
        "footnote-table-each-page.docx",
        "footnote-long-continuation.docx",
    ] {
        let (model, renderer) = render_fixture(name);
        let notes = model
            .document
            .as_ref()
            .expect("document")
            .footnotes
            .values()
            .filter(|note| note.note_type.is_none())
            .count();
        let pages = renderer.current_page_number;
        eprintln!(
            "{name}: {} note layouts while measuring, {notes} notes, {pages} pages",
            renderer.note_measure_layouts
        );
        assert!(
            renderer.note_measure_layouts <= 2 * notes + pages,
            "{name}: {} note layouts while measuring, for {notes} notes on {pages} pages",
            renderer.note_measure_layouts
        );
    }
}

#[test]
fn original_word_text_box_reference_does_not_number_or_reserve_a_note() {
    let (model, renderer, _) = render_fixture_recorded("footnote-table-textbox-order.docx");
    assert_eq!(
        renderer.footnote_order.len(),
        7,
        "the original Word PDF contains seven footnotes"
    );
    assert!(
        !renderer.footnote_display_map.contains_key("4"),
        "Word ignores the text-box-only reference"
    );
    assert_eq!(renderer.footnote_display_map.get("2"), Some(&7));
    let texts: Vec<_> = renderer
        .selection
        .paragraphs()
        .iter()
        .map(|p| p.text.as_str())
        .collect();
    assert!(texts.contains(&"Box text"));
    assert!(texts.contains(&"Tail7ii"));
    assert!(!texts.iter().any(|t| t.contains("Note for Box text")));
    assert!(
        model.document.as_ref().unwrap().footnotes.contains_key("4"),
        "the authored note remains editable/exportable"
    );
    assert!(
        model.footnote_paragraph_index("4").is_some(),
        "model surface indices remain available"
    );
}

#[test]
fn model_word_text_box_reference_has_no_display_offset() {
    let model = load_fixture("footnote-table-textbox-order.docx");
    assert_eq!(model.footnote_reference_mark("4"), None);
    assert_eq!(model.footnote_reference_mark("2").as_deref(), Some("7"));
    let box_surface = (0..model.paragraph_count())
        .find(|&i| {
            model.paragraph(i).is_some_and(|p| {
                p.runs.iter().map(|r| r.text.as_str()).collect::<String>() == "Box text"
            })
        })
        .unwrap();
    assert!(model.reference_marker_spans(box_surface).is_empty());
    assert_eq!(
        model.rendered_to_model_text_position(TextPosition::new(box_surface, 8)),
        TextPosition::new(box_surface, 8)
    );
}

/// Page rerenders may seek to a page top past earlier notes: the snapshot
/// carries the note order lengths, counters and numbering scopes, and the
/// render cuts the previous pass's note maps back to them. Whether a page
/// seeks or not (a page continuing a footnote, or with notes still to draw,
/// records no snapshot), every page of the note fixtures must paint, and
/// number its notes, like a walk from the document start.
#[test]
fn page_rerenders_past_notes_paint_like_a_walk_from_the_start() {
    use jade_painter::recording::Op;
    let painted = |painter: &RecordingPainter| {
        painter
            .ops()
            .into_iter()
            .filter(|op| {
                matches!(
                    op,
                    Op::FillText(..)
                        | Op::FillShapedText(..)
                        | Op::FillRect(..)
                        | Op::MoveTo(..)
                        | Op::LineTo(..)
                )
            })
            .collect::<Vec<_>>()
    };
    for name in [
        "footnote-long-continuation.docx",
        "footnote-table-each-page.docx",
        "footnote-table-textbox-order.docx",
        "footnote.docx",
        "endnote.docx",
    ] {
        let (model, mut renderer, painter) = render_fixture_recorded(name);
        let document = model.document.as_ref().expect("document").clone();
        let pages = renderer.current_page_number;
        let mut seeks = 0;
        for page in (2..=pages).rev() {
            painter.clear();
            renderer.set_visible_page_range(Some(page..=page));
            renderer.skip_change_detection_once();
            if renderer.try_prepare_rerender_for_page(page - 1) {
                seeks += 1;
            }
            renderer.render(&document, &Options::default()).unwrap();
            let reference_painter = RecordingPainter::new();
            let mut reference = CanvasRenderer::with_host(
                Box::new(RecordingHost {
                    painter: reference_painter.clone(),
                }),
                false,
            )
            .expect("paged recording renderer");
            reference.set_visible_page_range(Some(page..=page));
            reference.render(&document, &Options::default()).unwrap();
            assert!(
                painted(&painter) == painted(&reference_painter),
                "{name}: page {page} paints like a walk from the start"
            );
            assert_eq!(
                display_numbers(&renderer.footnote_display_map),
                display_numbers(&reference.footnote_display_map),
                "{name}: page {page} footnote numbers"
            );
            assert_eq!(
                display_numbers(&renderer.endnote_display_map),
                display_numbers(&reference.endnote_display_map),
                "{name}: page {page} endnote numbers"
            );
        }
        eprintln!("{name}: {seeks} of {} page rerenders seeked", pages - 1);
    }
}

fn plain_paragraph(text: &str, endnote: Option<&str>) -> Paragraph {
    Paragraph {
        runs: vec![Run {
            text: text.to_string(),
            properties: None,
            image: None,
            text_box: None,
            math: None,
            field: None,
            hyperlink: None,
            node_id: None,
            text_node_id: None,
            text_controls: None,
            revision_node_id: None,
            comment_reference_ids: Vec::new(),
            footnote_reference_ids: Vec::new(),
            endnote_reference_ids: endnote.map(str::to_string).into_iter().collect(),
            note_separator: None,
            has_footnote_ref: false,
            has_endnote_ref: false,
            revision: None,
        }],
        properties: None,
        node_id: None,
        comment_ranges: Vec::new(),
        comment_markers: Vec::new(),
    }
}

/// Three one-paragraph sections, each referencing one endnote; `suppressed`
/// lists the sections that set `w:noEndnote`.
fn three_section_endnote_document(
    position: jade_docx_reader::document::EndnotePosition,
    break_type: &str,
    suppressed: &[usize],
) -> Document {
    use jade_docx_reader::document::{Note, SectionRange};
    let mut document = Document {
        body: Some(Body {
            elements: (1..=3)
                .map(|index| {
                    BodyElement::from_paragraph(plain_paragraph(
                        &format!("Section {index} body"),
                        Some(&index.to_string()),
                    ))
                })
                .collect(),
        }),
        endnote_position: Some(position),
        ..Document::default()
    };
    for index in 1..=3 {
        let id = index.to_string();
        document.endnotes.insert(
            id.clone(),
            Note {
                id: id.clone(),
                body: vec![BodyElement::from_paragraph(plain_paragraph(
                    &format!("Note {id}"),
                    None,
                ))],
                ..Default::default()
            },
        );
        document.sections.push(SectionRange {
            start: index - 1,
            end: index,
            properties: Some(SectionProperties {
                section_type: (index > 1).then(|| break_type.to_string()),
                no_endnote: suppressed.contains(&(index - 1)),
                ..Default::default()
            }),
        });
    }
    document
}

fn render_endnote_document(
    document: &Document,
    pageless: bool,
) -> (CanvasRenderer<RecordingPainter>, RecordingPainter) {
    let painter = RecordingPainter::new();
    let mut renderer = CanvasRenderer::with_host(
        Box::new(RecordingHost {
            painter: painter.clone(),
        }),
        pageless,
    )
    .expect("recording renderer");
    let mut options = Options {
        render_endnotes: true,
        render_footnotes: false,
        ..Default::default()
    };
    options.set_pageless(pageless);
    renderer.render(document, &options).expect("render");
    (renderer, painter)
}

/// `w:noEndnote`, Word's "Suppress endnotes" (`PageSetup.SuppressEndnotes`):
/// with endnotes at section end, a suppressed section prints none of its
/// own. They print at the end of the next section that prints endnotes,
/// ahead of that section's own notes. This is Word's behaviour; the ECMA-376
/// text for the element says something different.
#[test]
fn suppressed_section_endnotes_print_after_the_next_section() {
    use jade_docx_reader::document::EndnotePosition;
    for (break_type, pageless) in [
        ("nextPage", false),
        ("continuous", false),
        ("continuous", true),
    ] {
        let context = format!("{break_type}, pageless={pageless}");
        let document =
            three_section_endnote_document(EndnotePosition::SectionEnd, break_type, &[1]);
        let (mut renderer, _) = render_endnote_document(&document, pageless);
        let snapshot = renderer.capture_full_layout_debug().expect("full capture");
        assert!(snapshot.complete, "{context}");
        let body = |text: &str| {
            snapshot
                .body_lines
                .iter()
                .find(|line| line.text.starts_with(text))
                .unwrap_or_else(|| panic!("{context}: {text}"))
                .absolute_top
        };
        let notes: Vec<_> = snapshot
            .auxiliary_lines
            .iter()
            .filter(|entry| entry.story == "endnote")
            .collect();
        assert_eq!(notes.len(), 3, "{context}: each endnote renders once");
        let note = |text: &str| {
            notes
                .iter()
                .find(|entry| entry.line.text.contains(text))
                .unwrap_or_else(|| panic!("{context}: {text}"))
                .line
                .absolute_top
        };
        assert!(note("Note 1") > body("Section 1 body"), "{context}");
        assert!(
            note("Note 1") < body("Section 2 body"),
            "{context}: section 1 prints its own note"
        );
        assert!(
            note("Note 2") > body("Section 3 body"),
            "{context}: the suppressed section's note waits for section 3"
        );
        assert!(
            note("Note 2") < note("Note 3"),
            "{context}: the carried note precedes section 3's own"
        );
    }
}

/// A suppressed last section has no later section to hand its notes to:
/// they print at the document end, after the body.
#[test]
fn suppressed_trailing_sections_print_their_endnotes_at_document_end() {
    use jade_docx_reader::document::EndnotePosition;
    let document = three_section_endnote_document(EndnotePosition::SectionEnd, "nextPage", &[1, 2]);
    let (mut renderer, _) = render_endnote_document(&document, false);
    let snapshot = renderer.capture_full_layout_debug().expect("full capture");
    let last_body = snapshot
        .body_lines
        .iter()
        .find(|line| line.text.starts_with("Section 3 body"))
        .unwrap();
    let notes: Vec<_> = snapshot
        .auxiliary_lines
        .iter()
        .filter(|entry| entry.story == "endnote")
        .collect();
    assert_eq!(notes.len(), 3);
    let top = |text: &str| {
        notes
            .iter()
            .find(|entry| entry.line.text.contains(text))
            .unwrap()
            .line
            .absolute_top
    };
    assert!(top("Note 1") < last_body.absolute_top);
    assert!(top("Note 2") > last_body.absolute_top);
    assert!(top("Note 2") < top("Note 3"));
}

/// `w:noEndnote` only matters for section-end endnotes: with endnotes at
/// the document end the flag paints nothing differently.
#[test]
fn no_endnote_leaves_document_end_endnotes_alone() {
    use jade_docx_reader::document::EndnotePosition;
    for break_type in ["nextPage", "continuous"] {
        let plain = three_section_endnote_document(EndnotePosition::DocumentEnd, break_type, &[]);
        let flagged =
            three_section_endnote_document(EndnotePosition::DocumentEnd, break_type, &[0, 1, 2]);
        let (_, plain_painter) = render_endnote_document(&plain, false);
        let (_, flagged_painter) = render_endnote_document(&flagged, false);
        assert_eq!(plain_painter.ops(), flagged_painter.ops(), "{break_type}");
    }
}

/// A click after a footnote or endnote reference in Japanese text must leave
/// a caret the next keystroke can type at. The painted mark ("1", "i") is
/// selection text no run holds, so a caret after it sits that many bytes
/// ahead of the model offset; the click's clamp has to round to a character
/// boundary in model offsets, not in the rendered ones.
#[test]
fn click_after_note_reference_in_japanese_text_places_an_editable_caret() {
    use crate::headless_api::apply_headless_commands_to_document;
    use jade_docx_headless_api::{HeadlessCommand, HeadlessEditRequest};
    use jade_docx_reader::document::Note;
    let paragraph = |runs: Vec<Run>| Paragraph {
        runs,
        properties: None,
        node_id: None,
        comment_ranges: Vec::new(),
        comment_markers: Vec::new(),
    };
    for is_footnote in [true, false] {
        let mut reference = plain_run("");
        if is_footnote {
            reference.footnote_reference_ids.push("1".into());
        } else {
            reference.endnote_reference_ids.push("1".into());
        }
        let mut document = Document {
            body: Some(jade_docx_reader::document::Body {
                elements: vec![BodyElement::from_paragraph(paragraph(vec![
                    reference,
                    plain_run("あいうえおかきくけこHello"),
                ]))],
            }),
            ..Default::default()
        };
        let note = Note {
            id: "1".into(),
            body: vec![BodyElement::from_paragraph(paragraph(vec![plain_run(
                "note",
            )]))],
            ..Default::default()
        };
        if is_footnote {
            document.footnotes.insert("1".into(), note);
        } else {
            document.endnotes.insert("1".into(), note);
        }
        let mut model = WordDocument::from_document(document.clone());
        let mut renderer = CanvasRenderer::with_host(
            Box::new(RecordingHost {
                painter: RecordingPainter::new(),
            }),
            false,
        )
        .expect("paged recording renderer");
        renderer
            .render(&document, &Options::default())
            .expect("render");
        let mark_len = model.reference_marker_spans(0)[0].rendered_len;

        // The point between "お" and "か", as the user clicks it.
        let after_o = TextPosition::new(0, mark_len + "あいうえお".len());
        let caret = renderer.caret_metrics_at(after_o).expect("caret after お");
        let hit = renderer
            .hit_test_position(caret.x, caret.absolute_top + caret.height / 2.0)
            .expect("hit inside the line");
        assert_eq!(hit, after_o, "footnote={is_footnote}: hit test");

        // What pointer-down installs as the selection.
        let clicked = model
            .clamp_rendered_text_position(renderer.clamp_text_position(hit))
            .expect("clamped");
        assert_eq!(clicked, hit, "footnote={is_footnote}: clicked caret");
        assert_eq!(
            model.clamp_rendered_text_position(TextPosition::new(0, after_o.offset + 1)),
            Some(after_o),
            "footnote={is_footnote}: an offset inside か rounds to its start"
        );
        let rendered_end = mark_len + "あいうえおかきくけこHello".len();
        assert_eq!(
            model.clamp_rendered_text_position(TextPosition::new(0, rendered_end + 100)),
            Some(TextPosition::new(0, rendered_end)),
            "footnote={is_footnote}: a click past the line ends after its last character"
        );

        apply_headless_commands_to_document(
            &mut model,
            &HeadlessEditRequest {
                commands: vec![HeadlessCommand::ReplaceRange {
                    start_paragraph: 0,
                    start_offset: clicked.offset,
                    end_paragraph: 0,
                    end_offset: clicked.offset,
                    text: "X".into(),
                }],
            },
        )
        .unwrap_or_else(|error| panic!("footnote={is_footnote}: typing failed: {error}"));
        let text: String = model
            .paragraph(0)
            .expect("paragraph")
            .runs
            .iter()
            .map(|run| run.text.as_str())
            .collect();
        assert_eq!(text, "あいうえおXかきくけこHello", "footnote={is_footnote}");
    }
}

/// A package whose body is `fillers` one-line paragraphs, a paragraph of
/// `body_lines` lines with the reference of footnote 2 at the end of line
/// `reference_line`, and ten more lines. The note is one paragraph of
/// `note_lines` lines. Lines end at line breaks, and `widow_control` is
/// written on both paragraphs: a package without a styles part has it off.
fn split_note_package(
    fillers: usize,
    (body_lines, reference_line): (usize, usize),
    note_lines: usize,
    widow_control: bool,
) -> Vec<u8> {
    use std::io::Write;

    const NAMESPACES: &str = concat!(
        r#"xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" "#,
        r#"xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships""#,
    );
    let superscript = r#"<w:rPr><w:vertAlign w:val="superscript"/></w:rPr>"#;
    let line = |text: String| format!("<w:p><w:r><w:t>{text}</w:t></w:r></w:p>");
    let widow = if widow_control {
        "<w:pPr><w:widowControl/></w:pPr>"
    } else {
        r#"<w:pPr><w:widowControl w:val="0"/></w:pPr>"#
    };
    let broken = |index: usize, lines: usize| if index + 1 < lines { "<w:br/>" } else { "" };
    let reference: String = (0..body_lines)
        .map(|index| {
            let mark = if index == reference_line {
                format!(r#"</w:r><w:r>{superscript}<w:footnoteReference w:id="2"/></w:r><w:r>"#)
            } else {
                String::new()
            };
            format!(
                "<w:r><w:t>Reference line {index}</w:t>{mark}{}</w:r>",
                broken(index, body_lines)
            )
        })
        .collect();
    let body: String = (0..fillers)
        .map(|index| line(format!("Filler {index}")))
        .chain(std::iter::once(format!("<w:p>{widow}{reference}</w:p>")))
        .chain((0..10).map(|index| line(format!("After {index}"))))
        .collect();
    let note: String = (0..note_lines)
        .map(|index| {
            format!(
                r#"<w:r><w:t xml:space="preserve"> Note line {index}</w:t>{}</w:r>"#,
                broken(index, note_lines)
            )
        })
        .collect();
    let separators: String = ["separator", "continuationSeparator"]
        .iter()
        .enumerate()
        .map(|(id, kind)| {
            format!(r#"<w:footnote w:type="{kind}" w:id="{id}"><w:p><w:r><w:{kind}/></w:r></w:p></w:footnote>"#)
        })
        .collect();
    let files = [
        (
            "[Content_Types].xml",
            concat!(
                r#"<?xml version="1.0" encoding="UTF-8"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">"#,
                r#"<Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>"#,
                r#"<Default Extension="xml" ContentType="application/xml"/>"#,
                r#"<Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/>"#,
                r#"<Override PartName="/word/footnotes.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.footnotes+xml"/>"#,
                r#"<Override PartName="/word/settings.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.settings+xml"/>"#,
                "</Types>"
            )
            .to_string(),
        ),
        (
            "_rels/.rels",
            concat!(
                r#"<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">"#,
                r#"<Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/>"#,
                "</Relationships>"
            )
            .to_string(),
        ),
        (
            "word/_rels/document.xml.rels",
            concat!(
                r#"<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">"#,
                r#"<Relationship Id="rIdFootnotes" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/footnotes" Target="footnotes.xml"/>"#,
                r#"<Relationship Id="rIdSettings" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/settings" Target="settings.xml"/>"#,
                "</Relationships>"
            )
            .to_string(),
        ),
        (
            "word/document.xml",
            format!(
                r#"<?xml version="1.0" encoding="UTF-8"?><w:document {NAMESPACES}><w:body>{body}<w:sectPr><w:pgSz w:w="12240" w:h="15840"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440" w:header="720" w:footer="720" w:gutter="0"/></w:sectPr></w:body></w:document>"#
            ),
        ),
        (
            "word/footnotes.xml",
            format!(
                r#"<?xml version="1.0" encoding="UTF-8"?><w:footnotes {NAMESPACES}>{separators}<w:footnote w:id="2"><w:p>{widow}<w:r>{superscript}<w:footnoteRef/></w:r>{note}</w:p></w:footnote></w:footnotes>"#
            ),
        ),
        (
            "word/settings.xml",
            format!(
                r#"<?xml version="1.0" encoding="UTF-8"?><w:settings {NAMESPACES}><w:compat><w:compatSetting w:name="compatibilityMode" w:uri="http://schemas.microsoft.com/office/word" w:val="15"/></w:compat></w:settings>"#
            ),
        ),
    ];
    let mut cursor = std::io::Cursor::new(Vec::new());
    {
        let mut zip = zip::ZipWriter::new(&mut cursor);
        let options = zip::write::SimpleFileOptions::default();
        for (path, content) in &files {
            zip.start_file(*path, options).expect("start entry");
            zip.write_all(content.as_bytes()).expect("write entry");
        }
        zip.finish().expect("finish package");
    }
    cursor.into_inner()
}

/// Word for Windows applies widow and orphan control to a footnote that
/// continues on the next page: the page it starts on holds at least two of
/// its lines and leaves at least two for the next one, so a note of two or
/// three lines is never split and its reference line moves with it when it
/// has no room. With `w:widowControl` off any line may end the page.
#[test]
fn windows_split_footnotes_keep_two_lines_on_each_page() {
    // (note lines, widow control) -> the numbers of note lines the page of
    // the reference kept, over every body length around the page's end.
    let mut kept: HashMap<(usize, bool), std::collections::BTreeSet<usize>> = HashMap::new();
    for note_lines in [2, 3, 4, 6] {
        for widow_control in [true, false] {
            for fillers in 28..66 {
                let package = split_note_package(fillers, (1, 0), note_lines, widow_control);
                let model =
                    futures::executor::block_on(WordDocument::load(&package, &Options::default()))
                        .expect("load");
                let mut renderer = recording_renderer();
                renderer
                    .render(
                        model.document.as_ref().expect("document"),
                        &Options::default(),
                    )
                    .expect("render");
                let reference = surface_starting_with(&renderer, "Reference line");
                let reference_page = surface_page(&renderer, reference).expect("reference line");
                let note = renderer
                    .selection
                    .paragraphs()
                    .iter()
                    .find(|paragraph| paragraph.text.as_str().contains("Note line 0"))
                    .expect("note surface");
                let pages: Vec<usize> = note
                    .lines
                    .iter()
                    .map(|line| renderer.page_for_y(line.absolute_top))
                    .collect();
                let case = format!("{note_lines} lines, widow {widow_control}, {fillers} fillers");
                assert_eq!(pages.len(), note_lines, "{case}: {pages:?}");
                assert_eq!(pages[0], reference_page, "{case}: {pages:?}");
                let first = pages.iter().filter(|page| **page == reference_page).count();
                assert!(
                    pages[first..]
                        .iter()
                        .all(|page| *page == reference_page + 1),
                    "{case}: {pages:?}"
                );
                kept.entry((note_lines, widow_control))
                    .or_default()
                    .insert(first);
            }
        }
    }
    let kept = |note_lines, widow_control| -> Vec<usize> {
        kept[&(note_lines, widow_control)].iter().copied().collect()
    };
    assert_eq!(kept(2, true), [2]);
    assert_eq!(kept(3, true), [3]);
    assert_eq!(kept(4, true), [2, 4]);
    assert_eq!(kept(6, true), [2, 3, 4, 6]);
    assert_eq!(kept(2, false), [1, 2]);
    assert_eq!(kept(3, false), [1, 2, 3]);
    assert_eq!(kept(4, false), [1, 2, 3, 4]);
    assert_eq!(kept(6, false), [1, 2, 3, 4, 5, 6]);
}

/// Word for Windows separates the notes with one line of the default
/// paragraph style's font when the settings list no separator story (an
/// unlisted one in the footnotes part is not loaded): the page of a note
/// then holds one body line fewer than a page without notes, not the line
/// a fixed 12pt gap would leave room for.
#[test]
fn windows_unlisted_footnote_separator_takes_one_default_line() {
    let lines_on_first_page = |fillers: usize, note_lines: usize| {
        let package = split_note_package(fillers, (1, 0), note_lines, false);
        let model = futures::executor::block_on(WordDocument::load(&package, &Options::default()))
            .expect("load");
        let mut renderer = recording_renderer();
        renderer.set_style_context(model.styles_part.clone().map(std::rc::Rc::new), None);
        renderer
            .render(
                model.document.as_ref().expect("document"),
                &Options::default(),
            )
            .expect("render");
        let on_first_page = |note: bool| {
            renderer
                .selection
                .paragraphs()
                .iter()
                .filter(|paragraph| paragraph.text.as_str().contains("Note line 0") == note)
                .flat_map(|paragraph| paragraph.lines.iter())
                .filter(|line| renderer.page_for_y(line.absolute_top) == 0)
                .count()
        };
        (on_first_page(false), on_first_page(true))
    };
    // The reference is far down the second page: the first holds body only.
    let (capacity, none) = lines_on_first_page(70, 2);
    assert_eq!(none, 0);
    assert!(capacity > 10, "{capacity}");
    for note_lines in [2, 4] {
        let fullest = (capacity.saturating_sub(12)..capacity)
            .map(|fillers| lines_on_first_page(fillers, note_lines))
            .filter(|(_, note)| *note == note_lines)
            .map(|(body, note)| body + note)
            .max()
            .expect("a page holding the whole note");
        assert_eq!(fullest + 1, capacity, "{note_lines} note lines");
    }
}

/// The body lines widow and orphan control keeps together stay on the page
/// of their notes in Word for Windows: when the note of a paragraph's second
/// line has no room, the first line moves with it instead of staying behind
/// alone, and a reference on the last line takes the line before it along.
#[test]
fn windows_reference_lines_move_with_the_lines_widow_control_keeps() {
    // (body lines, reference line, widow control) -> the numbers of body
    // lines left on the page before the reference's, over every body length
    // around the page's end.
    let mut left: HashMap<(usize, usize, bool), std::collections::BTreeSet<usize>> = HashMap::new();
    for (body_lines, reference_line) in [(2, 1), (3, 2), (4, 1), (5, 4)] {
        for widow_control in [true, false] {
            for fillers in 28..66 {
                let package =
                    split_note_package(fillers, (body_lines, reference_line), 2, widow_control);
                let model =
                    futures::executor::block_on(WordDocument::load(&package, &Options::default()))
                        .expect("load");
                let mut renderer = recording_renderer();
                renderer
                    .render(
                        model.document.as_ref().expect("document"),
                        &Options::default(),
                    )
                    .expect("render");
                let page = |line: &jade_docx_layout::selection::LineLayout| {
                    renderer.page_for_y(line.absolute_top)
                };
                let body = &renderer.selection.paragraphs()
                    [surface_starting_with(&renderer, "Reference line 0")];
                let note = renderer
                    .selection
                    .paragraphs()
                    .iter()
                    .find(|paragraph| paragraph.text.as_str().contains("Note line 0"))
                    .expect("note surface");
                let case = format!(
                    "{body_lines} lines, reference on {reference_line}, widow {widow_control}, {fillers} fillers"
                );
                assert_eq!(body.lines.len(), body_lines, "{case}");
                let reference_page = page(&body.lines[reference_line]);
                assert_eq!(page(&note.lines[0]), reference_page, "{case}");
                let first_page = page(&body.lines[0]);
                let before = body
                    .lines
                    .iter()
                    .filter(|line| page(line) == first_page)
                    .count();
                if before < body_lines {
                    left.entry((body_lines, reference_line, widow_control))
                        .or_default()
                        .insert(before);
                }
            }
        }
    }
    let left = |body_lines, reference_line, widow_control| -> Vec<usize> {
        left.get(&(body_lines, reference_line, widow_control))
            .map(|counts| counts.iter().copied().collect())
            .unwrap_or_default()
    };
    // Two and three lines never part.
    assert!(left(2, 1, true).is_empty());
    assert!(left(3, 2, true).is_empty());
    assert_eq!(left(4, 1, true), [2]);
    assert_eq!(left(5, 4, true), [2, 3]);
    assert_eq!(left(2, 1, false), [1]);
    assert_eq!(left(3, 2, false), [1, 2]);
    assert_eq!(left(4, 1, false), [1, 2, 3]);
    assert_eq!(left(5, 4, false), [1, 2, 3, 4]);
}

/// Word for Windows keeps a line citing several notes only where every note
/// but the last fits whole beside it; only the last may continue on the next
/// page.
#[test]
fn only_the_last_of_several_notes_on_a_line_continues() {
    let fixture = load_fixture("footnote-long-continuation.docx");
    let source = fixture.document.as_ref().expect("document");
    let elements = &source.body.as_ref().expect("body").elements;
    let filler = elements[0].clone();
    // "Reference to a long note" cites note 2, here of ten paragraphs;
    // "Page two reference" the one-line note 3. One line cites both.
    let starting = |prefix: &str| {
        elements
            .iter()
            .find_map(|element| match element {
                BodyElement::Paragraph(paragraph)
                    if paragraph
                        .runs
                        .first()
                        .is_some_and(|run| run.text.starts_with(prefix)) =>
                {
                    Some(paragraph.clone())
                }
                _ => None,
            })
            .unwrap_or_else(|| panic!("no paragraph starts with {prefix:?}"))
    };
    let mut target = starting("Reference to a long note");
    let short = starting("Page two reference");
    target
        .runs
        .push(short.runs.last().expect("reference run").clone());
    let both = BodyElement::from_paragraph(*target);
    let mut split_kept = 0;
    for fillers in 1..40 {
        let mut document = (**source).clone();
        document
            .footnotes
            .get_mut("2")
            .expect("note 2")
            .body
            .truncate(10);
        let body = document.body.as_mut().expect("body");
        body.elements = std::iter::repeat_n(filler.clone(), fillers)
            .chain([both.clone(), filler.clone()])
            .collect();
        let element_count = body.elements.len();
        document.sections[0].start = 0;
        document.sections[0].end = element_count;
        let model = WordDocument::from_document(document.clone());
        let mut renderer = CanvasRenderer::with_host(
            Box::new(RecordingHost {
                painter: RecordingPainter::new(),
            }),
            false,
        )
        .expect("paged recording renderer");
        renderer
            .render(&document, &Options::default())
            .expect("render");
        let reference = surface_starting_with(&renderer, "Reference to a long note");
        let page = surface_page(&renderer, reference).expect("reference line");
        let long = model.footnote_paragraph_index("2").expect("note 2");
        let short = model.footnote_paragraph_index("3").expect("note 3");
        for surface in long..short {
            for (note_page, _) in surface_line_bottoms(&renderer, surface) {
                assert_eq!(
                    note_page, page,
                    "{fillers} fillers: note 2 paragraph {surface}"
                );
            }
        }
        let first_of_last = surface_line_bottoms(&renderer, short)[0].0;
        assert_eq!(
            first_of_last, page,
            "{fillers} fillers: note 3 starts by its reference"
        );
        split_kept += usize::from(surface_page(&renderer, fillers - 1) == Some(page));
    }
    assert!(
        split_kept > 0,
        "some reference lines stay below their fillers"
    );
}
