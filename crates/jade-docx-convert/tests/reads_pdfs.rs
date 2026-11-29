//! PDFs LibreOffice wrote from the repository's .docx fixtures
//! (`soffice --headless --convert-to pdf`), opened as documents: the text in
//! reading order with its list markers taken off, paragraphs with their
//! indents, headings, tables from their rules with merged cells, and
//! pictures.

#![cfg(feature = "pdf")]

use jade_docx_convert::flow::*;

fn read(name: &str) -> FlowDocument {
    let bytes = std::fs::read(format!(
        "{}/tests/fixtures/{name}.pdf",
        env!("CARGO_MANIFEST_DIR")
    ))
    .unwrap();
    jade_docx_convert::pdf::read_pdf(&bytes).unwrap()
}

fn source(name: &str) -> FlowDocument {
    let bytes = std::fs::read(format!(
        "{}/../../public/fixtures/{name}.docx",
        env!("CARGO_MANIFEST_DIR")
    ))
    .unwrap();
    jade_docx_convert::read_docx(&bytes).unwrap()
}

/// How much of `expected` comes back in order in `read`: the longest
/// common subsequence of their characters, white space aside.
fn kept(read: &str, expected: &str) -> f64 {
    let a: Vec<char> = read.chars().filter(|ch| !ch.is_whitespace()).collect();
    let b: Vec<char> = expected.chars().filter(|ch| !ch.is_whitespace()).collect();
    let mut row = vec![0usize; b.len() + 1];
    for x in &a {
        let mut diagonal = 0;
        for (j, y) in b.iter().enumerate() {
            let above = row[j + 1];
            row[j + 1] = if x == y {
                diagonal + 1
            } else {
                above.max(row[j])
            };
            diagonal = above;
        }
    }
    row[b.len()] as f64 / b.len().max(1) as f64
}

#[test]
fn the_text_comes_back_in_reading_order() {
    for name in ["contract", "header-footer-sections", "image-inline"] {
        let ratio = kept(&read(name).plain_text(), &source(name).plain_text());
        assert!(ratio > 0.97, "{name}: {ratio}");
    }
}

#[test]
fn paragraphs_lists_and_indents_are_worked_out() {
    let document = read("contract");
    let paragraphs = document.paragraphs();
    // The first paragraph's two lines are one paragraph, indented as it was.
    assert!(paragraphs[0].text().starts_with("秘密保持契約書"));
    assert!(paragraphs[0].text().contains("あｓだｓだｓだｓ"));
    assert!(paragraphs[0].indent_left > 2000);
    // Its numbered items are a list, the numbers taken off.
    let items: Vec<&&Paragraph> = paragraphs
        .iter()
        .filter(|paragraph| paragraph.list.is_some())
        .collect();
    assert!(items.len() >= 10);
    assert!(items.iter().all(|item| !item.text().starts_with('(')));
    assert_eq!(items[0].text(), "開示を受けたときに既に保有していた情報");
}

#[test]
fn headings_are_found_by_their_size() {
    let document = read("toc");
    let headings = document
        .paragraphs()
        .iter()
        .filter(|paragraph| matches!(paragraph.kind, ParagraphKind::Heading(_)))
        .count();
    assert!(headings >= 3);
}

