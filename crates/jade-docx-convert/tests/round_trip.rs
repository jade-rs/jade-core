//! What a document says about its headings and sections survives each format.

use jade_docx_convert::flow::*;
use jade_docx_convert::{html, odt, read_docx, rtf, write_docx, FlowDocument};

fn paragraph(kind: ParagraphKind, text: &str, bold: bool) -> Paragraph {
    let mut paragraph = Paragraph {
        kind,
        ..Paragraph::default()
    };
    let format = CharFormat {
        bold,
        ..CharFormat::default()
    };
    paragraph.push_text(text, &format);
    paragraph
}

fn section(blocks: Vec<Paragraph>) -> FlowSection {
    FlowSection {
        blocks: blocks.into_iter().map(Block::Paragraph).collect(),
        ..FlowSection::default()
    }
}

#[test]
fn styles_add_no_weight_slant_or_alignment() {
    let document = FlowDocument {
        sections: vec![section(vec![
            paragraph(ParagraphKind::Title, "題名", false),
            paragraph(ParagraphKind::Heading(1), "見出し", false),
            paragraph(ParagraphKind::Heading(2), "太い見出し", true),
            paragraph(ParagraphKind::Quote, "引用", false),
        ])],
        ..FlowDocument::default()
    };
    let html = html::write_html(&document);
    for (format, read) in [
        ("docx", read_docx(&write_docx(&document).unwrap()).unwrap()),
        (
            "odt",
            odt::read_odt(&odt::write_odt(&document).unwrap()).unwrap(),
        ),
        (
            "rtf",
            rtf::read_rtf(rtf::write_rtf(&document).as_bytes()).unwrap(),
        ),
        ("html", html::read_html(html.as_bytes(), &|_| None)),
    ] {
        let paragraphs = read.paragraphs();
        assert_eq!(paragraphs.len(), 4, "{format}");
        for (read, written) in paragraphs.iter().zip(document.paragraphs()) {
            assert_eq!(read.kind, written.kind, "{format}");
            assert_eq!(read.alignment, None, "{format} {}", read.text());
            let formats = |paragraph: &Paragraph| -> Vec<(bool, bool)> {
                paragraph
                    .inlines
                    .iter()
                    .map(|inline| match inline {
                        Inline::Text(_, format) => (format.bold, format.italic),
                        other => panic!("{format}: {other:?}"),
                    })
                    .collect()
            };
            assert_eq!(formats(read), formats(written), "{format} {}", read.text());
        }
    }
}

#[test]
fn headings_of_a_page_are_bold_unless_it_says_otherwise() {
    let read = html::read_html(b"<h1>a</h1><h2 style='font-weight: normal'>b</h2>", &|_| {
        None
    });
    let bold: Vec<bool> = read
        .paragraphs()
        .iter()
        .map(|p| matches!(&p.inlines[0], Inline::Text(_, format) if format.bold))
        .collect();
    assert_eq!(bold, [true, false]);
}

#[test]
fn a_section_ends_in_its_last_paragraph() {
    let document = FlowDocument {
        sections: vec![
            section(vec![paragraph(ParagraphKind::Normal, "一", false)]),
            section(vec![paragraph(ParagraphKind::Normal, "二", false)]),
        ],
        ..FlowDocument::default()
    };
    let read = read_docx(&write_docx(&document).unwrap()).unwrap();
    assert_eq!(read.sections.len(), 2);
    let texts: Vec<String> = read.paragraphs().iter().map(|p| p.text()).collect();
    assert_eq!(texts, ["一", "二"]);
}

fn rounds(document: &FlowDocument) -> Vec<(&'static str, FlowDocument)> {
    let page = html::write_html(document);
    vec![
        ("docx", read_docx(&write_docx(document).unwrap()).unwrap()),
        (
            "odt",
            odt::read_odt(&odt::write_odt(document).unwrap()).unwrap(),
        ),
        (
            "rtf",
            rtf::read_rtf(rtf::write_rtf(document).as_bytes()).unwrap(),
        ),
        ("html", html::read_html(page.as_bytes(), &|_| None)),
    ]
}

