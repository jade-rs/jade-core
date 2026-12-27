//! Where Word for Mac 16.118 puts list labels, their text and indents.
mod common;

use common::repo_path;
use jade_docx_layout::line_metrics::{set_word_layout_platform, WordLayoutPlatform};
use jade_docx_native_render::{FaceSpec, NativeDocument};
use std::io::Write;

const W: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
const RELATIONSHIPS: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
const WORDPROCESSINGML: &str = "application/vnd.openxmlformats-officedocument.wordprocessingml";
/// Left margin of the page, and the width of its text.
const MARGIN: f64 = 72.0;
const TEXT_WIDTH: f64 = 468.0;

/// One line as it is painted: each character and its left edge in points.
type Line = Vec<(String, f64)>;

#[derive(Default)]
struct Parts<'a> {
    body: &'a str,
    /// Styles besides `Normal`, which is 10pt.
    styles: &'a str,
    normal: &'a str,
    numbering: &'a str,
    divs: &'a str,
    grid: &'a str,
    /// Before `w:compat`.
    settings: &'a str,
    /// Of `w:compat`, besides `w:useFELayout`.
    compat: &'a str,
}

/// Runs in Japanese, whose marks hang.
const JAPANESE: &str = r#"<w:rPr><w:sz w:val="20"/><w:lang w:eastAsia="ja-JP"/></w:rPr>"#;

const BALANCED: &str = "<w:balanceSingleByteDoubleByteWidth/>";

/// A numbering instance whose first level is `%1.` with these properties.
fn list(id: u32, level: &str) -> String {
    format!(
        r#"<w:abstractNum w:abstractNumId="{id}"><w:lvl w:ilvl="0"><w:start w:val="1"/><w:numFmt w:val="decimal"/><w:lvlText w:val="%1."/>{level}</w:lvl></w:abstractNum>"#
    )
}