#[test]
fn ruled_tables_come_back_with_their_spans() {
    let document = read("table3x2merged");
    let table = document
        .blocks()
        .find_map(|block| match block {
            Block::Table(table) => Some(table),
            _ => None,
        })
        .expect("the table");
    let expected = source("table3x2merged");
    let expected = expected
        .blocks()
        .find_map(|block| match block {
            Block::Table(table) => Some(table.clone()),
            _ => None,
        })
        .unwrap();
    assert_eq!(table.rows.len(), expected.rows.len());
    for (row, expected) in table.rows.iter().zip(&expected.rows) {
        let spans: Vec<u32> = row.cells.iter().map(|cell| cell.span).collect();
        let expected: Vec<u32> = expected.cells.iter().map(|cell| cell.span).collect();
        assert_eq!(spans, expected);
    }
    let cell_fonts = table
        .rows
        .iter()
        .flat_map(|row| &row.cells)
        .flat_map(|cell| &cell.blocks)
        .filter_map(|block| match block {
            Block::Paragraph(paragraph) => Some(&paragraph.inlines),
            _ => None,
        })
        .flatten()
        .filter_map(|inline| match inline {
            Inline::Text(_, format) => Some(format.font.as_deref()),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert!(!cell_fonts.is_empty());
    assert!(cell_fonts
        .iter()
        .all(|font| *font == Some("TsukuBRdGothic")));
    assert!(
        words(&FlowDocument::single(vec![Block::Table(table.clone())]).plain_text())
            .contains(&"Hello".to_string())
    );
}

fn words(text: &str) -> Vec<String> {
    text.split_whitespace().map(str::to_string).collect()
}

#[test]
fn pictures_come_back() {
    let document = read("image-inline");
    let images = document
        .paragraphs()
        .iter()
        .flat_map(|paragraph| paragraph.inlines.iter())
        .filter(|inline| matches!(inline, Inline::Image(_)))
        .count();
    assert_eq!(images, 1);
    // The document converts to a .docx that reads again.
    let docx = jade_docx_convert::write_docx(&document).unwrap();
    assert!(jade_docx_convert::read_docx(&docx).is_ok());
}

#[test]
fn highly_compressible_rgb_images_keep_the_full_raster() {
    let document = read("highly-compressible-rgb-image");
    let pictures = document
        .paragraphs()
        .into_iter()
        .flat_map(|paragraph| &paragraph.inlines)
        .filter_map(|inline| match inline {
            Inline::Image(image) => Some(image),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(pictures.len(), 1);
    assert_eq!(pictures[0].format, ImageFormat::Png);
    assert_eq!(
        ImageFormat::pixel_size(&pictures[0].data),
        Some((816, 1056))
    );
}

#[test]
fn a_file_that_is_not_a_pdf_is_refused() {
    assert!(jade_docx_convert::pdf::read_pdf(b"%PDF-1.4 garbage").is_err());
}

#[test]
fn mixed_pdf_keeps_vertical_column_order_and_horizontal_pages() {
    use lopdf::{dictionary, Document, Object, Stream};

    let mut pdf = Document::with_version("1.7");
    let pages = pdf.new_object_id();
    let cmap = pdf.add_object(Stream::new(
        dictionary! {},
        b"1 begincodespacerange\n<00> <FF>\nendcodespacerange\n\
          6 beginbfchar\n<41> <3042>\n<42> <3044>\n<43> <3046>\n\
          <44> <3048>\n<45> <304A>\n<46> <304B>\nendbfchar"
            .to_vec(),
    ));
    let japanese = pdf.add_object(dictionary! {
        "Type" => "Font", "Subtype" => "Type1", "BaseFont" => "Courier",
        "Encoding" => "WinAnsiEncoding", "ToUnicode" => cmap,
    });
    let latin = pdf.add_object(dictionary! {
        "Type" => "Font", "Subtype" => "Type1", "BaseFont" => "Helvetica",
    });
    let mut kids = Vec::new();
    for content in [
        "BT /F 12 Tf 210 310 Td (D) Tj 0 -12 Td (E) Tj 0 -12 Td (F) Tj ET\n\
         BT /F 12 Tf 232 322 Td (A) Tj 0 -12 Td (B) Tj 0 -12 Td (C) Tj ET\n\
         BT /L 12 Tf 40 368 Td (before:) Tj ET\n\
         BT /L 12 Tf 82 368 Td (BASE) Tj ET\n\
         BT /L 8 Tf 82 383 Td (ABC) Tj ET\n\
         BT /L 12 Tf 106 368 Td (tail) Tj ET\n\
         BT /L 12 Tf 40 24 Td (Vertical footer) Tj ET",
        "BT /F 12 Tf 42 322 Td (A) Tj 12 0 Td (B) Tj 12 0 Td (C) Tj ET\n\
         BT /F 12 Tf 42 308 Td (D) Tj 12 0 Td (E) Tj 12 0 Td (F) Tj ET\n\
         BT /F 12 Tf 42 294 Td (A) Tj 12 0 Td (B) Tj 12 0 Td (C) Tj ET",
    ] {
        let content = pdf.add_object(Stream::new(dictionary! {}, content.as_bytes().to_vec()));
        let page = pdf.add_object(dictionary! {
            "Type" => "Page", "Parent" => pages, "Contents" => content,
            "Resources" => dictionary! {"Font" => dictionary! {"F" => japanese, "L" => latin}},
        });
        kids.push(Object::Reference(page));
    }
    pdf.objects.insert(
        pages,
        dictionary! {
            "Type" => "Pages", "Kids" => kids, "Count" => 2,
            "MediaBox" => vec![0.into(), 0.into(), 300.into(), 400.into()],
        }
        .into(),
    );
    let catalog = pdf.add_object(dictionary! {"Type" => "Catalog", "Pages" => pages});
    pdf.trailer.set("Root", catalog);
    let mut bytes = Vec::new();
    pdf.save_to(&mut bytes).unwrap();

    let flow = jade_docx_convert::pdf::read_pdf(&bytes).unwrap();
    let docx = jade_docx_convert::write_docx(&flow).unwrap();
    let read = jade_docx_convert::read_docx(&docx).unwrap();
    let [vertical, horizontal] = read.sections.as_slice() else {
        panic!("expected one vertical and one horizontal section");
    };
    assert_eq!(vertical.text_direction, Some(TextDirection::TbRl));
    assert_eq!(horizontal.text_direction, None);
    assert_eq!((vertical.page.width, vertical.page.height), (6000, 8000));
    assert_eq!(
        (horizontal.page.width, horizontal.page.height),
        (6000, 8000)
    );
    assert_eq!(vertical.blocks.len(), 2);
    let [Block::Paragraph(right), Block::Paragraph(left)] = vertical.blocks.as_slice() else {
        panic!("expected two editable columns");
    };
    assert_eq!(right.text(), "あいう");
    assert_eq!(left.text(), "えおか");
    assert_eq!(right.space_after, Some(200));
    assert_eq!(left.indent_left, 240);
    let [Block::Paragraph(header)] = vertical.header.as_slice() else {
        panic!("expected the editable vertical page header");
    };
    assert!(matches!(
        header.inlines.iter().find(|inline| matches!(inline, Inline::Ruby(_))),
        Some(Inline::Ruby(ruby))
            if matches!(ruby.base.as_slice(), [Inline::Text(base, _)] if base == "BASE")
            && matches!(ruby.guide.as_slice(), [Inline::Text(guide, _)] if guide == "ABC")
    ));
    assert!(matches!(&vertical.footer[..], [Block::Paragraph(p)] if p.text() == "Vertical footer"));
    for later in [&horizontal.header, &horizontal.footer] {
        assert!(matches!(&later[..], [Block::Paragraph(p)] if p.text().is_empty()));
    }
    let horizontal_text = FlowDocument::single(horizontal.blocks.clone()).plain_text();
    assert_eq!(
        horizontal_text.split_whitespace().collect::<String>(),
        "あいうえおかあいう"
    );
    pdf.get_object_mut(pages)
        .unwrap()
        .as_dict_mut()
        .unwrap()
        .set("Rotate", 90);
    bytes.clear();
    pdf.save_to(&mut bytes).unwrap();
    let rotated = jade_docx_convert::pdf::read_pdf(&bytes).unwrap();
    assert!(rotated
        .sections
        .iter()
        .all(|section| section.text_direction.is_none()));
}

fn account_rows_pdf(
    media_box: [i64; 4],
    inherited_rotation: i64,
    page_rotation: Option<i64>,
    drawing_transform: [i64; 6],
    crop_box: Option<[i64; 4]>,
) -> Vec<u8> {
    use lopdf::{dictionary, Document, Object, Stream};

    let mut document = Document::with_version("1.5");
    let pages = document.new_object_id();
    let font = document.add_object(dictionary! {
        "Type" => "Font",
        "Subtype" => "Type1",
        "BaseFont" => "Courier",
    });
    let [a, b, c, d, e, f] = drawing_transform;
    let mut resources = dictionary! { "Font" => dictionary! { "F1" => font } };
    let mut drawing = format!(
        "q {a} {b} {c} {d} {e} {f} cm BT /F1 13 Tf \
         1 0 0 1 60 532 Tm (Account reference A101) Tj \
         1 0 0 1 60 502 Tm (Account reference B202) Tj \
         1 0 0 1 60 472 Tm (Account reference C303) Tj ET"
    );
    if crop_box.is_some() {
        let image = document.add_object(Stream::new(
            dictionary! {
                "Type" => "XObject",
                "Subtype" => "Image",
                "ColorSpace" => "DeviceRGB",
                "Width" => 2,
                "Height" => 2,
                "BitsPerComponent" => 8,
            },
            vec![0; 12],
        ));
        resources.set("XObject", dictionary! { "I1" => image });
        drawing.push_str(
            " BT /F1 13 Tf 1 0 0 1 20 760 Tm (Production notes) Tj ET \
             q 24 0 0 24 60 770 cm /I1 Do Q \
             20 800 m 200 800 l 200 850 l 20 850 l h S",
        );
    }
    drawing.push_str(" Q");
    let contents = document.add_object(Stream::new(dictionary! {}, drawing.into_bytes()));
    let mut page = dictionary! {
        "Type" => "Page",
        "Parent" => pages,
        "Contents" => contents,
        "Resources" => resources,
    };
    if let Some(rotation) = page_rotation {
        page.set("Rotate", rotation);
    }
    let page = document.add_object(page);
    let mut page_tree = dictionary! {
        "Type" => "Pages",
        "Kids" => vec![Object::Reference(page)],
        "Count" => 1,
        "MediaBox" => media_box.into_iter().map(Object::Integer).collect::<Vec<_>>(),
        "Rotate" => inherited_rotation,
    };
    if let Some(crop_box) = crop_box {
        let crop = document.add_object(
            crop_box
                .into_iter()
                .map(Object::Integer)
                .collect::<Vec<_>>(),
        );
        page_tree.set("CropBox", crop);
    }
    document.objects.insert(pages, page_tree.into());
    let catalog = document.add_object(dictionary! { "Type" => "Catalog", "Pages" => pages });
    document.trailer.set("Root", catalog);
    let mut bytes = Vec::new();
    document.save_to(&mut bytes).unwrap();
    bytes
}

#[test]
fn page_rotation_keeps_displayed_text_in_reading_order() {
    // The vectors draw the same three visible rows on pages with different
    // stored orientations. A child page's rotation overrides its ancestor's.
    let pages = [
        account_rows_pdf([0, 0, 792, 612], 90, Some(0), [1, 0, 0, 1, 0, 0], None),
        account_rows_pdf(
            [13, -21, 625, 771],
            180,
            Some(90),
            [0, 1, -1, 0, 625, -21],
            None,
        ),
        account_rows_pdf([0, 0, 792, 612], 180, None, [-1, 0, 0, -1, 792, 612], None),
        account_rows_pdf([0, 0, 612, 792], -90, None, [0, -1, 1, 0, 0, 792], None),
    ];
    for (index, bytes) in pages.iter().enumerate() {
        let document = jade_docx_convert::pdf::read_pdf(bytes).unwrap();
        let docx = jade_docx_convert::write_docx(&document).unwrap();
        let reopened = jade_docx_convert::read_docx(&docx).unwrap();
        assert_eq!(
            reopened.plain_text().trim(),
            "Account reference A101 Account reference B202 Account reference C303",
            "page representation {index}"
        );
    }
}

#[test]
fn the_displayed_crop_controls_page_dimensions_and_reflow() {
    let original = account_rows_pdf([0, 0, 792, 612], 0, None, [1, 0, 0, 1, 0, 0], None);
    let expected = jade_docx_convert::pdf::read_pdf(&original).unwrap();
    let cases = [
        account_rows_pdf(
            [0, 300, 1000, 1300],
            0,
            None,
            [1, 0, 0, 1, 100, 300],
            Some([100, 100, 892, 912]),
        ),
        account_rows_pdf(
            [-400, -150, 1000, 1300],
            90,
            None,
            [0, 1, -1, 0, 625, -21],
            Some([13, -21, 625, 771]),
        ),
    ];
    for (index, bytes) in cases.iter().enumerate() {
        let actual = jade_docx_convert::pdf::read_pdf(bytes).unwrap();
        assert_eq!(actual, expected, "page representation {index}");
    }

    let label = account_rows_pdf(
        [0, 0, 792, 612],
        0,
        None,
        [1, 0, 0, 1, 0, 0],
        Some([55, 509, 95, 539]),
    );
    let label = jade_docx_convert::pdf::read_pdf(&label).unwrap();
    let page = label.sections[0].page;
    assert_eq!((page.width, page.height), (800, 600));
    assert!(page.left + page.right < page.width);
    assert!(page.top + page.bottom < page.height);
}

fn pdf_with_pictures(
    operations: &[u8],
    media_box: [i64; 4],
    rotation: i64,
) -> (lopdf::Document, lopdf::ObjectId) {
    use lopdf::{dictionary, Document, Object, Stream};

    let mut pdf = Document::with_version("1.5");
    let pages = pdf.new_object_id();
    let picture = pdf.add_object(Stream::new(
        dictionary! {
            "Type" => "XObject",
            "Subtype" => "Image",
            "ColorSpace" => "DeviceRGB",
            "BitsPerComponent" => 8,
            "Width" => 2,
            "Height" => 1,
        },
        vec![255, 0, 0, 0, 0, 255],
    ));
    let content = pdf.add_object(Stream::new(dictionary! {}, operations.to_vec()));
    let page = pdf.add_object(dictionary! {
        "Type" => "Page",
        "Parent" => pages,
        "Resources" => dictionary! { "XObject" => dictionary! { "I1" => picture } },
        "Contents" => content,
    });
    pdf.objects.insert(
        pages,
        dictionary! {
            "Type" => "Pages",
            "Kids" => vec![Object::Reference(page)],
            "Count" => 1,
            "MediaBox" => media_box.into_iter().map(Object::Integer).collect::<Vec<_>>(),
            "Rotate" => rotation,
        }
        .into(),
    );
    let catalog = pdf.add_object(dictionary! { "Type" => "Catalog", "Pages" => pages });
    pdf.trailer.set("Root", catalog);
    (pdf, pages)
}

#[test]
fn a_tall_pdf_picture_fits_between_the_word_page_margins() {
    for (operations, rotated) in [
        (&b"q 40 0 0 78 60 10 cm /I1 Do Q"[..], false),
        (&b"q 0 -78 40 0 60 88 cm /I1 Do Q"[..], true),
    ] {
        let (mut pdf, _) = pdf_with_pictures(operations, [0, 0, 300, 100], 0);
        let mut bytes = Vec::new();
        pdf.save_to(&mut bytes).unwrap();
        let imported = jade_docx_convert::pdf::read_pdf(&bytes).unwrap();
        let docx = jade_docx_convert::write_docx(&imported).unwrap();
        let reopened = jade_docx_convert::read_docx(&docx).unwrap();
        let [Block::Paragraph(paragraph)] = reopened.sections[0].blocks.as_slice() else {
            panic!("one picture paragraph");
        };
        let [Inline::Image(image)] = paragraph.inlines.as_slice() else {
            panic!("one editable picture");
        };
        assert_eq!(image.transform, ImageTransform::default());
        let page = reopened.sections[0].page;
        let available = u64::from(page.height - page.top - page.bottom) * EMU_PER_TWIP;
        assert_eq!(image.height, available - EMU_PER_TWIP);
        assert!((image.height as f64 / image.width as f64 - 78.0 / 40.0).abs() < 0.0001);
        if rotated {
            let pixels = image::load_from_memory(&image.data).unwrap().into_rgb8();
            assert_eq!(pixels.dimensions(), (40, 78));
            assert_eq!(pixels.get_pixel(20, 15).0, [255, 0, 0]);
            assert_eq!(pixels.get_pixel(20, 65).0, [0, 0, 255]);
        } else {
            assert_eq!(ImageFormat::pixel_size(&image.data), Some((2, 1)));
        }
    }
}

#[test]
fn pictures_on_narrow_labels_fit_the_physical_body_width() {
    for (operations, width, height, pixels) in [
        (
            &b"q 28 0 0 10 1 16 cm /I1 Do Q"[..],
            10.0,
            10.0 / 2.8,
            (2, 1),
        ),
        (
            &b"q 0 -10 28 0 1 26 cm /I1 Do Q"[..],
            10.0,
            10.0 / 2.8,
            (28, 10),
        ),
        (&b"q 0 20 -8 0 12 20 cm /I1 Do Q"[..], 8.0, 20.0, (8, 20)),
        (&b"q 8 0 0 5 4 20 cm /I1 Do Q"[..], 8.0, 5.0, (2, 1)),
        (&b"q 0 -5 8 0 4 27 cm /I1 Do Q"[..], 8.0, 5.0, (8, 5)),
    ] {
        let (mut pdf, _) = pdf_with_pictures(operations, [0, 0, 30, 100], 0);
        let mut bytes = Vec::new();
        pdf.save_to(&mut bytes).unwrap();
        let imported = jade_docx_convert::pdf::read_pdf(&bytes).unwrap();
        let docx = jade_docx_convert::write_docx(&imported).unwrap();
        let reopened = jade_docx_convert::read_docx(&docx).unwrap();
        let [Block::Paragraph(paragraph)] = reopened.sections[0].blocks.as_slice() else {
            panic!("one picture paragraph");
        };
        let [Inline::Image(image)] = paragraph.inlines.as_slice() else {
            panic!("one editable picture");
        };
        let page = reopened.sections[0].page;
        assert_eq!(page.width - page.left - page.right, 200);
        assert_eq!(image.transform, ImageTransform::default());
        assert_eq!(image.width, (width * 12700.0) as u64);
        assert_eq!(image.height, (height * 12700.0) as u64);
        assert_eq!(ImageFormat::pixel_size(&image.data), Some(pixels));
    }
}

#[test]
fn pdf_picture_keeps_its_transform_and_size_in_editable_word() {
    use lopdf::Document;

    let (mut pdf, pages) = pdf_with_pictures(
        b"q 120 0 0 60 160 220 cm /I1 Do Q q 120 0 0 -60 160 420 cm /I1 Do Q",
        [0, 0, 612, 792],
        90,
    );
    let images = |document: &FlowDocument| {
        document
            .paragraphs()
            .into_iter()
            .flat_map(|paragraph| &paragraph.inlines)
            .filter_map(|inline| match inline {
                Inline::Image(image) => Some(image.clone()),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    let roundtrip_images = |pdf: &mut Document| {
        let mut bytes = Vec::new();
        pdf.save_to(&mut bytes).unwrap();
        let imported = jade_docx_convert::pdf::read_pdf(&bytes).unwrap();
        let docx = jade_docx_convert::write_docx(&imported).unwrap();
        let reopened = jade_docx_convert::read_docx(&docx).unwrap();
        let pictures = images(&reopened);
        assert_eq!(pictures, images(&imported));
        pictures
    };
    let pictures = roundtrip_images(&mut pdf);
    assert_eq!(pictures.len(), 2);
    for (image, flipped) in pictures.iter().zip([false, true]) {
        assert_eq!(
            image.transform,
            ImageTransform {
                rotation: 5_400_000,
                flip_horizontal: false,
                flip_vertical: flipped,
            }
        );
        // The displayed width is 60 pt, so the 120 pt shape axis fits.
        assert_eq!((image.width, image.height), (1_524_000, 762_000));
        assert_eq!(ImageFormat::pixel_size(&image.data), Some((2, 1)));
    }

    pdf.get_dictionary_mut(pages).unwrap().set(
        "CropBox",
        vec![190.into(), 245.into(), 600.into(), 395.into()],
    );
    let cropped = roundtrip_images(&mut pdf);
    assert_eq!(cropped.len(), pictures.len());
    for (image, original) in cropped.iter().zip(&pictures) {
        assert_eq!(image.data, original.data);
        assert_eq!(image.transform, original.transform);
        assert_eq!(
            image.crop,
            ImageCrop {
                left: 25_000,
                bottom: 41_667,
                ..ImageCrop::default()
            }
        );
        assert_eq!((image.width, image.height), (1_143_000, 444_500));
    }
}

/// Word for Mac draws 影付き text twice, the copy a little off: it is read
/// once, through the fonts' ToUnicode maps.
#[test]
fn a_word_for_mac_pdf_reads_shadowed_text_once() {
    let document = read("char-effects-word-mac");
    let text = document.plain_text();
    assert!(text.contains("Shadowed"), "{text:?}");
    assert!(!text.contains("SShh"), "{text:?}");
    assert!(
        text.contains("Embossed") && !text.contains("EEEmm"),
        "{text:?}"
    );
    assert!(text.contains("Imprinted"), "{text:?}");
    assert!(document.paragraphs().iter().flat_map(|p| &p.inlines).any(|inline| {
        matches!(inline, Inline::Text(text, format) if text.contains("Shadowed") && format.font.as_deref() == Some("Times New Roman"))
    }));
}

#[test]
fn repeated_page_chrome_preserves_numbered_and_repeated_body_rows() {
    use lopdf::{dictionary, Document, Object, Stream};

    let mut pdf = Document::with_version("1.4");
    let pages = pdf.new_object_id();
    let font = pdf.add_object(dictionary! {
        "Type" => "Font",
        "Subtype" => "Type1",
        "BaseFont" => "Helvetica",
    });
    let mut kids = Vec::<Object>::new();
    for number in 1..=3 {
        let mut commands = String::new();
        for (y, text) in [
            (780, "Running title".into()),
            (768, "Archive series".into()),
            (735, format!("Invoice {number:04}")),
            (724, "Common body row".into()),
            (713, format!("Amount {number}.50")),
            (560, "Continued narrative".into()),
            (62, format!("Receipt {number:04}")),
            (30, "Running footer".into()),
            (18, "Public copy".into()),
        ] {
            use std::fmt::Write;
            writeln!(commands, "BT /F1 10 Tf 1 0 0 1 40 {y} Tm ({text}) Tj ET").unwrap();
        }
        let contents = pdf.add_object(Stream::new(lopdf::Dictionary::new(), commands.into_bytes()));
        let page = pdf.add_object(dictionary! {
            "Type" => "Page",
            "Parent" => pages,
            "Contents" => contents,
            "Resources" => dictionary! { "Font" => dictionary! { "F1" => font } },
            "MediaBox" => vec![0.into(), 0.into(), 612.into(), 792.into()],
        });
        kids.push(page.into());
    }
    pdf.objects.insert(
        pages,
        dictionary! { "Type" => "Pages", "Count" => kids.len() as i64, "Kids" => kids }.into(),
    );
    let catalog = pdf.add_object(dictionary! { "Type" => "Catalog", "Pages" => pages });
    pdf.trailer.set("Root", catalog);
    let mut bytes = Vec::new();
    pdf.save_to(&mut bytes).unwrap();

    let document = jade_docx_convert::pdf::read_pdf(&bytes).unwrap();
    let docx = jade_docx_convert::write_docx(&document).unwrap();
    let imported = jade_docx_convert::read_docx(&docx).unwrap();
    let body = imported.plain_text();
    for number in 1..=3 {
        for row in [
            format!("Invoice {number:04}"),
            format!("Amount {number}.50"),
            format!("Receipt {number:04}"),
        ] {
            assert!(body.contains(&row), "lost body row {row:?}: {body:?}");
        }
    }
    assert_eq!(body.matches("Common body row").count(), 3);
    let section = &imported.sections[0];
    let paragraphs = |blocks: &[Block]| {
        let mut result = Vec::new();
        for block in blocks {
            if let Block::Paragraph(paragraph) = block {
                result.push(paragraph.text());
            }
        }
        result
    };
    assert_eq!(
        paragraphs(&section.header),
        ["Running title", "Archive series"]
    );
    assert_eq!(
        paragraphs(&section.footer),
        ["Running footer", "Public copy"]
    );
}
