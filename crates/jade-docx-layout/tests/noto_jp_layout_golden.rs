use futures::executor::block_on;
use jade_docx_layout::font_measurer::{
    FontdueLineWrapContext, FontdueMeasurer, RegisteredFontStyle,
};
use jade_docx_layout::line_metrics::{set_word_layout_platform, WordLayoutPlatform};
use jade_docx_layout::text_extract::layout_docx_lines_from_bytes;
use std::fs;
use std::path::PathBuf;

fn fixture_path(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../public/fixtures")
        .join(name)
}

fn bundled_font_path(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../fonts/Noto_Sans_JP/static")
        .join(name)
}

fn bundled_noto_context() -> FontdueLineWrapContext {
    let mut measurer = FontdueMeasurer::new(12.0);
    measurer
        .register_font_path(
            "Noto Sans JP",
            400,
            RegisteredFontStyle::Normal,
            bundled_font_path("NotoSansJP-Regular.ttf"),
        )
        .expect("failed to load bundled Noto Sans JP regular");
    measurer
        .register_font_path(
            "Noto Sans JP",
            700,
            RegisteredFontStyle::Normal,
            bundled_font_path("NotoSansJP-Bold.ttf"),
        )
        .expect("failed to load bundled Noto Sans JP bold");
    FontdueLineWrapContext::new(measurer, None)
}

fn bundled_noto_context_with_yokohama_aliases() -> FontdueLineWrapContext {
    let mut measurer = FontdueMeasurer::new(12.0);
    for (family, weight, style, file) in [
        (
            "Noto Sans JP",
            400,
            RegisteredFontStyle::Normal,
            "NotoSansJP-Regular.ttf",
        ),
        (
            "Noto Sans JP",
            700,
            RegisteredFontStyle::Normal,
            "NotoSansJP-Bold.ttf",
        ),
        (
            "MS Gothic",
            400,
            RegisteredFontStyle::Normal,
            "NotoSansJP-Regular.ttf",
        ),
        (
            "ＭＳ ゴシック",
            400,
            RegisteredFontStyle::Normal,
            "NotoSansJP-Regular.ttf",
        ),
        (
            "MS Mincho",
            400,
            RegisteredFontStyle::Normal,
            "NotoSansJP-Regular.ttf",
        ),
        (
            "ＭＳ 明朝",
            400,
            RegisteredFontStyle::Normal,
            "NotoSansJP-Regular.ttf",
        ),
    ] {
        measurer
            .register_font_path(family, weight, style, bundled_font_path(file))
            .expect("failed to load bundled font alias");
    }
    FontdueLineWrapContext::new(measurer, None)
}