fn instances(ids: &[u32]) -> String {
    ids.iter()
        .map(|id| format!(r#"<w:num w:numId="{id}"><w:abstractNumId w:val="{id}"/></w:num>"#))
        .collect()
}

fn paragraph(properties: &str, text: &str) -> String {
    format!("<w:p><w:pPr>{properties}</w:pPr><w:r><w:t>{text}</w:t></w:r></w:p>")
}

fn item(id: u32) -> String {
    format!(r#"<w:numPr><w:ilvl w:val="0"/><w:numId w:val="{id}"/></w:numPr>"#)
}

fn package(parts: &Parts) -> Vec<u8> {
    let Parts {
        body,
        styles,
        normal,
        numbering,
        divs,
        grid,
        settings,
        compat,
    } = parts;
    let size = if normal.contains("w:rPr") {
        String::new()
    } else {
        r#"<w:rPr><w:sz w:val="20"/></w:rPr>"#.to_string()
    };
    let default_tab_stop = if settings.contains("w:defaultTabStop") {
        ""
    } else {
        r#"<w:defaultTabStop w:val="720"/>"#
    };
    let files = [
        (
            "document",
            "document.main",
            format!(
                r#"<w:document xmlns:w="{W}"><w:body>{body}<w:sectPr><w:pgSz w:w="12240" w:h="15840"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440" w:header="720" w:footer="720" w:gutter="0"/>{grid}</w:sectPr></w:body></w:document>"#
            ),
        ),
        (
            "styles",
            "styles",
            format!(
                r#"<w:styles xmlns:w="{W}"><w:docDefaults><w:rPrDefault><w:rPr><w:rFonts w:ascii="MS Mincho" w:eastAsia="MS Mincho" w:hAnsi="MS Mincho"/><w:sz w:val="20"/></w:rPr></w:rPrDefault></w:docDefaults><w:style w:type="paragraph" w:default="1" w:styleId="Normal"><w:name w:val="Normal"/>{normal}{size}</w:style>{styles}</w:styles>"#
            ),
        ),
        (
            "numbering",
            "numbering",
            format!(r#"<w:numbering xmlns:w="{W}">{numbering}</w:numbering>"#),
        ),
        (
            "webSettings",
            "webSettings",
            format!(r#"<w:webSettings xmlns:w="{W}"><w:divs>{divs}</w:divs></w:webSettings>"#),
        ),
        (
            "settings",
            "settings",
            format!(
                r#"<w:settings xmlns:w="{W}">{default_tab_stop}{settings}<w:compat>{compat}<w:useFELayout/></w:compat></w:settings>"#
            ),
        ),
    ];
    let overrides: String = files
        .iter()
        .map(|(name, kind, _)| {
            format!(r#"<Override PartName="/word/{name}.xml" ContentType="{WORDPROCESSINGML}.{kind}+xml"/>"#)
        })
        .collect();
    let related: String = files[1..]
        .iter()
        .map(|(name, _, _)| {
            format!(
                r#"<Relationship Id="{name}" Type="{RELATIONSHIPS}/{name}" Target="{name}.xml"/>"#
            )
        })
        .collect();
    let relationships = |content: &str| {
        format!(
            r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">{content}</Relationships>"#
        )
    };
    let mut entries = vec![
        (
            "[Content_Types].xml".to_string(),
            format!(
                r#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>{overrides}</Types>"#
            ),
        ),
        (
            "_rels/.rels".to_string(),
            relationships(&format!(
                r#"<Relationship Id="document" Type="{RELATIONSHIPS}/officeDocument" Target="word/document.xml"/>"#
            )),
        ),
        (
            "word/_rels/document.xml.rels".to_string(),
            relationships(&related),
        ),
    ];
    entries.extend(
        files
            .into_iter()
            .map(|(name, _, content)| (format!("word/{name}.xml"), content)),
    );
    let mut bytes = Vec::new();
    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(&mut bytes));
    for (name, content) in entries {
        zip.start_file(name, zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.write_all(content.as_bytes()).unwrap();
    }
    zip.finish().unwrap();
    bytes
}

/// The lines Word for Mac layout paints for `parts`, from top to bottom.
fn placed_lines(parts: Parts) -> Vec<(f64, Line)> {
    set_word_layout_platform(WordLayoutPlatform::Mac);
    let path = repo_path("fonts/Noto_Sans_JP/static/NotoSansJP-Regular.ttf");
    let faces = ["MS Mincho", "Noto Sans JP"].map(|family| FaceSpec {
        family,
        weight: 400,
        path: &path,
    });
    let mut document = NativeDocument::open(&package(&parts), 816.0, 1056.0, &faces).unwrap();
    document.set_formatting_marks(false).unwrap();
    let snapshot = document.capture_full_layout_debug().unwrap();
    let mut glyphs: Vec<(f64, f64, String)> = Vec::new();
    for line in snapshot
        .body_lines
        .into_iter()
        .chain(snapshot.auxiliary_lines.into_iter().map(|entry| entry.line))
    {
        for fragment in line.fragments {
            for glyph in fragment.glyphs {
                if !glyph.text.trim().is_empty() {
                    glyphs.push((
                        fragment.baseline * 0.75,
                        (fragment.x + glyph.x - 2.0 * line.report_x_offset) * 0.75,
                        glyph.text.to_string(),
                    ));
                }
            }
        }
    }
    glyphs.sort_by(|a, b| (a.0, a.1).partial_cmp(&(b.0, b.1)).unwrap());
    let mut lines: Vec<(f64, Line)> = Vec::new();
    for (baseline, x, text) in glyphs {
        match lines.last_mut() {
            Some((last, line)) if (*last - baseline).abs() < 2.0 => line.push((text, x)),
            _ => lines.push((baseline, vec![(text, x)])),
        }
    }
    lines
        .into_iter()
        .map(|(baseline, mut line)| {
            line.sort_by(|a, b| a.1.total_cmp(&b.1));
            (baseline, line)
        })
        .collect()
}

fn lines(parts: Parts) -> Vec<Line> {
    placed_lines(parts)
        .into_iter()
        .map(|(_, line)| line)
        .collect()
}

fn texts(lines: &[Line]) -> Vec<String> {
    lines
        .iter()
        .map(|line| line.iter().map(|(text, _)| text.as_str()).collect())
        .collect()
}

#[track_caller]
fn assert_at(line: &Line, character: usize, offset: f64) {
    let (text, x) = &line[character];
    assert!(
        (x - MARGIN - offset).abs() < 0.3,
        "{text} is {:.2}pt from the margin, not {offset}pt",
        x - MARGIN
    );
}

#[test]
fn a_level_first_line_indent_moves_the_label() {
    let numbering = list(
        1,
        r#"<w:pPr><w:ind w:left="360" w:firstLine="720"/></w:pPr>"#,
    );
    let lines = lines(Parts {
        body: &paragraph(&item(1), "あ"),
        numbering: &(numbering + &instances(&[1])),
        ..Parts::default()
    });
    assert_eq!(texts(&lines), ["1.あ"]);
    assert_at(&lines[0], 0, 54.0);
    assert_at(&lines[0], 2, 72.0);
}

/// An item whose lines have no height is not drawn, but counts.
#[test]
fn a_list_item_without_height_counts() {
    let zero = format!(r#"{}<w:spacing w:line="0" w:lineRule="auto"/>"#, item(1));
    let items = [
        paragraph(&item(1), "あ"),
        paragraph(&zero, "い"),
        paragraph(&item(1), "う"),
    ]
    .concat();
    let lines = lines(Parts {
        body: &(items.clone() + &unstyled_table(&items) + "<w:p/>"),
        numbering: &(list(1, "") + &instances(&[1])),
        ..Parts::default()
    });
    assert_eq!(texts(&lines), ["1.あ", "3.う", "4.あ", "6.う"]);
}

#[test]
fn a_level_without_an_indent_keeps_the_one_of_the_style() {
    let styles = r#"<w:style w:type="paragraph" w:styleId="Indented"><w:name w:val="Indented"/><w:basedOn w:val="Normal"/><w:pPr><w:ind w:left="840"/></w:pPr></w:style>"#;
    let style = r#"<w:pStyle w:val="Indented"/>"#;
    let body = [
        paragraph(&format!("{style}{}", item(1)), "あ"),
        paragraph(
            &format!(r#"{style}{}<w:ind w:leftChars="0"/>"#, item(1)),
            "あ",
        ),
        paragraph(&format!("{style}{}", item(2)), "あ"),
    ]
    .concat();
    let numbering = [
        list(1, ""),
        list(2, r#"<w:pPr><w:ind w:left="0"/></w:pPr>"#),
        instances(&[1, 2]),
    ]
    .concat();
    let lines = lines(Parts {
        body: &body,
        styles,
        numbering: &numbering,
        ..Parts::default()
    });
    assert_eq!(texts(&lines), ["1.あ", "2.あ", "1.あ"]);
    assert_at(&lines[0], 0, 42.0);
    assert_at(&lines[1], 0, 42.0);
    assert_at(&lines[2], 0, 0.0);
}

#[test]
fn the_level_of_a_numbered_style_replaces_the_indent_it_inherits() {
    let styles = format!(
        r#"<w:style w:type="paragraph" w:styleId="Base"><w:name w:val="Base"/><w:basedOn w:val="Normal"/><w:pPr><w:ind w:left="1000"/></w:pPr></w:style>
        <w:style w:type="paragraph" w:styleId="Listed"><w:name w:val="Listed"/><w:basedOn w:val="Base"/><w:pPr>{number}</w:pPr></w:style>
        <w:style w:type="paragraph" w:styleId="Own"><w:name w:val="Own"/><w:basedOn w:val="Base"/><w:pPr>{number}<w:ind w:left="1400"/></w:pPr></w:style>"#,
        number = item(1)
    );
    let body = [
        paragraph(r#"<w:pStyle w:val="Listed"/>"#, "あ"),
        paragraph(r#"<w:pStyle w:val="Own"/>"#, "あ"),
    ]
    .concat();
    let numbering = list(1, r#"<w:pPr><w:ind w:left="400" w:hanging="400"/></w:pPr>"#);
    let lines = lines(Parts {
        body: &body,
        styles: &styles,
        numbering: &(numbering + &instances(&[1])),
        ..Parts::default()
    });
    assert_at(&lines[0], 0, 0.0);
    assert_at(&lines[0], 2, 20.0);
    assert_at(&lines[1], 2, 70.0);
}

#[test]
fn tracked_changes_number_the_original_and_the_current_list_apart() {
    let mark = |change: &str| {
        format!(
            r#"<w:rPr><w:{change} w:id="1" w:author="Author" w:date="2026-01-01T00:00:00Z"/></w:rPr>"#
        )
    };
    let before = |properties: &str| {
        format!(
            r#"<w:pPrChange w:id="1" w:author="Author" w:date="2026-01-01T00:00:00Z"><w:pPr>{properties}</w:pPr></w:pPrChange>"#
        )
    };
    let indent = r#"<w:pPr><w:ind w:left="800" w:hanging="400"/></w:pPr>"#;
    let numbering = [list(1, indent), list(2, indent), instances(&[1, 2])].concat();
    let item = item(1);
    for (case, properties, expected) in [
        (
            "deleted",
            format!("{item}{}", mark("del")),
            ["1.あ", "2.い", "3.2.う"],
        ),
        (
            "inserted",
            format!("{item}{}", mark("ins")),
            ["1.あ", "2.い", "2.3.う"],
        ),
        ("left the list", before(&item), ["1.あ", "2.い", "3.2.う"]),
        (
            "joined the list",
            format!("{item}{}", before("")),
            ["1.あ", "2.い", "2.3.う"],
        ),
        (
            "kept its number",
            format!("{item}{}", before(&item)),
            ["1.あ", "2.い", "3.う"],
        ),
        (
            "changed lists",
            format!("{item}{}", before(&self::item(2))),
            ["1.あ", "1.2.い", "2.3.う"],
        ),
        (
            "inserted and deleted",
            format!(
                r#"{item}<w:rPr><w:ins w:id="1" w:author="Author" w:date="2026-01-01T00:00:00Z"/><w:del w:id="2" w:author="Author" w:date="2026-01-01T00:00:00Z"/></w:rPr>"#
            ),
            ["1.あ", "い", "2.う"],
        ),
    ] {
        let body = [
            paragraph(&item, "あ"),
            paragraph(&properties, "い"),
            paragraph(&item, "う"),
        ]
        .concat();
        let lines = lines(Parts {
            body: &body,
            numbering: &numbering,
            ..Parts::default()
        });
        assert_eq!(texts(&lines), expected, "{case}");
        if case == "inserted and deleted" {
            assert_at(&lines[1], 0, 40.0);
        }
    }
}

/// The label of a paragraph taken off its list ends in a tab whatever the
/// level's suffix, and the empty one of an inserted paragraph keeps the tab.
#[test]
fn the_label_of_a_list_left_ends_in_a_tab() {
    let level = r#"<w:suff w:val="space"/><w:pPr><w:ind w:left="800" w:hanging="400"/></w:pPr>"#;
    let left = |mark: &str, indent: &str| {
        let review = r#"w:id="1" w:author="Author" w:date="2026-01-01T00:00:00Z""#;
        let mark = if mark.is_empty() {
            String::new()
        } else {
            format!("<w:rPr><w:{mark} {review}/></w:rPr>")
        };
        paragraph(
            &format!(
                "<w:ind {indent}/>{mark}<w:pPrChange {review}><w:pPr>{}</w:pPr></w:pPrChange>",
                item(1)
            ),
            "あ",
        )
    };
    let body = [
        left("", r#"w:left="400""#),
        left("ins", r#"w:left="400" w:firstLine="200""#),
        left("ins", r#"w:left="400""#),
    ]
    .concat();
    let lines = lines(Parts {
        body: &body,
        numbering: &(list(1, level) + &instances(&[1])),
        ..Parts::default()
    });
    assert_eq!(texts(&lines), ["1.あ", "あ", "あ"]);
    assert_at(&lines[0], 0, 20.0);
    assert_at(&lines[0], 2, 36.0);
    assert_at(&lines[1], 0, 36.0);
    assert_at(&lines[2], 0, 20.0);
}

#[test]
fn a_div_margin_adds_to_the_paragraph_indent() {
    let body = [
        paragraph(r#"<w:divId w:val="7"/>"#, "あ"),
        paragraph(r#"<w:ind w:left="200"/><w:divId w:val="7"/>"#, "あ"),
        paragraph(r#"<w:ind w:left="200"/>"#, "あ"),
    ]
    .concat();
    let lines = lines(Parts {
        body: &body,
        divs: r#"<w:div w:id="7"><w:marLeft w:val="480"/></w:div>"#,
        ..Parts::default()
    });
    for (line, offset) in lines.iter().zip([24.0, 34.0, 10.0]) {
        assert_at(line, 0, offset);
    }
}

#[test]
fn a_centred_label_moves_with_its_text() {
    let numbering = list(
        1,
        r#"<w:suff w:val="space"/><w:pPr><w:ind w:left="0"/></w:pPr>"#,
    );
    let lines = lines(Parts {
        body: &paragraph(&format!(r#"{}<w:jc w:val="center"/>"#, item(1)), "あああ"),
        numbering: &(numbering + &instances(&[1])),
        ..Parts::default()
    });
    assert_eq!(texts(&lines), ["1.あああ"]);
    let start = lines[0][0].1 - MARGIN;
    let end = lines[0][4].1 + 10.0 - MARGIN;
    assert!((start - (TEXT_WIDTH - end)).abs() < 0.5, "{start} {end}");
    assert!(lines[0][2].1 - lines[0][0].1 < 20.0);
}

/// A circled number is an East Asian character in a label. In a run it takes
/// Cambria Math beside a Western face, and nothing after it is kerned.
#[test]
fn a_circled_label_takes_the_east_asian_face() {
    let western = r#"<w:rPr><w:rFonts w:ascii="Times New Roman" w:hAnsi="Times New Roman" w:eastAsia="MS Mincho"/><w:kern w:val="2"/><w:sz w:val="20"/></w:rPr>"#;
    let level = format!(r#"<w:suff w:val="nothing"/>{western}"#);
    let numbering = list(1, &level).replace("decimal", "decimalEnclosedCircle");
    let numbering = numbering.replace("%1.", "%1") + &instances(&[1]);
    let body = format!(
        "<w:p><w:pPr>{}</w:pPr><w:r>{western}<w:t>A</w:t></w:r></w:p><w:p><w:r>{western}<w:t>①A</w:t></w:r></w:p>",
        item(1)
    );
    let lines = lines(Parts {
        body: &body,
        numbering: &numbering,
        ..Parts::default()
    });
    assert_eq!(texts(&lines), ["①A", "①A"]);
    let advance = |line: &Line| line[1].1 - line[0].1;
    assert!((advance(&lines[0]) - 10.0).abs() < 0.05, "{lines:?}");
    assert!((advance(&lines[1]) - 12.007).abs() < 0.05, "{lines:?}");
}

#[test]
fn a_hidden_list_item_shows_no_label() {
    let hidden = "<w:rPr><w:vanish/></w:rPr>";
    let body = format!(
        "<w:p><w:pPr>{}{hidden}</w:pPr><w:r>{hidden}<w:t>あ</w:t></w:r></w:p>{}",
        item(1),
        paragraph("", "い")
    );
    let lines = lines(Parts {
        body: &body,
        numbering: &(list(1, "") + &instances(&[1])),
        ..Parts::default()
    });
    assert_eq!(texts(&lines), ["い"]);
}

/// The left indent counts characters of the default style and the first line's
/// characters of the text itself, tracked as they are.
#[test]
fn character_indents_count_the_default_style_and_the_text() {
    let normal = r#"<w:rPr><w:sz w:val="18"/></w:rPr>"#;
    let indented = |run: &str| {
        format!(
            r#"<w:p><w:pPr><w:ind w:leftChars="100" w:firstLineChars="200"/></w:pPr><w:r><w:rPr>{run}</w:rPr><w:t>ああ</w:t></w:r><w:r><w:rPr><w:sz w:val="40"/></w:rPr><w:t>い</w:t></w:r></w:p>"#
        )
    };
    let run = r#"<w:sz w:val="20"/>"#;
    let tracked = r#"<w:spacing w:val="-10"/><w:sz w:val="20"/>"#;
    let grid = r#"<w:docGrid w:type="linesAndChars" w:linePitch="360" w:charSpace="8192"/>"#;
    let body = indented(run) + &indented(tracked);
    for (grid, compat, expected) in [
        ("", "", [9.0 + 20.0, 9.0 + 19.0]),
        ("", BALANCED, [9.0 + 20.0, 9.0 + 18.0]),
        (grid, "", [11.0 + 24.0, 11.0 + 23.0]),
        (grid, BALANCED, [11.0 + 24.0, 11.0 + 22.0]),
    ] {
        let lines = lines(Parts {
            body: &body,
            normal,
            grid,
            compat,
            ..Parts::default()
        });
        for (line, offset) in lines.iter().zip(expected) {
            assert_at(line, 0, offset);
        }
    }
}

#[test]
fn a_first_line_in_characters_drops_the_inherited_hanging() {
    let normal = r#"<w:pPr><w:ind w:left="200" w:hangingChars="100" w:hanging="200"/></w:pPr>"#;
    let styles = r#"<w:style w:type="paragraph" w:styleId="Body"><w:name w:val="Body"/><w:basedOn w:val="Normal"/><w:pPr><w:ind w:firstLineChars="100" w:firstLine="200"/></w:pPr></w:style>"#;
    let lines = lines(Parts {
        body: &paragraph(r#"<w:pStyle w:val="Body"/>"#, "あ"),
        styles,
        normal,
        ..Parts::default()
    });
    assert_at(&lines[0], 0, 20.0);
}

/// A character hanging indent hangs from the margin whatever `w:left` says,
/// the list level's included.
#[test]
fn a_character_hanging_replaces_the_left_indent() {
    let text = "あ".repeat(60);
    let hanging = r#"<w:ind w:left="600" w:hangingChars="200" w:hanging="300"/>"#;
    let body = [
        paragraph(hanging, &text),
        paragraph(&format!("{}{hanging}", item(1)), &text),
        paragraph(
            r#"<w:ind w:left="600" w:hangingChars="0" w:hanging="300"/>"#,
            &text,
        ),
    ]
    .concat();
    let level = r#"<w:pPr><w:ind w:left="800" w:hanging="400"/></w:pPr>"#;
    let lines = lines(Parts {
        body: &body,
        numbering: &(list(1, level) + &instances(&[1])),
        ..Parts::default()
    });
    assert_at(&lines[0], 0, 0.0);
    assert_at(&lines[1], 0, 20.0);
    assert_eq!(texts(&lines[2..3])[0][..2], *"1.");
    assert_at(&lines[2], 0, 0.0);
    assert_at(&lines[2], 2, 20.0);
    assert_at(&lines[3], 0, 20.0);
    assert_at(&lines[4], 0, 15.0);
    assert_at(&lines[5], 0, 30.0);
}

/// A paragraph taken off its list with `w:numId w:val="0"` keeps a hanging in
/// characters as its own.
#[test]
fn a_paragraph_off_its_list_hangs_by_its_characters() {
    let numbering = list(1, "") + &instances(&[1]);
    let starts = |number: &str| {
        let properties =
            format!(r#"{number}<w:ind w:left="210" w:hanging="210" w:hangingChars="100"/>"#);
        lines(Parts {
            body: &paragraph(&properties, &"あ".repeat(60)),
            numbering: &numbering,
            ..Parts::default()
        })
        .iter()
        .map(|line| line[0].1)
        .collect::<Vec<_>>()
    };
    let plain = starts("");
    assert_eq!(plain.len(), 2, "{plain:?}");
    assert!((plain[1] - plain[0] - 10.0).abs() < 0.1, "{plain:?}");
    assert_eq!(starts(&item(0)), plain);
}

/// A balanced space is half an em wide beside a symbol its hint sets in the
/// East Asian face, and takes the tracking of an East Asian character.
#[test]
fn a_space_widens_beside_a_hinted_symbol() {
    let space = |fonts: &str, symbol: &str, spacing: i32| {
        let run = |text: &str| {
            format!(
                r#"<w:p><w:r><w:rPr><w:rFonts w:ascii="Century" w:hAnsi="Century" {fonts}/><w:spacing w:val="{spacing}"/></w:rPr><w:t>{text}</w:t></w:r></w:p>"#
            )
        };
        let body = run(&format!("{symbol}{symbol}")) + &run(&format!("{symbol} {symbol}"));
        let lines = lines(Parts {
            body: &body,
            compat: BALANCED,
            ..Parts::default()
        });
        lines[1][1].1 - lines[0][1].1
    };
    let hinted = space(r#"w:hint="eastAsia""#, "◯", 0);
    assert!((hinted - 5.0).abs() < 0.05, "{hinted}");
    let unhinted = space("", "◯", 0);
    assert!((unhinted - 5.0).abs() > 1.0, "{unhinted}");
    let tracked = space("", "国", -20);
    assert!((tracked - 3.0).abs() < 0.05, "{tracked}");
}

/// `w:charSpace` widens each character in a cell; only `snapToChars` gives it
/// cells of its own. The run's tracking counts once, as in the body: Word for
/// Mac 16.118 sets 10pt text with 2pt and -0.5pt 11.5pt apart in both.
#[test]
fn a_character_grid_widens_text_in_table_cells() {
    let cell = r#"<w:tbl><w:tblPr><w:tblW w:w="4000" w:type="dxa"/><w:tblLayout w:type="fixed"/></w:tblPr><w:tblGrid><w:gridCol w:w="4000"/></w:tblGrid><w:tr><w:tc><w:tcPr><w:tcW w:w="4000" w:type="dxa"/></w:tcPr><w:p><w:r><w:rPr><w:spacing w:val="-10"/></w:rPr><w:t>あああ</w:t></w:r></w:p></w:tc></w:tr></w:tbl><w:p/>"#;
    let lines = lines(Parts {
        body: cell,
        grid: r#"<w:docGrid w:type="linesAndChars" w:linePitch="360" w:charSpace="8192"/>"#,
        ..Parts::default()
    });
    let pitch = lines[0][1].1 - lines[0][0].1;
    assert!((pitch - 11.5).abs() < 0.2, "{pitch}");
}

/// The characters keep their size and spread over the guide's width; the
/// text after the field starts at its end.
#[test]
fn an_eq_distributed_label_spreads_over_its_guide() {
    let field = |guide: &str| {
        format!(
            r#"<w:p><w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText xml:space="preserve">eq \o\ad(あいう,{guide})</w:instrText></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r><w:r><w:t>え</w:t></w:r></w:p>"#
        )
    };
    let fields = field("　　　　") + &field(" ");
    let cell = format!(
        r#"<w:tbl><w:tblPr><w:tblW w:w="4000" w:type="dxa"/><w:tblLayout w:type="fixed"/></w:tblPr><w:tblGrid><w:gridCol w:w="4000"/></w:tblGrid><w:tr><w:tc><w:tcPr><w:tcW w:w="4000" w:type="dxa"/></w:tcPr>{fields}</w:tc></w:tr></w:tbl>"#
    );
    let lines = lines(Parts {
        body: &(fields + &cell + "<w:p/>"),
        ..Parts::default()
    });
    assert_eq!(texts(&lines), ["あいうえ"; 4]);
    for (index, line) in lines.iter().enumerate() {
        let expected = [[0.0, 15.0, 30.0, 40.0], [0.0, 10.0, 20.0, 30.0]][index % 2];
        for (character, offset) in line.iter().zip(expected) {
            let moved = character.1 - line[0].1;
            assert!(
                (moved - offset).abs() < 0.3,
                "line {index}: {moved} {offset}"
            );
        }
    }
}

/// Both strings stand on the line's baseline at their own size, in a box as
/// wide as the wider one, in the body and in a cell.
#[test]
fn an_eq_overstrike_draws_both_strings() {
    let field = |align: &str, text: &str, over: &str| {
        format!(
            r#"<w:p><w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText xml:space="preserve">eq \o\{align}({text},{over})</w:instrText></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r><w:r><w:t>う</w:t></w:r></w:p>"#
        )
    };
    let fields: String = ["ad", "al", "ac", "ar"]
        .iter()
        .map(|align| field(align, "あい", "かきくけ"))
        .chain([field("ad", "かきくけ", "あい"), field("ad", "あ", "かき")])
        .collect();
    let lines = lines(Parts {
        body: &(fields.clone() + &unstyled_table(&fields) + "<w:p/>"),
        ..Parts::default()
    });
    assert_eq!(lines.len(), 12, "{:?}", texts(&lines));
    let expected: [&[(&str, f64)]; 6] = [
        &[("あ", 0.0), ("い", 30.0)],
        &[("あ", 0.0), ("い", 10.0)],
        &[("あ", 10.0), ("い", 20.0)],
        &[("あ", 20.0), ("い", 30.0)],
        &[("あ", 0.0), ("い", 30.0)],
        &[("あ", 0.0)],
    ];
    for (index, line) in lines.iter().enumerate() {
        let over: &[(&str, f64)] = &[("か", 0.0), ("き", 10.0), ("く", 20.0), ("け", 30.0)];
        let over = if index % 6 == 5 { &over[..2] } else { over };
        let end = [("う", 10.0 * over.len() as f64)];
        let drawn = expected[index % 6].iter().chain(over).chain(&end);
        assert_eq!(line.len(), drawn.clone().count(), "line {index}: {line:?}");
        let left = line[0].1;
        for (character, offset) in drawn {
            let (_, x) = line.iter().find(|(text, _)| text == character).unwrap();
            assert!(
                (x - left - offset).abs() < 0.3,
                "line {index} {character}: {} {offset}",
                x - left
            );
        }
    }
}

#[test]
fn an_eq_overstrike_spaces_both_strings_on_a_character_grid() {
    let field = |align: &str| {
        format!(
            r#"<w:p><w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText xml:space="preserve">eq \o\{align}(あい,かきくけ)</w:instrText></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r></w:p>"#
        )
    };
    let lines = lines(Parts {
        body: &(field("ad") + &field("ar")),
        grid: r#"<w:docGrid w:type="linesAndChars" w:linePitch="360" w:charSpace="8192"/>"#,
        ..Parts::default()
    });
    for (line, base) in lines.iter().zip([[0.0, 36.0], [24.0, 36.0]]) {
        let left = line[0].1;
        let expected = ["か", "き", "く", "け"]
            .into_iter()
            .zip([0.0, 12.0, 24.0, 36.0]);
        for (character, offset) in expected.chain(["あ", "い"].into_iter().zip(base)) {
            let (_, x) = line.iter().find(|(text, _)| text == character).unwrap();
            assert!(
                (x - left - offset).abs() < 0.3,
                "{character} {offset}: {line:?}"
            );
        }
    }
}

fn unstyled_table(paragraphs: &str) -> String {
    format!(
        r#"<w:tbl><w:tblPr><w:tblW w:w="4000" w:type="dxa"/><w:tblLayout w:type="fixed"/></w:tblPr><w:tblGrid><w:gridCol w:w="4000"/></w:tblGrid><w:tr><w:tc><w:tcPr><w:tcW w:w="4000" w:type="dxa"/></w:tcPr>{paragraphs}</w:tc></w:tr></w:tbl>"#
    )
}

/// Word for Mac 16.118 fills a `w:tcFitText` cell to a point short of its text
/// width, 80pt here, by gaps in place of the character spacing. Its gaps are
/// whole twips, 6.6pt here; the 6.625pt that are left are close enough.
#[test]
fn a_fitted_cell_ends_a_point_short_of_its_text_width() {
    let cell = r#"<w:tbl><w:tblPr><w:tblW w:w="1800" w:type="dxa"/><w:tblLayout w:type="fixed"/><w:tblCellMar><w:left w:w="100" w:type="dxa"/><w:right w:w="100" w:type="dxa"/></w:tblCellMar></w:tblPr><w:tblGrid><w:gridCol w:w="1800"/></w:tblGrid><w:tr><w:tc><w:tcPr><w:tcW w:w="1800" w:type="dxa"/><w:noWrap/><w:tcFitText/></w:tcPr><w:p><w:r><w:rPr><w:spacing w:val="200"/><w:sz w:val="21"/></w:rPr><w:t>あいうえ</w:t></w:r><w:r><w:rPr><w:sz w:val="21"/></w:rPr><w:t>お</w:t></w:r></w:p></w:tc></w:tr></w:tbl><w:p/>"#;
    let lines = lines(Parts {
        body: cell,
        ..Parts::default()
    });
    let first = lines[0][0].1;
    let offsets: Vec<f64> = lines[0].iter().map(|(_, x)| x - first).collect();
    for (offset, expected) in offsets.iter().zip([0.0, 17.1, 34.2, 51.3, 68.4]) {
        assert!((offset - expected).abs() < 0.11, "{offsets:?}");
    }
}

/// Vertical cell text of Word for Mac 16.118 keeps its character spacing and is
/// aligned along the height of the cell.
#[test]
fn vertical_cell_text_is_spaced_and_aligned_down_its_cell() {
    let baselines = |spacing: u32, alignment: &str| {
        let body = format!(
            r#"<w:tbl><w:tblPr><w:tblW w:w="600" w:type="dxa"/><w:tblLayout w:type="fixed"/></w:tblPr><w:tblGrid><w:gridCol w:w="600"/></w:tblGrid><w:tr><w:trPr><w:trHeight w:val="1200" w:hRule="exact"/></w:trPr><w:tc><w:tcPr><w:tcW w:w="600" w:type="dxa"/><w:textDirection w:val="tbRlV"/></w:tcPr><w:p><w:pPr><w:spacing w:line="200" w:lineRule="exact"/><w:jc w:val="{alignment}"/></w:pPr><w:r><w:rPr><w:spacing w:val="{spacing}"/><w:sz w:val="20"/></w:rPr><w:t>あい</w:t></w:r></w:p></w:tc></w:tr></w:tbl><w:p/>"#
        );
        let lines = placed_lines(Parts {
            body: &body,
            ..Parts::default()
        });
        [lines[0].0, lines[1].0]
    };
    let [first, second] = baselines(0, "left");
    let [spaced, below] = baselines(40, "left");
    assert!((first - spaced).abs() < 0.01);
    assert!((below - second - 2.0).abs() < 0.01, "{second} {below}");
    // The font's vertical origin is .88 em down, its ascent 1.16 em. The page
    // margin leaves the cell at the top of the body.
    let top = placed_lines(Parts {
        body: r#"<w:p><w:pPr><w:spacing w:line="200" w:lineRule="exact"/></w:pPr><w:r><w:t>1</w:t></w:r></w:p>"#,
        ..Parts::default()
    })[0]
        .0
        - 8.0;
    assert!((first - top - 8.8).abs() < 0.1, "{first} {top}");
    // 60pt less two characters of 12pt leave 36pt.
    for (alignment, offset) in [("center", 18.0), ("right", 36.0)] {
        let [moved, _] = baselines(40, alignment);
        assert!(
            (moved - spaced - offset).abs() < 0.01,
            "{alignment} {moved} {spaced}"
        );
    }
}

#[test]
fn latin_pairs_are_kerned_in_table_cells_as_in_the_body() {
    let text = r#"<w:p><w:r><w:rPr><w:rFonts w:ascii="Noto Sans JP" w:hAnsi="Noto Sans JP"/></w:rPr><w:t>AVAVAV</w:t></w:r></w:p>"#;
    let lines = lines(Parts {
        body: &(text.to_string() + &unstyled_table(text) + "<w:p/>"),
        ..Parts::default()
    });
    assert_eq!(texts(&lines), ["AVAVAV"; 2]);
    let width = |line: &Line| line[5].1 - line[0].1;
    let (body, cell) = (width(&lines[0]), width(&lines[1]));
    assert!((body - cell).abs() < 0.05, "{body} {cell}");
}

/// Without a table style or any declared cell margin, text starts half a point
/// inside the cell.
#[test]
fn a_cell_without_declared_margins_is_inset_half_a_point() {
    let lines = lines(Parts {
        body: &(unstyled_table(&paragraph("", "あ")) + "<w:p/>"),
        compat: &mode(15),
        ..Parts::default()
    });
    assert_at(&lines[0], 0, 0.5);
}

const COMPRESSED: &str = r#"<w:characterSpacingControl w:val="compressPunctuation"/>"#;

fn mode(mode: u32) -> String {
    format!(
        r#"<w:compatSetting w:name="compatibilityMode" w:uri="http://schemas.microsoft.com/office/word" w:val="{mode}"/>"#
    )
}

/// Properties that leave `width` points for the text.
fn width(width: f64) -> String {
    format!(
        r#"<w:ind w:right="{}"/>"#,
        ((TEXT_WIDTH - width) * 20.0).round()
    )
}

/// A 200pt wide text box without insets.
fn text_box(content: &str) -> String {
    format!(
        r#"<w:p><w:r><w:pict><v:shape xmlns:v="urn:schemas-microsoft-com:vml" style="width:200pt;height:50pt" stroked="f"><v:textbox inset="0,0,0,0"><w:txbxContent>{content}</w:txbxContent></v:textbox></v:shape></w:pict></w:r></w:p>"#
    )
}

#[test]
fn the_default_tab_stops_of_the_document_reach_table_cells() {
    let tabbed = "<w:p><w:r><w:t>あ</w:t><w:tab/><w:t>い</w:t></w:r></w:p>";
    let lines = lines(Parts {
        body: &(tabbed.to_string() + &unstyled_table(tabbed) + "<w:p/>"),
        settings: r#"<w:defaultTabStop w:val="1000"/>"#,
        ..Parts::default()
    });
    assert_eq!(lines.len(), 2);
    for line in &lines {
        let second = line.iter().find(|(text, _)| text == "い").unwrap().1;
        assert!((second - line[0].1 - 50.0).abs() < 0.3, "{line:?}");
    }
}

/// The space Word for Mac leaves between Japanese and Latin text is there in a
/// text box too.
#[test]
fn text_box_text_is_spaced_as_the_body() {
    let boxed = text_box(&paragraph("", "201あ"));
    let lines = lines(Parts {
        body: &boxed,
        ..Parts::default()
    });
    assert_eq!(texts(&lines), ["201あ"]);
    let gap = lines[0][3].1 - lines[0][2].1;
    assert!((gap - 7.5).abs() < 0.3, "{gap}");
}

#[test]
fn roman_numeral_characters_take_no_auto_space() {
    let lines = lines(Parts {
        body: &paragraph("", "あⅣあ"),
        ..Parts::default()
    });
    assert_at(&lines[0], 1, 10.0);
    assert_at(&lines[0], 2, 20.0);
}

/// The character spacing after a paragraph's last character counts when its
/// line is fitted.
#[test]
fn tracking_after_the_last_character_has_to_fit() {
    let fitted = |spacing: i32, points: f64| {
        let text = "あ".repeat(20);
        let lines = lines(Parts {
            body: &format!(
                r#"<w:p><w:pPr>{}</w:pPr><w:r><w:rPr><w:spacing w:val="{spacing}"/></w:rPr><w:t>{text}</w:t></w:r></w:p>"#,
                width(points)
            ),
            compat: &mode(15),
            ..Parts::default()
        });
        lines[0].len()
    };
    assert_eq!((fitted(-20, 180.0), fitted(-20, 179.5)), (20, 19));
    assert_eq!((fitted(20, 220.0), fitted(20, 219.0)), (20, 19));
}

/// Up to Word 2010 layout a ragged line whose final mark hangs is fitted as a
/// justified one: the tab gives up the mark's width.
#[test]
fn a_tab_closes_for_the_final_mark_of_a_ragged_line() {
    let text = format!("{}、{}", "あ".repeat(16), "う".repeat(15));
    let lines = |compatibility: u32| {
        lines(Parts {
            body: &format!(
                r#"<w:p><w:pPr><w:tabs><w:tab w:val="left" w:pos="800"/></w:tabs>{}<w:jc w:val="left"/></w:pPr><w:r><w:t>い</w:t></w:r><w:r><w:tab/></w:r><w:r><w:t>{text}</w:t></w:r></w:p>"#,
                width(205.0)
            ),
            normal: JAPANESE,
            compat: &mode(compatibility),
            ..Parts::default()
        })
    };
    let legacy = lines(14);
    assert_eq!(legacy[0].len(), 18);
    assert_at(&legacy[0], 1, 30.0);
    assert_at(&legacy[0], 17, 195.0);
    assert_eq!(lines(15)[0].len(), 16);
}

/// A mark that overflows by more than the half that may hang takes the rest
/// from the punctuation inside a ragged line.
#[test]
fn punctuation_of_a_ragged_line_narrows_for_its_final_mark() {
    let mut text: Vec<char> = "あ".repeat(35).chars().collect();
    for index in [5, 12, 19] {
        text[index] = '、';
    }
    let text: String = text.into_iter().collect();
    let lines = lines(Parts {
        body: &paragraph(&(width(192.0) + r#"<w:jc w:val="left"/>"#), &text),
        settings: COMPRESSED,
        normal: JAPANESE,
        compat: &mode(14),
        ..Parts::default()
    });
    assert_eq!(lines[0].len(), 20);
    assert_at(&lines[0], 6, 56.0);
    assert_at(&lines[0], 13, 122.0);
    assert_at(&lines[0], 19, 182.0);
}

/// With balanced spaces the first space after a tab or a line break is half an
/// em, as the one that opens a paragraph.
#[test]
fn a_space_after_a_tab_or_a_break_is_half_an_em() {
    let run = |content: &str| {
        format!(
            r#"<w:p><w:r><w:rPr><w:rFonts w:ascii="Century" w:hAnsi="Century"/></w:rPr>{content}</w:r></w:p>"#
        )
    };
    let body = run(r#"<w:tab/><w:t xml:space="preserve"> あ</w:t>"#)
        + &run(r#"<w:t>い</w:t><w:br/><w:t xml:space="preserve"> a</w:t>"#);
    let lines = lines(Parts {
        body: &body,
        compat: BALANCED,
        ..Parts::default()
    });
    assert_eq!(texts(&lines), ["あ", "い", "a"]);
    assert_at(&lines[0], 0, 41.0);
    assert_at(&lines[2], 0, 5.0);
}

/// Without punctuation compression a final mark hangs whole, but from Word 2013
/// layout it stays inside when half of the line's auto spaces make room for it.
#[test]
fn a_final_mark_stays_inside_when_the_auto_spaces_make_room() {
    let text = format!("ああああ1ああ1あああああああ、{}", "い".repeat(20));
    let end = |compatibility: u32, overflow: f64| {
        let lines = lines(Parts {
            body: &paragraph(
                &(width(160.0 - overflow) + r#"<w:jc w:val="both"/>"#),
                &text,
            ),
            settings: r#"<w:characterSpacingControl w:val="doNotCompress"/>"#,
            normal: JAPANESE,
            compat: &mode(compatibility),
            ..Parts::default()
        });
        let (mark, x) = lines[0].last().unwrap();
        assert_eq!(mark, "、");
        (x - MARGIN).round()
    };
    assert_eq!(
        (end(15, 4.0), end(15, 7.0), end(14, 4.0)),
        (146.0, 153.0, 156.0)
    );
}

fn decimal_tab(alignment: &str) -> String {
    format!(r#"<w:tabs><w:tab w:val="decimal" w:pos="1200"/></w:tabs><w:jc w:val="{alignment}"/>"#)
}

/// A cell whose paragraph has one decimal stop is aligned on it without a tab.
/// The character after the number stands at the stop, behind the auto space.
#[test]
fn a_cell_aligns_its_text_on_its_only_decimal_stop() {
    for (text, alignment, first) in [
        ("123あ", "left", 42.5),
        ("12.5", "left", 50.0),
        ("(12)", "left", 45.0),
        ("１２あ", "left", 40.0),
        ("あ", "left", 50.0),
        ("12345678901234", "left", 0.0),
    ] {
        let cell = unstyled_table(&paragraph(&decimal_tab(alignment), text));
        let lines = lines(Parts {
            body: &(cell + "<w:p/>"),
            compat: &mode(15),
            ..Parts::default()
        });
        assert_at(&lines[0], 0, first + 0.5);
    }
}

#[test]
fn a_decimal_tab_ends_at_the_character_after_the_number() {
    let tabbed = format!(
        "<w:p><w:pPr>{}</w:pPr><w:r><w:tab/><w:t>123あ</w:t></w:r></w:p>",
        decimal_tab("left")
    );
    let lines = lines(Parts {
        body: &tabbed,
        ..Parts::default()
    });
    assert_at(&lines[0], 0, 42.5);
    assert_at(&lines[0], 3, 60.0);
}

#[test]
fn text_box_characters_take_the_pitch_of_the_section_grid() {
    let lines = lines(Parts {
        body: &text_box(&paragraph("", "ああああ")),
        grid: r#"<w:docGrid w:type="linesAndChars" w:linePitch="360" w:charSpace="-2048"/>"#,
        ..Parts::default()
    });
    let advance = lines[0][3].1 - lines[0][0].1;
    assert!((advance - 28.5).abs() < 0.1, "{advance}");
}

#[test]
fn the_spaces_that_end_a_justified_line_do_not_grow() {
    let lines = lines(Parts {
        body: &paragraph(
            &(width(60.0) + r#"<w:jc w:val="both"/>"#),
            "aaaa aaaa  aaaaaaaaaa",
        ),
        ..Parts::default()
    });
    assert_eq!(texts(&lines), ["aaaaaaaa", "aaaaaaaaaa"]);
    assert_at(&lines[0], 7, 55.0);
}