fn first_format(paragraph: &Paragraph) -> &CharFormat {
    match &paragraph.inlines[0] {
        Inline::Text(_, format) => format,
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_run_keeps_the_font_of_each_script() {
    let fonts = [
        (None, None),
        (Some("Arial"), None),
        (None, Some("MS Mincho")),
        (Some("Arial"), Some("MS Mincho")),
    ];
    let paragraphs = fonts
        .iter()
        .map(|(latin, east_asian)| {
            let mut paragraph = Paragraph::default();
            let format = CharFormat {
                font: latin.map(str::to_string),
                east_asian_font: east_asian.map(str::to_string),
                ..CharFormat::default()
            };
            paragraph.push_text("abc 契約", &format);
            paragraph
        })
        .collect();
    let document = FlowDocument {
        default_font: Some("Century".into()),
        sections: vec![section(paragraphs)],
        ..FlowDocument::default()
    };
    for (name, read) in rounds(&document) {
        for (paragraph, (latin, east_asian)) in read.paragraphs().iter().zip(fonts) {
            let format = first_format(paragraph);
            assert_eq!(paragraph.text(), "abc 契約", "{name}");
            assert_eq!(format.font.as_deref(), latin, "{name}");
            assert_eq!(format.east_asian_font.as_deref(), east_asian, "{name}");
        }
    }
}

#[test]
fn line_spacing_and_keeping_with_the_next_survive() {
    let spacings = [
        LineSpacing::Multiple(259),
        LineSpacing::Exact(300),
        LineSpacing::AtLeast(300),
    ];
    let document = FlowDocument {
        sections: vec![section(
            spacings
                .iter()
                .map(|spacing| Paragraph {
                    line_spacing: Some(*spacing),
                    keep_with_next: true,
                    ..paragraph(ParagraphKind::Normal, "本文", false)
                })
                .collect(),
        )],
        ..FlowDocument::default()
    };
    for (name, read) in rounds(&document) {
        for (paragraph, spacing) in read.paragraphs().iter().zip(spacings) {
            assert_eq!(paragraph.line_spacing, Some(spacing), "{name}");
            assert!(paragraph.keep_with_next, "{name}");
        }
    }
}

/// What a reader resolved is not replaced by what the written style says.
#[test]
fn a_resolved_title_keeps_its_spacing_and_size() {
    let mut title = paragraph(ParagraphKind::Title, "題名", false);
    title.spell_out_defaults(21);
    let document = FlowDocument {
        default_size: Some(21),
        sections: vec![section(vec![title])],
        ..FlowDocument::default()
    };
    for (name, read) in rounds(&document) {
        let title = read.paragraphs()[0].clone();
        assert_eq!(title.space_before, Some(0), "{name}");
        assert_eq!(title.space_after, Some(0), "{name}");
        let size = first_format(&title).size.or(read.default_size);
        assert_eq!(size, Some(21), "{name}");
    }
}

#[test]
fn rtf_fonts_go_to_the_script_they_are_marked_for() {
    let rtf = r"{\rtf1\ansi\deff0{\fonttbl{\f0 Century;}{\f1 Arial;}{\f2 Meiryo;}}{\stylesheet{\fs21 Normal;}}\pard\plain \fs21\hich\af1\dbch\af2\loch\f1 a\par \pard\plain b\par}";
    let read = rtf::read_rtf(rtf.as_bytes()).unwrap();
    let paragraphs = read.paragraphs();
    let format = first_format(paragraphs[0]);
    assert_eq!(format.font.as_deref(), Some("Arial"));
    assert_eq!(format.east_asian_font.as_deref(), Some("Meiryo"));
    assert_eq!((read.default_size, format.size), (Some(21), None));
    // `\plain` is twelve points, not the size of Normal.
    assert_eq!(first_format(paragraphs[1]).size, Some(24));
}

#[test]
fn a_list_paragraph_keeps_its_own_indents() {
    let item = |left, first| Paragraph {
        list: Some(ListItem {
            ordered: true,
            level: 1,
        }),
        indent_left: left,
        indent_first_line: first,
        ..paragraph(ParagraphKind::Normal, "項目", false)
    };
    let items = vec![item(0, 0), item(960, 0), item(960, -480)];
    let document = FlowDocument {
        sections: vec![section(items.clone())],
        ..FlowDocument::default()
    };
    for (name, read) in rounds(&document) {
        // HTML lists are indented by the browser.
        if name == "html" {
            continue;
        }
        for (read, written) in read.paragraphs().iter().zip(&items) {
            let indents = |p: &Paragraph| (p.list, p.indent_left, p.indent_first_line);
            assert_eq!(indents(read), indents(written), "{name}");
        }
    }
}

#[test]
fn a_heading_in_a_list_stays_both() {
    let heading = Paragraph {
        list: Some(ListItem {
            ordered: true,
            level: 0,
        }),
        alignment: Some(Alignment::Justify),
        ..paragraph(ParagraphKind::Heading(2), "第1条", false)
    };
    let document = FlowDocument {
        sections: vec![section(vec![heading.clone()])],
        ..FlowDocument::default()
    };
    for (name, read) in rounds(&document) {
        let paragraphs = read.paragraphs();
        assert_eq!(paragraphs.len(), 1, "{name}");
        assert_eq!(paragraphs[0].list, heading.list, "{name}");
        assert_eq!(paragraphs[0].kind, heading.kind, "{name}");
        assert_eq!(paragraphs[0].alignment, heading.alignment, "{name}");
        assert!(!paragraphs[0].keep_with_next, "{name}");
    }
}

#[test]
fn a_paragraph_in_a_list_item_is_the_item() {
    let page = "<ul><li>\n  <p>one</p>\n  <p>more</p></li><li><div><p>two</p></div></li><li>three</li></ul>";
    let read = html::read_html(page.as_bytes(), &|_| None);
    let items: Vec<(String, bool)> = read
        .paragraphs()
        .iter()
        .map(|paragraph| (paragraph.text(), paragraph.list.is_some()))
        .collect();
    let expected = [
        ("one", true),
        ("more", false),
        ("two", true),
        ("three", true),
    ];
    assert_eq!(items, expected.map(|(text, list)| (text.to_string(), list)));
}

#[test]
fn a_header_row_is_bold_only_where_its_runs_are() {
    let cell = |bold| Cell {
        blocks: vec![Block::Paragraph(paragraph(
            ParagraphKind::Normal,
            "氏名",
            bold,
        ))],
        shading: Some("D9E2F3".into()),
        ..Cell::default()
    };
    let table = Table {
        rows: vec![Row {
            cells: vec![cell(false), cell(true)],
            header: true,
        }],
        ..Table::default()
    };
    let document = FlowDocument {
        sections: vec![FlowSection {
            blocks: vec![Block::Table(table)],
            ..FlowSection::default()
        }],
        ..FlowDocument::default()
    };
    for (name, read) in rounds(&document) {
        let bold: Vec<bool> = read
            .paragraphs()
            .iter()
            .take(2)
            .map(|paragraph| first_format(paragraph).bold)
            .collect();
        assert_eq!(bold, [false, true], "{name}");
        assert_eq!(first_format(read.paragraphs()[0]).shading, None, "{name}");
    }
}

#[test]
fn the_background_of_a_paragraph_is_not_its_texts() {
    let mut shaded = Paragraph {
        shading: Some("D9EAD3".into()),
        ..Paragraph::default()
    };
    shaded.push_text("本文", &CharFormat::default());
    let link = CharFormat {
        underline: true,
        link: Some("https://example.com/".into()),
        ..CharFormat::default()
    };
    shaded.push_text("link", &link);
    let document = FlowDocument {
        sections: vec![section(vec![shaded])],
        ..FlowDocument::default()
    };
    for (name, read) in rounds(&document) {
        let paragraphs = read.paragraphs();
        assert_eq!(paragraphs[0].shading.as_deref(), Some("D9EAD3"), "{name}");
        assert_eq!(first_format(paragraphs[0]).shading, None, "{name}");
        match &paragraphs[0].inlines[1] {
            Inline::Text(_, format) => assert!(format.underline, "{name}"),
            other => panic!("{other:?}"),
        }
    }
}

/// Word takes nothing from an RTF style: what a paragraph leaves out is zero.
#[test]
fn rtf_headings_say_their_spacing_themselves() {
    let bare = r"{\rtf1{\stylesheet{\s1\sb240\sa60 heading 1;}}\pard\plain\s1 a\par}";
    let read = rtf::read_rtf(bare.as_bytes()).unwrap();
    let spacing = |p: &Paragraph| (p.space_before, p.space_after);
    assert_eq!(spacing(read.paragraphs()[0]), (Some(0), Some(0)));

    let document = FlowDocument {
        sections: vec![section(vec![paragraph(
            ParagraphKind::Heading(1),
            "見出し",
            false,
        )])],
        ..FlowDocument::default()
    };
    let read = rtf::read_rtf(rtf::write_rtf(&document).as_bytes()).unwrap();
    assert_eq!(spacing(read.paragraphs()[0]), (Some(240), Some(60)));
}