#[test]
fn noto_jp_yokohama_page1_first_line_tops_stay_stable() {
    set_word_layout_platform(WordLayoutPlatform::Windows);
    let bytes = fs::read(fixture_path("noto-jp-yokohama_page6.docx"))
        .expect("failed to read noto-jp-yokohama_page6 fixture");
    let context = bundled_noto_context();
    let layout = block_on(layout_docx_lines_from_bytes(&bytes, &context))
        .expect("failed to layout noto-jp-yokohama_page6");

    let actual = layout
        .get_lines()
        .filter(|line| line.page == 1 && line.line_index_in_paragraph == 0)
        .take(26)
        .map(|line| {
            (
                line.paragraph_index + 1,
                line.text.clone(),
                (line.y * 1000.0).round() / 1000.0,
            )
        })
        .collect::<Vec<_>>();
    // The opening paragraph is empty but its mark inherits the 10.5pt
    // Noto Sans JP size. Word uses a 19.761pt line box starting at 99.25pt.
    // A linePitch without a grid type does not select a line grid.
    let expected = vec![
        (2, "○横浜市市税条例".to_string(), 158.681),
        (3, "昭和25年8月11日".to_string(), 185.029),
        (4, "条例第34号".to_string(), 211.377),
        (
            5,
            "注　昭和60年3月から改正経過を注記した。".to_string(),
            237.725,
        ),
        (
            6,
            "市会の議決を経て、横浜市市税条例を次のように定める。".to_string(),
            264.073,
        ),
        (7, "横浜市市税条例".to_string(), 290.421),
        (8, "目次".to_string(), 316.769),
        (9, "第1章　総則(第1条―第20条)".to_string(), 343.117),
        (10, "第2章　普通税".to_string(), 369.465),
        (11, "第1節　市民税(第21条―第40条の10)".to_string(), 395.813),
        (12, "第2節　固定資産税(第41条―第70条)".to_string(), 422.161),
        (
            13,
            "第3節　軽自動車税(第71条―第81条の2)".to_string(),
            448.509,
        ),
        (
            14,
            "第4節　市たばこ税(第81条の3―第92条)".to_string(),
            474.857,
        ),
        (15, "第5節　削除".to_string(), 501.205),
        (
            16,
            "第6節　特別土地保有税(第104条の2―第120条)".to_string(),
            527.553,
        ),
        (17, "第3章　目的税".to_string(), 553.901),
        (18, "第1節　入湯税(第121条―第128条)".to_string(), 580.249),
        (
            19,
            "第2節　事業所税(第129条―第129条の13)".to_string(),
            606.597,
        ),
        (
            20,
            "第3節　都市計画税(第130条―第135条)".to_string(),
            632.945,
        ),
        (21, "附則".to_string(), 659.293),
        (22, "第1章　総則".to_string(), 685.641),
        (23, "(課税の根拠)".to_string(), 711.989),
        (
            24,
            "第1条　市税及びその賦課徴収については、地方税法(昭和25年法律第226号。以下「法」"
                .to_string(),
            738.337,
        ),
        (25, "(用語の意義)".to_string(), 791.033),
        (
            26,
            "第2条　この条例における次の各号に掲げる用語の意義は、それぞれ当該各号に定めるところ"
                .to_string(),
            817.381,
        ),
        (
            27,
            "(1)　徴税吏員　市長又はその委任を受けた市職員をいう。".to_string(),
            870.077,
        ),
    ];

    assert_eq!(actual, expected);

    // Baselines in printer dots from page 1 of Windows Word 16.0.19127.20936
    // (EMF, 600 dpi). Word rounds the line bottom and descent separately.
    let (_, descent) = jade_docx_layout::line_metrics::word_east_asian_font_vertical_metrics_px(
        "10.5pt 'Noto Sans JP'",
    )
    .expect("Noto Sans JP line metrics");
    let dots = |px: f64| (px * 600.0 / 96.0).round() as i32;
    let baselines = layout
        .get_lines()
        .filter(|line| line.page == 1 && !line.text.is_empty())
        .map(|line| dots(line.y + line.height) - dots(descent))
        .collect::<Vec<_>>();
    assert_eq!(
        baselines,
        [
            1112, 1277, 1442, 1606, 1771, 1936, 2100, 2265, 2430, 2595, 2759, 2924, 3089, 3253,
            3418, 3583, 3747, 3912, 4077, 4241, 4406, 4571, 4735, 4900, 5065, 5229, 5394, 5559,
        ]
    );
}

#[test]
fn yokohama_page6_page3_reaches_item1_reason_paragraph() {
    set_word_layout_platform(WordLayoutPlatform::Windows);
    let bytes =
        fs::read(fixture_path("yokohama_page6.docx")).expect("failed to read yokohama_page6");
    let context = bundled_noto_context_with_yokohama_aliases();
    let layout =
        block_on(layout_docx_lines_from_bytes(&bytes, &context)).expect("failed to layout fixture");

    let page_three = layout
        .get_lines()
        .filter(|line| line.page == 3)
        .collect::<Vec<_>>();
    assert!(
        page_three.iter().any(|line| {
            line.text
                .starts_with("(1)　徴収の猶予を受けた期間内に当該徴収の猶予を受けた金額")
        }),
        "page 3 should reach the item-1 reason paragraph instead of stopping at the earlier item-3 heading"
    );
}

#[test]
fn yokohama_page6_page4_reaches_kanka_reason_paragraph() {
    set_word_layout_platform(WordLayoutPlatform::Windows);
    let bytes =
        fs::read(fixture_path("yokohama_page6.docx")).expect("failed to read yokohama_page6");
    let context = bundled_noto_context_with_yokohama_aliases();
    let layout =
        block_on(layout_docx_lines_from_bytes(&bytes, &context)).expect("failed to layout fixture");

    // Windows Word 16.0.19127.20860 places this heading and its reason
    // paragraph on page 4 (the versioned yokohama_page6 PDF). The earlier
    // substitute-width golden put it on page 5.
    let page_four = layout
        .get_lines()
        .filter(|line| line.page == 4)
        .collect::<Vec<_>>();

    assert!(
        page_four
            .iter()
            .any(|line| { line.text.starts_with("3　法第15条の6の2第2項",) }),
        "page 4 should include the article 15-6-2 item-3 heading",
    );
    assert!(
        page_four.iter().any(|line| {
            line.text.starts_with(
                "(1)　申請による換価の猶予を受けた期間内に当該申請による換価の猶予を受け",
            )
        }),
        "page 4 should reach the item-1 reason paragraph under article 15-6-2",
    );
    let page_text = page_four
        .iter()
        .map(|line| line.text.as_str())
        .collect::<String>();
    assert!(
        page_text.contains("た金額を納付し、又は納入することができないやむを得ない理由"),
        "page 4 should include the continuation of the item-1 reason paragraph",
    );
}
