"""Compare paragraph border placement and paint with the Windows Word capture."""

import argparse
from functools import partial
from pathlib import Path
import sys

import pymupdf

from check_platform_coordinates import require
from check_windows_manual_page_breaks import (
    CAPTURE_ROOT, WORD_VERSION, add_share_arguments, check_capture, check_with_jobs,
)
from compare_windows_borders import compare, rectangles, uncovered
from compare_windows_dash_marks import axis_aligned_dash_rectangles, compare_dash_marks, compare_tiled_dash_marks
from generate_windows_auto_line_fit_cases import automatic_line_fit_names
from generate_windows_facing_page_number_cases import facing_page_number_names
from generate_windows_facing_paragraph_border_cases import facing_border_variants
from generate_windows_between_padding_cases import between_padding_variants, between_page_padding_variants
from generate_windows_page_story_number_cases import page_story_number_variants, zero_page_story_variants
from generate_windows_open_paragraph_side_cases import open_paragraph_side_variants, open_side_footer_variants
from generate_windows_invisible_paragraph_edge_cases import invisible_paragraph_edge_variants
from generate_windows_mixed_paragraph_border_cases import (
    COLOURS, coloured_variants, double_box_spacing_variants, double_separator_variants,
    mixed_box_variants, rtl_mixed_box_variants,
)
from generate_windows_paragraph_border_boundary_cases import (
    changed_box_variants, invisible_bar_flow_variants, invisible_outer_variants,
    invisible_rule_variants, omitted_space_variants, outer_sentinel_variants,
)
from generate_windows_hairline_pattern_cases import (
    column_padding_variants, crossed_flow_pattern_variants, default_padding_variants,
    divider_padding_variants, explicit_padding_variants, same_flow_pattern_variants,
)
from compare_windows_close_dash_print import (
    compare_close_closing_tail_pdf, compare_close_dash_sides, compare_close_leading_pdf,
    compare_close_leading_tail_pdf, compare_close_resumed_pdf,
)
from generate_windows_close_dash_flow_cases import (
    close_auto_column_fit_variants, close_mask_sampling_variants, close_narrow_column_origin_variants,
    close_narrow_column_variants,
    close_narrow_terminal_phase_variants,
    close_narrow_terminal_paper_tie_variants, pdf_paper_tie_variants,
    close_auto_compat15_fit_variants, close_auto_leading_fit_variants, close_auto_stroke_fit_variants,
    kept_auto_border_fit_variants, legacy_bar_box_variants, legacy_bar_flow_variants,
    single_column_mirror_variants, unbordered_fit_variants,
    close_box_foot_variants, close_box_minimum_variants, close_divider_spacing_variants,
    close_resumed_pdf_variants, close_side_column_origin_variants, close_side_column_page_variants,
    close_side_column_variants, close_side_dashed_divider_variants, close_side_divider_padding_variants,
    close_tail_width_variants, close_interior_tile_origin_variants, close_leading_width_variants,
    close_closing_tail_variants, close_leading_pdf_variants, close_leading_tail_variants, close_side_compound_variants, close_side_exact_line_variants,
    close_side_footer_boundary_variants, close_side_footer_threshold_variants, close_side_origin_variants,
)
from generate_windows_close_dash_join_cases import (
    close_dash_divider_variants, close_dash_side_variants, close_side_spacing_variants,
)
from generate_windows_hairline_join_cases import (
    hairline_shared_side_variants, hairline_solid_side_variants, nominal_mixed_join_variants,
)
from generate_windows_hairline_keep_cases import (
    hairline_dot_grid_variants,
    same_flow_keep_variants,
    wrapping_hairline_variants,
    explicit_keep_hairline_variants, keep_lines_hairline_variants,
    keep_next_hairline_variants, unmarked_dotted_keep_variants,
)
from generate_windows_paragraph_border_flow_boundary_cases import (
    changed_style_variants, explicit_hairline_flow_variants, patterned_hairline_flow_variants,
    shared_colour_hairline_variants, solid_hairline_flow_variants,
)
from generate_windows_paragraph_border_property_cases import (
    border_spacing_variants, continuous_default_width_variants, continuous_separator_width_variants,
    default_width_variants,
    extra_default_width_variants, other_continuous_width_variants, right_continuous_width_variants,
    themed_border_variants,
)
from generate_windows_paragraph_border_cases import (
    continuation_names, double_variants, group_spacing_variants, group_variants, variants,
)
from generate_windows_patterned_paragraph_border_cases import SMALL_GAP_PATTERNS, patterned_variants, thin_variants
from generate_windows_border_flow_spacing_cases import (
    break_before_value_variants, break_before_variants, spacing_flow_variants,
)
from generate_windows_keep_border_flow_cases import keep_flow_variants, related_keep_variants
from generate_windows_patterned_border_flow_cases import AUTOMATIC_FLOWS, flow_variants, related_flow_variants
from generate_windows_patterned_box_cases import (
    box_variants, corner_variants, group_line_variants, patterned_group_spacing_variants,
    mixed_double_variants, one_sided_corner_variants,
    patterned_group_variants, rtl_box_variants, separator_variants,
)
from generate_windows_rtl_paragraph_border_cases import variants as rtl_variants

CAPTURE_SHA256 = 'd92940110af35cefbc86b276e143a7c41723fcf9e23ac2a3b3e4d840a2354d12'
RTL_CAPTURE_SHA256 = 'b2a4af9e9afa94eba2a297eea7fcf0f29e266d0058c103b72d6779a1eb06b907'
CONTINUATION_CAPTURE_SHA256 = 'c4dd652e210a58bf829d7a6436c42eef8c66c3b4c32d93ad40c20f45edd2c4d2'
BORDER_INK = tuple(component / 255 for component in (79, 129, 189))
DOUBLE_CAPTURE_SHA256 = '78ee29128ff4c8b4ce0cc7c3d644d6e145af2a5a07a1b9a0af92bc14cba5aacf'
GROUP_CAPTURE_SHA256 = '7f28e93ee6264424115a1e59ae1560e85b99d5a5a58a57d9924689496e6e80c5'
GROUP_SPACING_CAPTURE_SHA256 = '9e4077af324f478ed7e6a11d0f18b91bfcfcbd5bc797df9ac04dadb46e519584'
THIN_DOUBLE_CAPTURE_SHA256 = '294d5f530e5516dfcb6687c982e3bb45700cb4829c2419a157a3c9f78e9beed0'
MIXED_BOX_CAPTURE_SHA256 = '6eab2964da05db64a98e2abef7214c2dfd7d75d279ee47788e8d7e85f207de5f'
DOUBLE_SEPARATOR_CAPTURE_SHA256 = '77f4e3f0d80bc1cf28b98ffffb6b5efb381848dcd57c6a2081fc457ab345bd79'
DOUBLE_BOX_SPACING_CAPTURE_SHA256 = '8534574af7e73500edf50a3c7fb02ea2090e8ca4d24e80f7429d31641acfeb84'
RTL_MIXED_BOX_CAPTURE_SHA256 = 'cfc1bb44b96d811c38225b6833e83593d0cd196a111105c69ba470cc664fa068'
COLOURED_JOIN_CAPTURE_SHA256 = 'f18ef88be3cadffffdac4f787449fd84de6f6af9735710da1e2fc2849618da82'
PATTERNED_RULE_CAPTURE_SHA256 = 'b1efa0e9060953cdc57a30333759a61b95a757b1ca99f7cccb69a55d6c5e81cc'
SMALL_GAP_CAPTURE_SHA256 = 'b6147312f6ffffea87846c040e7480d40177a41c4ccc21ded1997d252b2445c5'
THIN_PATTERN_CAPTURE_SHA256 = 'b9538288ceb358697f3ed5ed38ba5336bcfb2d441350dd8ab3bfab686fd96988'
PATTERNED_BOX_CAPTURE_SHA256 = '9073f515784fb6f34d2bd594de33a60106d95e41411e9e512b2e36abcba92541'
PATTERNED_SEPARATOR_CAPTURE_SHA256 = 'abec87c782e08da95e208c36c519cd8996578ac367b592211c3e24fc216ccaa4'
RTL_PATTERNED_BOX_CAPTURE_SHA256 = '59e1222325636fef442f654e4777faf0847e1483da1981f80b52c39eb08f63d0'
PATTERNED_CORNERS_CAPTURE_SHA256 = 'ec741cf29e6bcac718f45c3686578456f904b40fe41cf0a20f77d8876f7fba24'
ONE_SIDED_CORNERS_CAPTURE_SHA256 = 'f76e34c088e08ba119ee37c117a2a596bb326d0c16591d66f3438b940b9c0a9e'
MIXED_DOUBLE_CAPTURE_SHA256 = '7541d190d54381a7eb2b331fe6c7a57519dd24323fd3ad79a6e71aafe43a09d1'
PATTERNED_GROUPS_CAPTURE_SHA256 = 'd6f8709150c4ce3edf0b191f67dc8896674f73a5bb30f869751f3541cf65ebfe'
UNMARKED_PATTERNED_GROUPS_CAPTURE_SHA256 = '591b32efa2ae3d19affd09b57c3c813cc0dbfc06c10f771249ab31cddb010c28'
UNEVEN_PATTERNED_GROUPS_CAPTURE_SHA256 = 'effc114c0f5c57d8328469a72fc3a9b0f27f8efc7ab8b8c90d10dc046d4962c4'
PATTERNED_GROUP_LINES_CAPTURE_SHA256 = '897c7c8e8468c0c792216c8a7e02374a9445171fc1e1d1d4e0e4143080734a60'
EXPLICIT_PATTERNED_FLOW_CAPTURE_SHA256 = {
    'explicit-page': '6dab39f484a5c7a2331049d2096bae6754c1859881dbd18a2e6d594b0c240e10',
    'explicit-column': 'f9207458e3f0a98419d2b0bd3476b6c09e3404209b8f1fd9d4609b1216e546f9',
}
AUTOMATIC_PATTERNED_FLOW_CAPTURE_SHA256 = {
    'automatic-page': '89cce1222ee8e4d2439ab16a683653f1127f116522911d84a47ac72111ec6d9d',
    'automatic-column': 'ec9d89ea3ae543046ef0d5480d2ecffdc89e08bddadd2e7d8f5c838a5c7fb9bf',
}
RELATED_BORDER_FLOW_CAPTURE_SHA256 = '7ff4829a483d1bc011c5487ea1ff42a390ce13c328297c4c922837aa1beb1726'
MATCHING_DIVIDER_FLOW_CAPTURE_SHA256 = '30910e6315a57d11c2310a29514004a4b9d7a8df6dd6df7ca0d13da0b9c1afdb'
SEPARATOR_FLOW_SPACING_CAPTURES = {
    0: 'c5f5ea3f973e56b9c9c848e17337d486a1a4ef2053f15044ac726ef77dcc1d18',
    8: '268986ce848ad1604329d4e87bcff381213e247f89125fd5a4a34272fa7f1a4b',
}
PAGE_BREAK_BEFORE_BORDER_CAPTURE_SHA256 = '7789bd5fe1b4b2d18336c115dd181e3277661bfdf8922a89c3e7c524e7168864'
PAGE_BREAK_BEFORE_VALUE_CAPTURE_SHA256 = 'cb8ac203af6bac6344ecc3b29117111a3e3451b6fa56f8538e5368dadd138b3d'
KEEP_BORDER_FLOW_CAPTURES = {
    'lines': '2e3e05831250ab24ad0ac22f70e462d7e8f8277c43196aa2361d34b0bdc81427',
    'next': 'fa3953e5861c7aa91680001c3d049f63033ae10c6245a3c6e008b0f46f21273b',
}
CHANGED_BOX_CAPTURE_SHA256 = '68db52cbd10fce47712b855d6aa9b9336f896f657484fb85349bd23412f5e9b8'
INVISIBLE_RULE_CAPTURE_SHA256 = 'eb232c9b995232fc93d032ebfb27624c00902d234209aaa724baa206e24822d2'
OMITTED_SPACE_CAPTURE_SHA256 = '4b4ee16123de7265659950c0396b536a0ed65cd538d41a51d2bcbc1c895c59cd'
INVISIBLE_BAR_FLOW_CAPTURE_SHA256 = 'b120f3a2d7b22c41c397ea62b37385fc06436da6a4adae88b0836d0afde192dd'
INVISIBLE_OUTER_CAPTURE_SHA256 = 'fdbe079371fa09965f3003e2e0c6beb616bda4907694f300481292f536ba103a'
OUTER_SENTINEL_CAPTURE_SHA256 = '61566847c74cadc2689adce1cb2aec27f854cfc2002d202c2517f73809050ebc'
CHANGED_EDGE_SPACING_CAPTURE_SHA256 = '1b5e05b9550f95d195a1c7ed2dd022d15a55052bb33ca5f28dd2b6c03ec98d33'
THEMED_EDGE_CAPTURE_SHA256 = 'a1e503b7bfd07d8ddeb4a3260571018ee6cb9d1f639b9f5979304de1d79384f7'
DEFAULT_EDGE_WIDTH_CAPTURE_SHA256 = 'f3eb14ceffecc5013c26d25fa5dc5f92dde5a6d336c75d42cfb6ca6a18f0c845'
EXTRA_DEFAULT_WIDTH_CAPTURE_SHA256 = 'cec15d68684cfd262d55db081ca560bb25b035b6dc7a2fc84abb3e0cef293496'
CONTINUOUS_DEFAULT_WIDTH_CAPTURE_SHA256 = '468a9d357677dcfdd53f4db5960c4ea4a4f363a86f1f747c8f607fd8bb9dcb66'
RIGHT_CONTINUOUS_WIDTH_CAPTURE_SHA256 = 'cbad8e2453eb488dd27d62275b40e7909aabeaa54a5a8ddc2ded0a7d0a2113a9'
OTHER_CONTINUOUS_WIDTH_CAPTURE_SHA256 = '8869862904cd78fa3c2756ef80254dea044d897f59f568758280d60370c54d53'
CONTINUOUS_SEPARATOR_WIDTH_CAPTURE_SHA256 = 'e3e1ad887cac27c469db4dd488f0d07e8647e3d1c1e5fc543c33a15705948e04'
CHANGED_EDGE_STYLE_CAPTURE_SHA256 = 'e674092d0d16eacbcede93b2fbc16d078047fa5749f4e3cd096ebae6eef7ee82'
PATTERNED_WIDTH_FLOW_CAPTURE_SHA256 = '3736fddd541e535d5e228f8e3694763f79badeda6bb0ec754b5061310019a401'
SHARED_COLOUR_HAIRLINE_CAPTURE_SHA256 = 'bf3e2b01f0f822bdf9d5f991f2babd01230b6995f05afce6fc8503c6510f1614'
SOLID_WIDTH_FLOW_CAPTURE_SHA256 = '5c0cd750623181e65071dd2fa5da8e509599813dd541110e0ab43e60495a03dc'
EXPLICIT_WIDTH_FLOW_CAPTURE_SHA256 = 'ad027dbf063cc64696616bfe38eeea021a00f6fb38ecd2f2f40f129d468a2e18'
DOTTED_KEEP_UNMARKED_CAPTURE_SHA256 = '79809c0d29d6924c7dab93f508482542650bde01614adcc5493aff6a9bcbb5d0'
KEEP_EXPLICIT_WIDTH_CAPTURE_SHA256 = '031d7f0613a0ff8bd773eb9a2badf56b231592ec7d0bd7bafb4b0e6b5b5e1088'
KEEP_NEXT_WIDTH_CAPTURE_SHA256 = '644fd054db1b2a7573ed3d3cc5e8076fc0da81a8c1174f458d4dbb8689ca80a5'
KEEP_LINES_WIDTH_CAPTURE_SHA256 = '6528d648fd7968cf8c6dd244f857e25446a645a9bf91c6bf21007770cf74b9cd'
WRAPPING_WIDTH_CAPTURE_SHA256 = '0d4918a887e1070a148ab6daa0e6bfd5c57b5dda47f53738598edf2509448b5c'
SAME_FLOW_KEEP_CAPTURE_SHA256 = '39ec66410b0ecc4f7b856765769e43472f778162ed998ec9d671cb14cca2b60f'
HAIRLINE_DOT_GRID_CAPTURE_SHA256 = '1b34a0ed097d78e435786c8506d00df75c4d84bb1a6cd1554a368b08d6fdc4dd'
SAME_FLOW_PATTERNS_CAPTURE_SHA256 = '2aa3a804366dbf381051f68d76e0acff9bc4814e9af2bc325572ff0ac52d7ff5'
CROSSED_FLOW_PATTERNS_CAPTURE_SHA256 = '0e6131c73b6a14e23a5836ea86b73ebf72e08fa6da7e90e69a1523b790d96f9e'
DIVIDER_PADDING_CAPTURE_SHA256 = '0bd826d33a2fafbbfc6b30f272a60a1db1926a62e8ef56ea2eb576c2fa2ac9a8'
COLUMN_PADDING_CAPTURE_SHA256 = 'a58cbcb1bdce815783fff9237cff78a6416a30fb12dc1520ff67546192c86766'
EXPLICIT_PADDING_CAPTURE_SHA256 = '2fac2e10dd854756ad7133ccfa42cabf5753bc1264ac9b3b8f97f3113950c5af'
OMITTED_PADDING_CAPTURE_SHA256 = 'a57b44178cd604851b4cedda376422b43122dc614f92d07f8e14a68326291b46'
SOLID_MIXED_JOIN_CAPTURE_SHA256 = '8dfca9be4abb526205693ca9c7f64e4b5c947126a83872dce371fb0a95599f2b'
HAIRLINE_SOLID_SIDE_CAPTURE_SHA256 = '5d76087f089d5e0b4e76c85ac533739d64873498caadef6d03ac6eb763b4edfc'
HAIRLINE_SHARED_SIDE_CAPTURE_SHA256 = '1744ea8649539b4a84162cd667e24b09780dc2d4d651aa30809f93483aad1bd9'
CLOSE_DASH_DIVIDERS_CAPTURE_SHA256 = '85ddb1dbccc40c4133df0297e61b920d3f5ff2f90f6a44e2ae9817f3046b5b60'
CLOSE_DASH_SIDES_CAPTURE_SHA256 = 'bf2f6b6c779d6e5c52d471e062a378007363025673497901f9c155a3c0bacbe6'
CLOSE_SIDE_SPACING_CAPTURE_SHA256 = '0d69bda4d13c6a0a08f82bde0cc12c9a15e1806c8c1b44bdc68e0cd18e8eb280'
CLOSE_DIVIDER_SPACE_CAPTURE_SHA256 = '59327f1bd7a96e6f609d2404c6b5c9653d498bf1a6482b786e7f3b36702b712d'
CLOSE_SIDE_COLUMN_CAPTURE_SHA256 = '5b6b9c1a20ca00ab5e9c7867b155951b1792ce4e2e312627aad1d8b1a84f7bda'
CLOSE_INTERIOR_TILE_ORIGIN_CAPTURE_SHA256 = '479366ec740ba6fe79ef69083326ac6bac0f3d1ddbb74d73839baf34f44bb3f2'
CLOSE_SIDE_DIVIDER_PADDING_CAPTURE_SHA256 = '2b670fe526423c20542055f3328bbd790740be7abc9787f293f6d3490f0bb92f'
CLOSE_DASHED_DIVIDER_CAPTURE_SHA256 = '361231ebb44940e436aa1c114c251f925dbc604c9ca2dd1f5bf4520a0aeaa5f7'
CLOSE_COLUMN_PAGES_CAPTURE_SHA256 = '85a5d0213de59f9d67d1a58f1a15b614c4f64a3c83059d9b09dccdc84cddf289'
CLOSE_COLUMN_ORIGINS_CAPTURE_SHA256 = '7461a9a488976f19c1bd3aca574d9c6effadc904ebcb3edfbb4ff56ba0f7f3e1'
CLOSE_SIDE_ORIGINS_CAPTURE_SHA256 = 'e5ec74a94f6764edefc92baba47cc4633b70148427f7a8598894f26ed912f9b1'
CLOSE_SIDE_EXACT_CAPTURE_SHA256 = '1cf7bf9e8b53a2688ea367149735944a57fc65f27009d9986156883f1bca8e61'
CLOSE_BOX_FOOT_CAPTURE_SHA256 = 'ed66428b6daad1b6b3a99570fe97cbca17db5c2a17dca8b5a714a7f936e1bd46'
CLOSE_TAIL_WIDTH_CAPTURE_SHA256 = 'ab579f6a9d9768e4fa8738b6bfc499e28dbf80244ae258c36220b79f260d29c3'
CLOSE_CLOSING_TAIL_CAPTURE_SHA256 = '37d618d1443d1813404c9751d18b684b7f2c6921a7f233489a2172e215c85eae'
CLOSE_LEADING_WIDTH_CAPTURE_SHA256 = '0f676fc37210f3142cc63ff4cfec220132b35ebcda180210fd02868ae5b10875'
CLOSE_AUTO_STROKE_FIT_CAPTURE_SHA256 = '81996f6c0319ff7172b92c0a9bc27c5b07e5a3d9f6d3a91c556ad85506c6b85d'
CLOSE_AUTO_COMPAT15_CAPTURE_SHA256 = '630b7bc8d92545fe355f0e19d89d3826a0e29166c7e3d7e08cb84e8cc10c06b9'
LEGACY_BAR_FLOW_CAPTURE_SHA256 = 'bed5156e0311f345c05fa6828f313956e5e837e1c76fea32ce22080fcfff0704'
MIRRORED_BAR_CAPTURE_SHA256 = '6ed1aa97498c71b2c612349e407347192ff02f9ba07b083f477a942c5b6adb79'
PLAIN_AUTO_LINE_FIT_CAPTURE_SHA256 = '3c8254ad6132ba876b52b803380b0178be3668586cae173a67e60cdab65f2833'
FACING_PAGE_NUMBER_CAPTURE_SHA256 = '5ed5a3b20411b3be3204e1eb3e4beec97cf7b3d0e2b99028416c8f112d0d31ee'
BETWEEN_PAGE_PADDING_CAPTURE_SHA256 = '0659e59443281387c02b5037a7e9413ba3ac99bb4aa86a02b14738ccb44d588b'
BETWEEN_PADDING_CAPTURE_SHA256 = 'ccd51ce664bd848cfdd5baf69b0415751640fc8851d9016b1953fa745b972f11'
ZERO_PAGE_STORIES_CAPTURE_SHA256 = '00948fcf79019de7d88488e2138aa973ae0daccd913d112b06515e89c11f8af3'
PAGE_STORY_NUMBERS_CAPTURE_SHA256 = 'd9d83333c23392de80775f4bcbaa9b79c1817c39a9c55e221e9af0fdb7010b42'
INVISIBLE_PARAGRAPH_EDGE_CAPTURE_SHA256 = 'feba711e87e491a4f01c1be2e14450a2d18e93aa29725d591b0a878cfe02a6ff'
OPEN_SIDE_FOOTER_CAPTURE_SHA256 = 'b4f9ce6de4996fd16eb301179b14b30e2d37818c61870737b2e8712f04dc3cfa'
OPEN_PARAGRAPH_SIDE_CAPTURE_SHA256 = '7794459cdcdf0cefd33242958467f9d60812e48b08f13b5328c496d5c84fd1d5'
FACING_PARAGRAPH_BORDERS_CAPTURE_SHA256 = 'be45a264ad20f02d0043b01a8cb669fe35614f93f4ab9562e927ec3f0604e4f1'
SINGLE_COLUMN_MIRROR_CAPTURE_SHA256 = '58b896b31293aedf6f3d17e2bac12cf7766f52f8614cd976a5a9ac6813e8044e'
LEGACY_BAR_BOX_CAPTURE_SHA256 = '2184dc7d1971e9132039bba8dd6bfaade976eae3f8df2745f974701224e84275'
KEPT_AUTO_BORDER_FIT_CAPTURE_SHA256 = 'c122b3a456b47a763095d70e1c84d7eedbeec448378bf06a97a1e39c0636e077'
AUTO_UNBORDERED_FIT_CAPTURE_SHA256 = 'b3a94e8d9498bca3216f122e46e45c453515d2fc5660d87eeaaec97f6abece3e'
CLOSE_AUTO_LEADING_FIT_CAPTURE_SHA256 = 'b4e0a38381c66c24bc679fa7b58525065600e2dce05c99c96fb05393c8c2477e'
CLOSE_AUTO_COLUMN_FIT_CAPTURE_SHA256 = 'db7647298cb83b78d50fb543a92e08f21c187e9b85be1de82dad7ef12bdc4ef6'
PDF_PAPER_TIE_CAPTURE_SHA256 = 'f71bd6e8507a8a2683d1caa701266b2ed705274f9ef6788939e86c0bfdce353a'
NARROW_PAPER_TIE_CAPTURE_SHA256 = '170aca4d369f4227a8fb9c0a363205fadc6d9229bb15d62221502ebfb9f28e3f'
CLOSE_NARROW_TERMINAL_PHASE_CAPTURE_SHA256 = 'e45a299616073ba5f378e4620270fb550b5706b26004fd2725db05f2ae240bee'
CLOSE_NARROW_COLUMN_ORIGIN_CAPTURE_SHA256 = '4605365fe2f4f917c2a7d3cc6d0d31f9239c4dac18657839774a4a9a2944e5f4'
CLOSE_MASK_SAMPLING_CAPTURE_SHA256 = '0b20dc3ebb3b3af2af9047059a6e2d480bde52ee3f22932d5dbfe006bf754bf2'
CLOSE_NARROW_COLUMN_CAPTURE_SHA256 = '0cf4355848b71ce6947eabbf995ac4ef9b32e96cdaa5e20a08a385ecf5f6b29d'
CLOSE_LEADING_TAIL_CAPTURE_SHA256 = 'dade8992fbdef705f06310a754f2752498e7a8ee412224038ac5eac1be6f2a33'
CLOSE_LEADING_PDF_CAPTURE_SHA256 = '30df6edf3f078ea8b58443effb7d823b372917ebfc79721792f9997f692e94d1'
CLOSE_BOX_MINIMUM_CAPTURE_SHA256 = '862b9a6ef6c58fedb90be40c900dac8b2cb7de1f8fcd0fa0e8eb3ff914efd666'
CLOSE_SIDE_FOOTER_THRESHOLD_CAPTURE_SHA256 = '9a1e50f24657272c2af41720ad1c013f63a9a8968a76f77778db00aa1cc66eb7'
CLOSE_SIDE_FOOTER_BOUNDARY_CAPTURE_SHA256 = '2262b230670a1ab43dd72fe14bde9628df0c013585efdaddbeb0238831b66ffa'
CLOSE_RESUMED_PDF_CAPTURE_SHA256 = '3a1f72adc0824619f5cf53e9a643fb490932f2932cd41d0eac35fa552c7c6110'
CLOSE_SIDE_COMPOUND_CAPTURE_SHA256 = '0edc9b118d4270931dda82bb2e12936e2109e03db9be7adc7f9142f7dc9a078b'
RELATED_KEEP_FLOW_CAPTURE_SHA256 = '27335a08425e868decaf161ae0d0327697a8f81bb272dd242b1fb454a3eeb9b8'


def compare_borders(word_pdf, native_pdf, fixture):
    unmatched = [page for page in compare(word_pdf, native_pdf, ink=BORDER_INK)
                 if not page['word_rectangles'] or page['word_uncovered_count']
                 or page['native_uncovered_count']]
    require(not unmatched, f'{fixture}: unmatched paragraph rules: {unmatched}')


def compare_coloured_borders(word_pdf, native_pdf, fixture, *, dash_rectangles=None, between=False, paged=False, absent=()):
    def visible_rectangles(pdf, ink):
        # Equivalent PDF clip and fill coordinates can round to different
        # floats and leave a sub-millipoint sliver after clipping.
        return [[r for r in page if r[2] - r[0] >= .001 and r[3] - r[1] >= .001]
                for page in rectangles(pdf, ink=ink, visible_ink_only=True, dash_rectangles=dash_rectangles)]

    for side, hex_colour in COLOURS.items():
        ink = tuple(value / 255 for value in bytes.fromhex(hex_colour))
        word = visible_rectangles(word_pdf, ink)
        native = visible_rectangles(native_pdf, ink)
        require(len(word) == len(native) and (paged or len(word) == 1),
                f'{fixture}: unexpected number of painted pages')
        if side in absent:
            require(not any(word), f'{fixture}: Word has unexpected {side} ink')
        elif side != 'between' or between or '-colour-group-' in fixture:
            require(any(word), f'{fixture}: Word has no {side} ink')
        for page, (expected, observed) in enumerate(zip(word, native), 1):
            missing, extra = uncovered(expected, observed), uncovered(observed, expected)
            require(not missing and not extra,
                    f'{fixture}: page {page} {side} rules differ: missing {missing[:2]}, extra {extra[:2]}')


def compare_between_padding(word_pdf, native_pdf, fixture):
    compare_coloured_side_borders(word_pdf, native_pdf, fixture)
    ink = tuple(value / 255 for value in bytes.fromhex('BF9000'))
    for pdf in (word_pdf, native_pdf):
        painted = any(rectangles(pdf, ink=ink))
        require(painted == ('-spacing-single-' in fixture), f'{fixture}: unexpected divider paint')


def compare_coloured_side_borders(word_pdf, native_pdf, fixture, *, dash_rectangles=None):
    for colour in ('548235', '7030A0'):
        ink = tuple(value / 255 for value in bytes.fromhex(colour))
        word = rectangles(word_pdf, ink=ink, dash_rectangles=dash_rectangles)
        native = rectangles(native_pdf, ink=ink, dash_rectangles=dash_rectangles)
        require(len(word) == len(native) and any(word), f'{fixture}: incomplete side borders for {colour}')
        for page, (expected, observed) in enumerate(zip(word, native), 1):
            missing, extra = uncovered(expected, observed), uncovered(observed, expected)
            require(not missing and not extra,
                    f'{fixture}: page {page} {colour} borders differ: missing {missing[:2]}, extra {extra[:2]}')


def compare_invisible_paragraph_edge(word_pdf, native_pdf, fixture):
    if '-padding-only-' not in fixture:
        compare_coloured_side_borders(word_pdf, native_pdf, fixture,
                                      dash_rectangles=axis_aligned_dash_rectangles)
    ink = tuple(value / 255 for value in bytes.fromhex('2233AA'))
    for pdf in (word_pdf, native_pdf):
        require(not any(rectangles(pdf, ink=ink, dash_rectangles=axis_aligned_dash_rectangles)),
                f'{fixture}: an invisible edge was painted')


def compare_facing_page_number_borders(word_pdf, native_pdf, fixture):
    if '-mirror-section-' in fixture:
        compare_coloured_side_borders(word_pdf, native_pdf, fixture)


def compare_legacy_bar_absence(word_pdf, native_pdf, fixture):
    inks = {(192, 96, 192), (192, 97, 192)}
    for renderer, pdf in (('Word', word_pdf), ('JADE', native_pdf)):
        with pymupdf.open(pdf) as document:
            for page in document:
                for shape in page.get_drawings():
                    for colour in (shape.get('fill'), shape.get('color')):
                        require(colour is None or tuple(round(ch * 255) for ch in colour) not in inks,
                                f'{fixture}: {renderer} painted a legacy bar on page {page.number + 1}')
                # Word's PDF close dashes use a flat RGB image and an alpha mask.
                for image in page.get_image_info(xrefs=True):
                    if image['xref']:
                        colour = pymupdf.Pixmap(document, image['xref']).pixel(0, 0)
                        require(colour not in inks,
                                f'{fixture}: {renderer} painted a legacy bar tile on page {page.number + 1}')


def compare_legacy_bar_print(capture, word_pdf, native_pdf, fixture):
    compare_legacy_bar_absence(word_pdf, native_pdf, fixture)
    if '-bar-bar-' not in fixture:
        compare_close_dash_sides(capture, word_pdf, native_pdf, fixture)


def compare_patterned_borders(word_pdf, native_pdf, fixture):
    compare_dash_marks(word_pdf, native_pdf, fixture, ink=BORDER_INK)


def compare_patterned_boxes(word_pdf, native_pdf, fixture):
    compare_coloured_borders(word_pdf, native_pdf, fixture, dash_rectangles=axis_aligned_dash_rectangles)


def compare_invisible_outer_border(word_pdf, native_pdf, fixture):
    side = fixture.rsplit('-', 2)[1]
    compare_coloured_borders(
        word_pdf, native_pdf, fixture, dash_rectangles=axis_aligned_dash_rectangles, absent=(side,),
    )


def compare_patterned_separators(word_pdf, native_pdf, fixture):
    compare_coloured_borders(
        word_pdf, native_pdf, fixture, dash_rectangles=axis_aligned_dash_rectangles, between=True,
    )


def compare_patterned_hairlines(word_pdf, native_pdf, fixture):
    side = fixture.split('-width-default')[0].rsplit('-', 1)[1]
    compare_coloured_borders(
        word_pdf, native_pdf, fixture, dash_rectangles=axis_aligned_dash_rectangles, between=side == 'between',
    )
    ink = tuple(value / 255 for value in bytes.fromhex(COLOURS[side]))
    def count_hairline_marks(pdf):
        marks = rectangles(pdf, ink=ink, visible_ink_only=True, dash_rectangles=axis_aligned_dash_rectangles)[0]
        return sum(.12 <= (x1 - x0 if side == 'right' else y1 - y0) <= .16
                   and (y1 - y0 if side == 'right' else x1 - x0) >= .1
                   for x0, y0, x1, y1 in marks)

    word_marks = count_hairline_marks(word_pdf)
    native_marks = count_hairline_marks(native_pdf)
    require(word_marks > 20 and abs(native_marks - word_marks) <= max(8, word_marks * .02),
            f'{fixture}: Word and native hairline mark counts differ: {word_marks} vs {native_marks}')


def compare_continuous_hairlines(word_pdf, native_pdf, fixture):
    style, side = fixture.split('-width-default')[0].rsplit('-', 2)[-2:]
    compare_coloured_borders(
        word_pdf, native_pdf, fixture, dash_rectangles=axis_aligned_dash_rectangles, between=side == 'between',
    )
    ink = tuple(value / 255 for value in bytes.fromhex(COLOURS[side]))
    def stroke_starts(pdf):
        marks = rectangles(pdf, ink=ink, visible_ink_only=True, dash_rectangles=axis_aligned_dash_rectangles)[0]
        axis = 0 if side in ('left', 'right') else 1
        return sorted({round(mark[axis], 2) for mark in marks
                       if .10 <= mark[axis + 2] - mark[axis] <= .14
                       and mark[(1 - axis) + 2] - mark[1 - axis] >= 5})

    strokes = 2 if style == 'double' else 1
    edges = 2 if side == 'between' else 1
    for pdf in (word_pdf, native_pdf):
        starts = stroke_starts(pdf)
        require(len(starts) == edges * strokes, f'{fixture}: unexpected {style} hairline strokes: {starts}')
        if strokes == 2:
            require(all(abs(starts[i + 1] - starts[i] - .24) <= .02 for i in range(0, len(starts), 2)),
                    f'{fixture}: double hairline strokes have unexpected spacing: {starts}')


def compare_shared_colour_hairlines(word_pdf, native_pdf, fixture):
    compare_borders(word_pdf, native_pdf, fixture)
    for pdf in (word_pdf, native_pdf):
        rules = rectangles(pdf, ink=BORDER_INK, visible_ink_only=True)[0]
        starts = sorted({round(y0, 2) for x0, y0, x1, y1 in rules if x1 - x0 > 100 and .10 <= y1 - y0 <= .14})
        require(len(starts) == 4 and all(abs(starts[i + 1] - starts[i] - .24) <= .02 for i in (0, 2)),
                f'{fixture}: unexpected strokes in shared-colour hairline dividers: {starts}')


def compare_patterned_border_flow(word_pdf, native_pdf, fixture):
    compare_coloured_borders(
        word_pdf, native_pdf, fixture, dash_rectangles=axis_aligned_dash_rectangles,
        between='unmarked' not in fixture.split('-'), paged=True,
    )


def compare_close_box_foot(word_pdf, native_pdf, fixture):
    compare_coloured_borders(
        word_pdf, native_pdf, fixture, dash_rectangles=axis_aligned_dash_rectangles,
        between=True, paged=True, absent=('bottom',) if '-bottom-none-' in fixture else (),
    )


def compare_narrow_resumed_pdf(word_pdf, native_pdf, fixture, *, first_page=1):
    compare_close_resumed_pdf(word_pdf, native_pdf, fixture, first_page=first_page)
    compare_close_closing_tail_pdf(word_pdf, native_pdf, fixture)


def compare_close_dash_dividers(word_pdf, native_pdf, fixture):
    ink = tuple(value / 255 for value in bytes.fromhex(COLOURS['between']))
    compare_tiled_dash_marks(word_pdf, native_pdf, fixture, ink=ink)


def compare_hairline_shared_side(word_pdf, native_pdf, fixture):
    # The separator uses the same ink as one side of the border box.
    compare_coloured_borders(word_pdf, native_pdf, fixture, dash_rectangles=axis_aligned_dash_rectangles)


def compare_hairline_divider_padding(word_pdf, native_pdf, fixture):
    compare_patterned_border_flow(word_pdf, native_pdf, fixture)

    def offsets(pdf):
        def edge_rectangles(side):
            ink = tuple(value / 255 for value in bytes.fromhex(COLOURS[side]))
            return rectangles(pdf, ink=ink, visible_ink_only=True,
                              dash_rectangles=axis_aligned_dash_rectangles)

        result = []
        for dividers, left, right in zip(*(edge_rectangles(side) for side in ('between', 'left', 'right'))):
            strokes = {}
            for x0, y0, x1, y1 in dividers:
                if x1 - x0 > 100:
                    strokes.setdefault((round(x0, 2), round(x1, 2)), []).append((y0, y1))
            for (left_x, right_x), rows in sorted(strokes.items()):
                rows.sort()
                for index, (_, bottom) in enumerate(rows):
                    if index + 1 < len(rows) and rows[index + 1][0] - bottom <= .25:
                        continue
                    for side_x, marks in ((left_x, left), (right_x, right)):
                        # Sample the first dash below the full separator band.
                        candidates = [y0 - bottom for x0, y0, x1, y1 in marks
                                      if x1 - x0 > .5 and min(abs(x0 - side_x), abs(x1 - side_x)) < 3
                                      and y0 <= bottom + .4 and y1 >= bottom + .5]
                        require(len(candidates) == 1,
                                f'{fixture}: expected one terminal side restart at {side_x:.2f}, {bottom:.2f}')
                        result.extend(candidates)
        return result

    word = offsets(word_pdf)
    native = offsets(native_pdf)
    require(word and len(word) == len(native) and all(abs(a - b) <= .06 for a, b in zip(word, native)),
            f'{fixture}: side starts relative to the divider differ: Word {word}, native {native}')


def compare_small_gap_borders(word_pdf, native_pdf, fixture):
    compare_tiled_dash_marks(word_pdf, native_pdf, fixture, ink=BORDER_INK)


def check(args):
    check_capture(CAPTURE_ROOT / 'paragraph-borders' / f'word-{WORD_VERSION}.zip',
                  CAPTURE_SHA256, {name for name, *_ in variants()},
                  args.output_directory.resolve(), args.native_executable.resolve(),
                  args.system_fonts, ('--without-page-image',), page_size_tolerance=.05,
                  independent_print_layout=True, compare_vector_shapes=compare_borders)

    check_capture(CAPTURE_ROOT / 'rtl-paragraph-borders' / f'word-{WORD_VERSION}.zip',
                  RTL_CAPTURE_SHA256, {name for name, *_ in rtl_variants()},
                  args.output_directory.resolve(), args.native_executable.resolve(),
                  args.system_fonts, ('--without-page-image',), page_size_tolerance=.05,
                  independent_print_layout=True, compare_vector_shapes=compare_borders)

    check_capture(CAPTURE_ROOT / 'paragraph-border-continuations' / f'word-{WORD_VERSION}.zip',
                  CONTINUATION_CAPTURE_SHA256, set(continuation_names()),
                  args.output_directory.resolve(), args.native_executable.resolve(),
                  args.system_fonts, ('--without-page-image',), page_size_tolerance=.05,
                  independent_print_layout=True, compare_vector_shapes=compare_borders)

    check_capture(CAPTURE_ROOT / 'paragraph-double-borders' / f'word-{WORD_VERSION}.zip',
                  DOUBLE_CAPTURE_SHA256, {name for _, name in double_variants()},
                  args.output_directory.resolve(), args.native_executable.resolve(),
                  args.system_fonts, ('--without-page-image',), page_size_tolerance=.05,
                  independent_print_layout=True, compare_vector_shapes=compare_borders)

    check_capture(CAPTURE_ROOT / 'paragraph-border-groups' / f'word-{WORD_VERSION}.zip',
                  GROUP_CAPTURE_SHA256, {name for _, name, *_ in group_variants()},
                  args.output_directory.resolve(), args.native_executable.resolve(),
                  args.system_fonts, ('--without-page-image',), page_size_tolerance=.05,
                  independent_print_layout=True, compare_vector_shapes=compare_borders)

    check_capture(CAPTURE_ROOT / 'paragraph-border-group-spacing' / f'word-{WORD_VERSION}.zip',
                  GROUP_SPACING_CAPTURE_SHA256, {name for _, name, *_ in group_spacing_variants()},
                  args.output_directory.resolve(), args.native_executable.resolve(),
                  args.system_fonts, ('--without-page-image',), page_size_tolerance=.05,
                  independent_print_layout=True, compare_vector_shapes=compare_borders)

    check_capture(CAPTURE_ROOT / 'paragraph-thin-double-borders' / f'word-{WORD_VERSION}.zip',
                  THIN_DOUBLE_CAPTURE_SHA256, {name for _, name in double_variants((4,), ('indent',))},
                  args.output_directory.resolve(), args.native_executable.resolve(),
                  args.system_fonts, ('--without-page-image',), page_size_tolerance=.05,
                  independent_print_layout=True, compare_vector_shapes=compare_borders)

    check_capture(CAPTURE_ROOT / 'paragraph-mixed-boxes' / f'word-{WORD_VERSION}.zip',
                  MIXED_BOX_CAPTURE_SHA256, {name for _, name, _ in mixed_box_variants()},
                  args.output_directory.resolve(), args.native_executable.resolve(),
                  args.system_fonts, ('--without-page-image',), page_size_tolerance=.05,
                  independent_print_layout=True, compare_vector_shapes=compare_borders)

    check_capture(CAPTURE_ROOT / 'paragraph-double-separators' / f'word-{WORD_VERSION}.zip',
                  DOUBLE_SEPARATOR_CAPTURE_SHA256, {name for _, name, *_ in double_separator_variants()},
                  args.output_directory.resolve(), args.native_executable.resolve(),
                  args.system_fonts, ('--without-page-image',), page_size_tolerance=.05,
                  independent_print_layout=True, compare_vector_shapes=compare_borders)

    check_capture(CAPTURE_ROOT / 'paragraph-double-box-spacing' / f'word-{WORD_VERSION}.zip',
                  DOUBLE_BOX_SPACING_CAPTURE_SHA256, {name for _, name, _ in double_box_spacing_variants()},
                  args.output_directory.resolve(), args.native_executable.resolve(),
                  args.system_fonts, ('--without-page-image',), page_size_tolerance=.05,
                  independent_print_layout=True, compare_vector_shapes=compare_borders)

    check_capture(CAPTURE_ROOT / 'paragraph-rtl-mixed-boxes' / f'word-{WORD_VERSION}.zip',
                  RTL_MIXED_BOX_CAPTURE_SHA256, {name for _, name, _ in rtl_mixed_box_variants()},
                  args.output_directory.resolve(), args.native_executable.resolve(),
                  args.system_fonts, ('--without-page-image',), page_size_tolerance=.05,
                  independent_print_layout=True, compare_vector_shapes=compare_borders)

    check_capture(CAPTURE_ROOT / 'paragraph-coloured-joins' / f'word-{WORD_VERSION}.zip',
                  COLOURED_JOIN_CAPTURE_SHA256, {name for _, name, _ in coloured_variants()},
                  args.output_directory.resolve(), args.native_executable.resolve(),
                  args.system_fonts, ('--without-page-image',), page_size_tolerance=.05,
                  independent_print_layout=True, compare_vector_shapes=compare_coloured_borders)

    check_capture(CAPTURE_ROOT / 'paragraph-patterned-rules' / f'word-{WORD_VERSION}.zip',
                  PATTERNED_RULE_CAPTURE_SHA256, {name for _, name, _ in patterned_variants()},
                  args.output_directory.resolve(), args.native_executable.resolve(),
                  args.system_fonts, ('--without-page-image',), page_size_tolerance=.05,
                  independent_print_layout=True, compare_vector_shapes=compare_patterned_borders)

    check_capture(CAPTURE_ROOT / 'paragraph-small-gap-rules' / f'word-{WORD_VERSION}.zip',
                  SMALL_GAP_CAPTURE_SHA256, {name for _, name, _ in patterned_variants(SMALL_GAP_PATTERNS)},
                  args.output_directory.resolve(), args.native_executable.resolve(),
                  args.system_fonts, ('--without-page-image',), page_size_tolerance=.05,
                  independent_print_layout=True, compare_vector_shapes=compare_small_gap_borders)

    check_capture(CAPTURE_ROOT / 'paragraph-thin-patterns' / f'word-{WORD_VERSION}.zip',
                  THIN_PATTERN_CAPTURE_SHA256, {name for _, name, _ in thin_variants()},
                  args.output_directory.resolve(), args.native_executable.resolve(),
                  args.system_fonts, ('--without-page-image',), page_size_tolerance=.05,
                  independent_print_layout=True, compare_vector_shapes=compare_patterned_borders)

    check_capture(CAPTURE_ROOT / 'paragraph-patterned-boxes' / f'word-{WORD_VERSION}.zip',
                  PATTERNED_BOX_CAPTURE_SHA256, {name for _, name, *_ in box_variants()},
                  args.output_directory.resolve(), args.native_executable.resolve(),
                  args.system_fonts, ('--without-page-image',), page_size_tolerance=.05,
                  independent_print_layout=True, compare_vector_shapes=compare_patterned_boxes)

    check_capture(CAPTURE_ROOT / 'paragraph-patterned-separators' / f'word-{WORD_VERSION}.zip',
                  PATTERNED_SEPARATOR_CAPTURE_SHA256, {name for _, name, *_ in separator_variants()},
                  args.output_directory.resolve(), args.native_executable.resolve(),
                  args.system_fonts, ('--without-page-image',), page_size_tolerance=.05,
                  independent_print_layout=True, compare_vector_shapes=compare_patterned_separators)

    check_capture(CAPTURE_ROOT / 'paragraph-rtl-patterned-boxes' / f'word-{WORD_VERSION}.zip',
                  RTL_PATTERNED_BOX_CAPTURE_SHA256, {name for _, name, *_ in rtl_box_variants()},
                  args.output_directory.resolve(), args.native_executable.resolve(),
                  args.system_fonts, ('--without-page-image',), page_size_tolerance=.05,
                  independent_print_layout=True, compare_vector_shapes=compare_patterned_boxes)

    check_capture(CAPTURE_ROOT / 'paragraph-patterned-corners' / f'word-{WORD_VERSION}.zip',
                  PATTERNED_CORNERS_CAPTURE_SHA256, {name for _, name, *_ in corner_variants()},
                  args.output_directory.resolve(), args.native_executable.resolve(),
                  args.system_fonts, ('--without-page-image',), page_size_tolerance=.05,
                  independent_print_layout=True, compare_vector_shapes=compare_patterned_boxes)

    check_capture(CAPTURE_ROOT / 'paragraph-one-sided-patterned-corners' / f'word-{WORD_VERSION}.zip',
                  ONE_SIDED_CORNERS_CAPTURE_SHA256,
                  {name for _, name, *_ in one_sided_corner_variants()},
                  args.output_directory.resolve(), args.native_executable.resolve(),
                  args.system_fonts, ('--without-page-image',), page_size_tolerance=.05,
                  independent_print_layout=True, compare_vector_shapes=compare_patterned_boxes)

    check_capture(CAPTURE_ROOT / 'paragraph-mixed-double-patterns' / f'word-{WORD_VERSION}.zip',
                  MIXED_DOUBLE_CAPTURE_SHA256, {name for _, name, *_ in mixed_double_variants()},
                  args.output_directory.resolve(), args.native_executable.resolve(),
                  args.system_fonts, ('--without-page-image',), page_size_tolerance=.05,
                  independent_print_layout=True, compare_vector_shapes=compare_patterned_boxes)

    check_capture(CAPTURE_ROOT / 'paragraph-patterned-groups' / f'word-{WORD_VERSION}.zip',
                  PATTERNED_GROUPS_CAPTURE_SHA256, {name for name, *_ in patterned_group_variants()},
                  args.output_directory.resolve(), args.native_executable.resolve(),
                  args.system_fonts, ('--without-page-image',), page_size_tolerance=.05,
                  independent_print_layout=True, compare_vector_shapes=compare_patterned_separators)

    for mode, digest, compare_shapes in (
        ('unmarked-groups', UNMARKED_PATTERNED_GROUPS_CAPTURE_SHA256, compare_patterned_boxes),
        ('uneven-group-spacing', UNEVEN_PATTERNED_GROUPS_CAPTURE_SHA256, compare_patterned_separators),
    ):
        check_capture(CAPTURE_ROOT / f'paragraph-patterned-{mode}' / f'word-{WORD_VERSION}.zip',
                      digest, {name for _, name, case in patterned_group_spacing_variants() if case == mode},
                      args.output_directory.resolve(), args.native_executable.resolve(),
                      args.system_fonts, ('--without-page-image',), page_size_tolerance=.05,
                      independent_print_layout=True, compare_vector_shapes=compare_shapes)

    check_capture(CAPTURE_ROOT / 'paragraph-patterned-group-lines' / f'word-{WORD_VERSION}.zip',
                  PATTERNED_GROUP_LINES_CAPTURE_SHA256, {name for _, name, _ in group_line_variants()},
                  args.output_directory.resolve(), args.native_executable.resolve(),
                  args.system_fonts, ('--without-page-image',), page_size_tolerance=.05,
                  independent_print_layout=True, compare_vector_shapes=compare_patterned_separators)

    for flow, digest in (EXPLICIT_PATTERNED_FLOW_CAPTURE_SHA256 | AUTOMATIC_PATTERNED_FLOW_CAPTURE_SHA256).items():
        check_capture(CAPTURE_ROOT / f'paragraph-patterned-{flow}' / f'word-{WORD_VERSION}.zip',
                      digest, {name for _, name, _ in flow_variants((flow,))},
                      args.output_directory.resolve(), args.native_executable.resolve(),
                      args.system_fonts, ('--without-page-image',), page_size_tolerance=.05,
                      independent_print_layout=True, compare_vector_shapes=compare_patterned_border_flow)

    check_capture(CAPTURE_ROOT / 'paragraph-border-automatic-flow' / f'word-{WORD_VERSION}.zip',
                  RELATED_BORDER_FLOW_CAPTURE_SHA256, {name for _, name, *_ in related_flow_variants()},
                  args.output_directory.resolve(), args.native_executable.resolve(),
                  args.system_fonts, ('--without-page-image',), page_size_tolerance=.05,
                  independent_print_layout=True, compare_vector_shapes=compare_patterned_border_flow)

    check_capture(CAPTURE_ROOT / 'paragraph-patterned-divider-flow' / f'word-{WORD_VERSION}.zip',
                  MATCHING_DIVIDER_FLOW_CAPTURE_SHA256,
                  {name for _, name, _ in flow_variants(AUTOMATIC_FLOWS, matching_divider=True)},
                  args.output_directory.resolve(), args.native_executable.resolve(),
                  args.system_fonts, ('--without-page-image',), page_size_tolerance=.05,
                  independent_print_layout=True, compare_vector_shapes=compare_patterned_border_flow)

    for gap, digest in SEPARATOR_FLOW_SPACING_CAPTURES.items():
        check_capture(CAPTURE_ROOT / f'paragraph-separator-flow-gap{gap}' / f'word-{WORD_VERSION}.zip',
                      digest, {name for _, name, *_ in spacing_flow_variants((gap,))},
                      args.output_directory.resolve(), args.native_executable.resolve(),
                      args.system_fonts, ('--without-page-image',), page_size_tolerance=.05,
                      independent_print_layout=True, compare_vector_shapes=compare_patterned_border_flow)

    check_capture(CAPTURE_ROOT / 'paragraph-border-page-break-before' / f'word-{WORD_VERSION}.zip',
                  PAGE_BREAK_BEFORE_BORDER_CAPTURE_SHA256, {name for _, name, _ in break_before_variants()},
                  args.output_directory.resolve(), args.native_executable.resolve(),
                  args.system_fonts, ('--without-page-image',), page_size_tolerance=.05,
                  independent_print_layout=True, compare_vector_shapes=compare_patterned_border_flow)

    check_capture(CAPTURE_ROOT / 'paragraph-border-page-break-before-values' / f'word-{WORD_VERSION}.zip',
                  PAGE_BREAK_BEFORE_VALUE_CAPTURE_SHA256,
                  {name for _, name, _ in break_before_value_variants()},
                  args.output_directory.resolve(), args.native_executable.resolve(),
                  args.system_fonts, ('--without-page-image',), page_size_tolerance=.05,
                  independent_print_layout=True, compare_vector_shapes=compare_patterned_border_flow)

    for kind, digest in KEEP_BORDER_FLOW_CAPTURES.items():
        check_capture(CAPTURE_ROOT / f'paragraph-border-keep-{kind}' / f'word-{WORD_VERSION}.zip',
                      digest, {name for _, name in keep_flow_variants(kind)},
                      args.output_directory.resolve(), args.native_executable.resolve(),
                      args.system_fonts, ('--without-page-image',), page_size_tolerance=.05,
                      independent_print_layout=True, compare_vector_shapes=compare_patterned_border_flow)

    check_capture(CAPTURE_ROOT / 'paragraph-border-keep-next-related' / f'word-{WORD_VERSION}.zip',
                  RELATED_KEEP_FLOW_CAPTURE_SHA256, {name for _, name, _ in related_keep_variants()},
                  args.output_directory.resolve(), args.native_executable.resolve(),
                  args.system_fonts, ('--without-page-image',), page_size_tolerance=.05,
                  independent_print_layout=True, compare_vector_shapes=compare_patterned_border_flow)

    check_capture(CAPTURE_ROOT / 'paragraph-changed-boxes' / f'word-{WORD_VERSION}.zip',
                  CHANGED_BOX_CAPTURE_SHA256, {name for _, name, _ in changed_box_variants()},
                  args.output_directory.resolve(), args.native_executable.resolve(),
                  args.system_fonts, ('--without-page-image',), page_size_tolerance=.05,
                  independent_print_layout=True, compare_vector_shapes=compare_patterned_boxes)

    check_capture(CAPTURE_ROOT / 'paragraph-invisible-rules' / f'word-{WORD_VERSION}.zip',
                  INVISIBLE_RULE_CAPTURE_SHA256, {name for _, name, _ in invisible_rule_variants()},
                  args.output_directory.resolve(), args.native_executable.resolve(),
                  args.system_fonts, ('--without-page-image',), page_size_tolerance=.05,
                  independent_print_layout=True, compare_vector_shapes=compare_patterned_boxes)

    check_capture(CAPTURE_ROOT / 'paragraph-omitted-space' / f'word-{WORD_VERSION}.zip',
                  OMITTED_SPACE_CAPTURE_SHA256, {name for _, name, _ in omitted_space_variants()},
                  args.output_directory.resolve(), args.native_executable.resolve(),
                  args.system_fonts, ('--without-page-image',), page_size_tolerance=.05,
                  independent_print_layout=True, compare_vector_shapes=compare_patterned_boxes)

    check_capture(CAPTURE_ROOT / 'paragraph-invisible-bar-flow' / f'word-{WORD_VERSION}.zip',
                  INVISIBLE_BAR_FLOW_CAPTURE_SHA256, {name for _, name, _ in invisible_bar_flow_variants()},
                  args.output_directory.resolve(), args.native_executable.resolve(),
                  args.system_fonts, ('--without-page-image',), page_size_tolerance=.05,
                  independent_print_layout=True, compare_vector_shapes=compare_patterned_border_flow)

    check_capture(CAPTURE_ROOT / 'paragraph-invisible-outer' / f'word-{WORD_VERSION}.zip',
                  INVISIBLE_OUTER_CAPTURE_SHA256, {name for _, name, _ in invisible_outer_variants()},
                  args.output_directory.resolve(), args.native_executable.resolve(),
                  args.system_fonts, ('--without-page-image',), page_size_tolerance=.05,
                  independent_print_layout=True, compare_vector_shapes=compare_invisible_outer_border)

    check_capture(CAPTURE_ROOT / 'paragraph-outer-sentinels' / f'word-{WORD_VERSION}.zip',
                  OUTER_SENTINEL_CAPTURE_SHA256, {name for _, name, _ in outer_sentinel_variants()},
                  args.output_directory.resolve(), args.native_executable.resolve(),
                  args.system_fonts, ('--without-page-image',), page_size_tolerance=.05,
                  independent_print_layout=True, compare_vector_shapes=compare_invisible_outer_border)

    check_capture(CAPTURE_ROOT / 'paragraph-changed-edge-spacing' / f'word-{WORD_VERSION}.zip',
                  CHANGED_EDGE_SPACING_CAPTURE_SHA256, {name for _, name, _ in border_spacing_variants()},
                  args.output_directory.resolve(), args.native_executable.resolve(),
                  args.system_fonts, ('--without-page-image',), page_size_tolerance=.05,
                  independent_print_layout=True, compare_vector_shapes=compare_patterned_boxes)

    check_capture(CAPTURE_ROOT / 'paragraph-themed-edges' / f'word-{WORD_VERSION}.zip',
                  THEMED_EDGE_CAPTURE_SHA256, {name for _, name, _ in themed_border_variants()},
                  args.output_directory.resolve(), args.native_executable.resolve(),
                  args.system_fonts, ('--without-page-image',), page_size_tolerance=.05,
                  independent_print_layout=True, compare_vector_shapes=compare_patterned_boxes)

    for mode, digest, selected_cases in (
        ('default-edge-width', DEFAULT_EDGE_WIDTH_CAPTURE_SHA256, default_width_variants),
        ('extra-default-width', EXTRA_DEFAULT_WIDTH_CAPTURE_SHA256, extra_default_width_variants),
    ):
        check_capture(CAPTURE_ROOT / f'paragraph-{mode}' / f'word-{WORD_VERSION}.zip',
                      digest, {name for _, name, _ in selected_cases()},
                      args.output_directory.resolve(), args.native_executable.resolve(),
                      args.system_fonts, ('--without-page-image',), page_size_tolerance=.05,
                      independent_print_layout=True, compare_vector_shapes=compare_patterned_hairlines)

    for mode, digest, selected_cases in (
        ('continuous-default-width', CONTINUOUS_DEFAULT_WIDTH_CAPTURE_SHA256, continuous_default_width_variants),
        ('continuous-right-width', RIGHT_CONTINUOUS_WIDTH_CAPTURE_SHA256, right_continuous_width_variants),
        ('continuous-other-width', OTHER_CONTINUOUS_WIDTH_CAPTURE_SHA256, other_continuous_width_variants),
        ('continuous-separator-width', CONTINUOUS_SEPARATOR_WIDTH_CAPTURE_SHA256, continuous_separator_width_variants),
    ):
        check_capture(CAPTURE_ROOT / f'paragraph-{mode}' / f'word-{WORD_VERSION}.zip',
                      digest, {name for _, name, _ in selected_cases()},
                      args.output_directory.resolve(), args.native_executable.resolve(),
                      args.system_fonts, ('--without-page-image',), page_size_tolerance=.05,
                      independent_print_layout=True, compare_vector_shapes=compare_continuous_hairlines)

    check_capture(CAPTURE_ROOT / 'paragraph-changed-edge-style' / f'word-{WORD_VERSION}.zip',
                  CHANGED_EDGE_STYLE_CAPTURE_SHA256, {name for _, name, _ in changed_style_variants()},
                  args.output_directory.resolve(), args.native_executable.resolve(),
                  args.system_fonts, ('--without-page-image',), page_size_tolerance=.05,
                  independent_print_layout=True, compare_vector_shapes=compare_patterned_boxes)

    check_capture(CAPTURE_ROOT / 'paragraph-patterned-width-flow' / f'word-{WORD_VERSION}.zip',
                  PATTERNED_WIDTH_FLOW_CAPTURE_SHA256, {name for _, name, _ in patterned_hairline_flow_variants()},
                  args.output_directory.resolve(), args.native_executable.resolve(),
                  args.system_fonts, ('--without-page-image',), page_size_tolerance=.05,
                  independent_print_layout=True, compare_vector_shapes=compare_patterned_border_flow)

    check_capture(CAPTURE_ROOT / 'paragraph-shared-colour-hairline' / f'word-{WORD_VERSION}.zip',
                  SHARED_COLOUR_HAIRLINE_CAPTURE_SHA256, {name for _, name, _ in shared_colour_hairline_variants()},
                  args.output_directory.resolve(), args.native_executable.resolve(),
                  args.system_fonts, ('--without-page-image',), page_size_tolerance=.05,
                  independent_print_layout=True, compare_vector_shapes=compare_shared_colour_hairlines)

    check_capture(CAPTURE_ROOT / 'paragraph-solid-width-flow' / f'word-{WORD_VERSION}.zip',
                  SOLID_WIDTH_FLOW_CAPTURE_SHA256, {name for _, name, _ in solid_hairline_flow_variants()},
                  args.output_directory.resolve(), args.native_executable.resolve(),
                  args.system_fonts, ('--without-page-image',), page_size_tolerance=.05,
                  independent_print_layout=True, compare_vector_shapes=compare_patterned_border_flow)

    check_capture(CAPTURE_ROOT / 'paragraph-explicit-width-flow' / f'word-{WORD_VERSION}.zip',
                  EXPLICIT_WIDTH_FLOW_CAPTURE_SHA256, {name for _, name, _ in explicit_hairline_flow_variants()},
                  args.output_directory.resolve(), args.native_executable.resolve(),
                  args.system_fonts, ('--without-page-image',), page_size_tolerance=.05,
                  independent_print_layout=True, compare_vector_shapes=compare_patterned_border_flow)

    check_capture(CAPTURE_ROOT / 'paragraph-dotted-keep-unmarked' / f'word-{WORD_VERSION}.zip',
                  DOTTED_KEEP_UNMARKED_CAPTURE_SHA256, {name for _, name, _ in unmarked_dotted_keep_variants()},
                  args.output_directory.resolve(), args.native_executable.resolve(),
                  args.system_fonts, ('--without-page-image',), page_size_tolerance=.05,
                  independent_print_layout=True, compare_vector_shapes=compare_patterned_border_flow)

    check_capture(CAPTURE_ROOT / 'paragraph-keep-explicit-width' / f'word-{WORD_VERSION}.zip',
                  KEEP_EXPLICIT_WIDTH_CAPTURE_SHA256, {name for _, name, _ in explicit_keep_hairline_variants()},
                  args.output_directory.resolve(), args.native_executable.resolve(),
                  args.system_fonts, ('--without-page-image',), page_size_tolerance=.05,
                  independent_print_layout=True, compare_vector_shapes=compare_patterned_border_flow)

    for mode, digest, selected_cases in (
        ('keep-next-width', KEEP_NEXT_WIDTH_CAPTURE_SHA256, keep_next_hairline_variants),
        ('keep-lines-width', KEEP_LINES_WIDTH_CAPTURE_SHA256, keep_lines_hairline_variants),
        ('hairline-dot-grid', HAIRLINE_DOT_GRID_CAPTURE_SHA256, hairline_dot_grid_variants),
        ('same-flow-keep', SAME_FLOW_KEEP_CAPTURE_SHA256, same_flow_keep_variants),
        ('wrapping-width', WRAPPING_WIDTH_CAPTURE_SHA256, wrapping_hairline_variants),
        ('crossed-flow-patterns', CROSSED_FLOW_PATTERNS_CAPTURE_SHA256, crossed_flow_pattern_variants),
        ('same-flow-patterns', SAME_FLOW_PATTERNS_CAPTURE_SHA256, same_flow_pattern_variants),
    ):
        check_capture(CAPTURE_ROOT / f'paragraph-{mode}' / f'word-{WORD_VERSION}.zip',
                      digest, {name for _, name, _ in selected_cases()},
                      args.output_directory.resolve(), args.native_executable.resolve(),
                      args.system_fonts, ('--without-page-image',), page_size_tolerance=.05,
                      independent_print_layout=True, compare_vector_shapes=compare_patterned_border_flow)

    for mode, digest, selected_cases in (
        ('divider-padding', DIVIDER_PADDING_CAPTURE_SHA256, divider_padding_variants),
        ('column-padding', COLUMN_PADDING_CAPTURE_SHA256, column_padding_variants),
        ('explicit-padding', EXPLICIT_PADDING_CAPTURE_SHA256, explicit_padding_variants),
        ('omitted-padding', OMITTED_PADDING_CAPTURE_SHA256, default_padding_variants),
    ):
        check_capture(CAPTURE_ROOT / f'paragraph-{mode}' / f'word-{WORD_VERSION}.zip',
                      digest, {name for _, name, _ in selected_cases()},
                      args.output_directory.resolve(), args.native_executable.resolve(),
                      args.system_fonts, ('--without-page-image',), page_size_tolerance=.05,
                      independent_print_layout=True, compare_vector_shapes=compare_hairline_divider_padding)

    check_capture(CAPTURE_ROOT / 'paragraph-solid-mixed-join' / f'word-{WORD_VERSION}.zip',
                  SOLID_MIXED_JOIN_CAPTURE_SHA256, {name for _, name, _ in nominal_mixed_join_variants()},
                  args.output_directory.resolve(), args.native_executable.resolve(),
                  args.system_fonts, ('--without-page-image',), page_size_tolerance=.05,
                  independent_print_layout=True, compare_vector_shapes=compare_patterned_border_flow)

    check_capture(CAPTURE_ROOT / 'paragraph-hairline-solid-side' / f'word-{WORD_VERSION}.zip',
                  HAIRLINE_SOLID_SIDE_CAPTURE_SHA256, {name for _, name, _ in hairline_solid_side_variants()},
                  args.output_directory.resolve(), args.native_executable.resolve(),
                  args.system_fonts, ('--without-page-image',), page_size_tolerance=.05,
                  independent_print_layout=True, compare_vector_shapes=compare_patterned_border_flow)

    check_capture(CAPTURE_ROOT / 'paragraph-hairline-shared-side' / f'word-{WORD_VERSION}.zip',
                  HAIRLINE_SHARED_SIDE_CAPTURE_SHA256, {name for _, name, _ in hairline_shared_side_variants()},
                  args.output_directory.resolve(), args.native_executable.resolve(),
                  args.system_fonts, ('--without-page-image',), page_size_tolerance=.05,
                  independent_print_layout=True, compare_vector_shapes=compare_hairline_shared_side)

    check_capture(CAPTURE_ROOT / 'paragraph-close-dash-dividers' / f'word-{WORD_VERSION}.zip',
                  CLOSE_DASH_DIVIDERS_CAPTURE_SHA256, {name for _, name, _ in close_dash_divider_variants()},
                  args.output_directory.resolve(), args.native_executable.resolve(),
                  args.system_fonts, ('--without-page-image',), page_size_tolerance=.05,
                  independent_print_layout=True, compare_vector_shapes=compare_close_dash_dividers)

    for mode, digest, selected_cases in (
        ('close-dash-sides', CLOSE_DASH_SIDES_CAPTURE_SHA256, close_dash_side_variants),
        ('close-side-spacing', CLOSE_SIDE_SPACING_CAPTURE_SHA256, close_side_spacing_variants),
    ):
        capture = CAPTURE_ROOT / f'paragraph-{mode}' / f'word-{WORD_VERSION}.zip'
        check_capture(capture, digest, {name for _, name, _ in selected_cases()},
                      args.output_directory.resolve(), args.native_executable.resolve(),
                      args.system_fonts, ('--without-page-image',), page_size_tolerance=.05,
                      independent_print_layout=True,
                      compare_vector_shapes=partial(compare_close_dash_sides, capture))

    check_capture(CAPTURE_ROOT / 'paragraph-close-divider-space' / f'word-{WORD_VERSION}.zip',
                  CLOSE_DIVIDER_SPACE_CAPTURE_SHA256, {name for _, name, _ in close_divider_spacing_variants()},
                  args.output_directory.resolve(), args.native_executable.resolve(),
                  args.system_fonts, ('--without-page-image',), page_size_tolerance=.05,
                  independent_print_layout=True, compare_vector_shapes=compare_close_dash_dividers)

    capture = CAPTURE_ROOT / 'paragraph-close-side-column' / f'word-{WORD_VERSION}.zip'
    check_capture(capture, CLOSE_SIDE_COLUMN_CAPTURE_SHA256, {name for _, name, _ in close_side_column_variants()},
                  args.output_directory.resolve(), args.native_executable.resolve(),
                  args.system_fonts, ('--without-page-image',), page_size_tolerance=.05,
                  independent_print_layout=True,
                  compare_vector_shapes=partial(compare_close_dash_sides, capture))

    capture = CAPTURE_ROOT / 'paragraph-close-side-origins' / f'word-{WORD_VERSION}.zip'
    check_capture(capture, CLOSE_SIDE_ORIGINS_CAPTURE_SHA256,
                  {name for _, name, _ in close_side_origin_variants()},
                  args.output_directory.resolve(), args.native_executable.resolve(),
                  args.system_fonts, ('--without-page-image',), page_size_tolerance=.05,
                  independent_print_layout=True,
                  compare_vector_shapes=partial(compare_close_dash_sides, capture))

    capture = CAPTURE_ROOT / 'paragraph-close-side-exact' / f'word-{WORD_VERSION}.zip'
    check_capture(capture, CLOSE_SIDE_EXACT_CAPTURE_SHA256,
                  {name for _, name, _ in close_side_exact_line_variants()},
                  args.output_directory.resolve(), args.native_executable.resolve(),
                  args.system_fonts, ('--without-page-image',), page_size_tolerance=.05,
                  independent_print_layout=True,
                  compare_vector_shapes=partial(compare_close_dash_sides, capture))

    check_capture(CAPTURE_ROOT / 'paragraph-close-box-foot' / f'word-{WORD_VERSION}.zip',
                  CLOSE_BOX_FOOT_CAPTURE_SHA256, {name for _, name, _ in close_box_foot_variants()},
                  args.output_directory.resolve(), args.native_executable.resolve(),
                  args.system_fonts, ('--without-page-image',), page_size_tolerance=.05,
                  independent_print_layout=True, compare_vector_shapes=compare_close_box_foot)

    capture = CAPTURE_ROOT / 'paragraph-close-leading-pdf' / f'word-{WORD_VERSION}.zip'
    check_capture(capture, CLOSE_LEADING_PDF_CAPTURE_SHA256,
                  {name for _, name, _ in close_leading_pdf_variants()},
                  args.output_directory.resolve(), args.native_executable.resolve(),
                  args.system_fonts, ('--without-page-image',), page_size_tolerance=.05,
                  independent_print_layout=True,
                  compare_vector_shapes=partial(compare_close_leading_pdf, capture))

    check_capture(CAPTURE_ROOT / 'paragraph-close-box-minimum' / f'word-{WORD_VERSION}.zip',
                  CLOSE_BOX_MINIMUM_CAPTURE_SHA256, {name for _, name, _ in close_box_minimum_variants()},
                  args.output_directory.resolve(), args.native_executable.resolve(),
                  args.system_fonts, ('--without-page-image',), page_size_tolerance=.05,
                  independent_print_layout=True, compare_vector_shapes=compare_close_box_foot)

    for mode, digest, selected_cases in (
        ('close-side-footer-threshold', CLOSE_SIDE_FOOTER_THRESHOLD_CAPTURE_SHA256, close_side_footer_threshold_variants),
        ('close-side-footer-fit-boundary', CLOSE_SIDE_FOOTER_BOUNDARY_CAPTURE_SHA256, close_side_footer_boundary_variants),
        ('close-side-compound', CLOSE_SIDE_COMPOUND_CAPTURE_SHA256, close_side_compound_variants),
    ):
        capture = CAPTURE_ROOT / f'paragraph-{mode}' / f'word-{WORD_VERSION}.zip'
        check_capture(capture, digest, {name for _, name, _ in selected_cases()},
                      args.output_directory.resolve(), args.native_executable.resolve(),
                      args.system_fonts, ('--without-page-image',), page_size_tolerance=.05,
                      independent_print_layout=True, compare_vector_shapes=partial(compare_close_dash_sides, capture))

    for mode, digest, selected_cases, first_pdf_page in (
        ('close-resumed-pdf', CLOSE_RESUMED_PDF_CAPTURE_SHA256, close_resumed_pdf_variants, 1),
        ('close-side-column-margin', CLOSE_COLUMN_ORIGINS_CAPTURE_SHA256, close_side_column_origin_variants, 0),
        ('close-side-column-page', CLOSE_COLUMN_PAGES_CAPTURE_SHA256, close_side_column_page_variants, 0),
        ('close-side-dashed-divider', CLOSE_DASHED_DIVIDER_CAPTURE_SHA256, close_side_dashed_divider_variants, 1),
        ('close-side-divider-padding', CLOSE_SIDE_DIVIDER_PADDING_CAPTURE_SHA256, close_side_divider_padding_variants, 1),
        ('close-interior-tile-origin', CLOSE_INTERIOR_TILE_ORIGIN_CAPTURE_SHA256, close_interior_tile_origin_variants, 1),
    ):
        capture = CAPTURE_ROOT / f'paragraph-{mode}' / f'word-{WORD_VERSION}.zip'
        for options, comparator, output in (
            (('--without-page-image',), partial(compare_close_dash_sides, capture), args.output_directory),
            (('--without-page-image', '--word-pdf-patterns'),
             partial(compare_close_resumed_pdf, first_page=first_pdf_page), args.output_directory / 'word-pdf'),
        ):
            check_capture(capture, digest, {case[1] for case in selected_cases()},
                          output.resolve(), args.native_executable.resolve(),
                          args.system_fonts, options, page_size_tolerance=.05,
                          independent_print_layout=True, compare_vector_shapes=comparator)

    capture = CAPTURE_ROOT / 'paragraph-close-leading-tail' / f'word-{WORD_VERSION}.zip'
    for options, comparator, output in (
        (('--without-page-image',), partial(compare_close_dash_sides, capture), args.output_directory),
        (('--without-page-image', '--word-pdf-patterns'),
         compare_close_leading_tail_pdf, args.output_directory / 'word-pdf'),
    ):
        check_capture(capture, CLOSE_LEADING_TAIL_CAPTURE_SHA256,
                      {case[1] for case in close_leading_tail_variants()},
                      output.resolve(), args.native_executable.resolve(),
                      args.system_fonts, options, page_size_tolerance=.05,
                      independent_print_layout=True, compare_vector_shapes=comparator)

    for mode, digest, selected_cases in (
        ('close-closing-tail', CLOSE_CLOSING_TAIL_CAPTURE_SHA256, close_closing_tail_variants),
        ('close-tail-width-controls', CLOSE_TAIL_WIDTH_CAPTURE_SHA256, close_tail_width_variants),
    ):
        capture = CAPTURE_ROOT / f'paragraph-{mode}' / f'word-{WORD_VERSION}.zip'
        for options, comparator, output in (
            (('--without-page-image',), partial(compare_close_dash_sides, capture), args.output_directory),
            (('--without-page-image', '--word-pdf-patterns'),
             compare_close_closing_tail_pdf, args.output_directory / 'word-pdf'),
        ):
            check_capture(capture, digest, {case[1] for case in selected_cases()},
                          output.resolve(), args.native_executable.resolve(),
                          args.system_fonts, options, page_size_tolerance=.05,
                          independent_print_layout=True, compare_vector_shapes=comparator)

    capture = CAPTURE_ROOT / 'paragraph-close-leading-width-controls' / f'word-{WORD_VERSION}.zip'
    for options, comparator, output in (
        (('--without-page-image',), partial(compare_close_dash_sides, capture), args.output_directory),
        (('--without-page-image', '--word-pdf-patterns'),
         compare_close_leading_tail_pdf, args.output_directory / 'word-pdf'),
    ):
        check_capture(capture, CLOSE_LEADING_WIDTH_CAPTURE_SHA256,
                      {case[1] for case in close_leading_width_variants()},
                      output.resolve(), args.native_executable.resolve(),
                      args.system_fonts, options, page_size_tolerance=.05,
                      independent_print_layout=True, compare_vector_shapes=comparator)

    for mode, digest, selected_cases, compare_sides in (
        ('close-auto-column-fit', CLOSE_AUTO_COLUMN_FIT_CAPTURE_SHA256, close_auto_column_fit_variants, False),
        ('close-narrow-column-page', CLOSE_NARROW_COLUMN_CAPTURE_SHA256, close_narrow_column_variants, True),
        ('close-narrow-column-origin', CLOSE_NARROW_COLUMN_ORIGIN_CAPTURE_SHA256, close_narrow_column_origin_variants, True),
        ('close-narrow-terminal-phase', CLOSE_NARROW_TERMINAL_PHASE_CAPTURE_SHA256, close_narrow_terminal_phase_variants, True),
        ('pdf-paper-tie', PDF_PAPER_TIE_CAPTURE_SHA256, pdf_paper_tie_variants, False),
        ('close-narrow-terminal-paper-tie', NARROW_PAPER_TIE_CAPTURE_SHA256, close_narrow_terminal_paper_tie_variants, True),
        ('close-auto-stroke-fit', CLOSE_AUTO_STROKE_FIT_CAPTURE_SHA256, close_auto_stroke_fit_variants, False),
        ('close-auto-leading-fit', CLOSE_AUTO_LEADING_FIT_CAPTURE_SHA256, close_auto_leading_fit_variants, False),
        ('close-auto-compat15', CLOSE_AUTO_COMPAT15_CAPTURE_SHA256, close_auto_compat15_fit_variants, False),
        ('auto-unbordered-fit', AUTO_UNBORDERED_FIT_CAPTURE_SHA256, unbordered_fit_variants, False),
        ('kept-auto-border-fit', KEPT_AUTO_BORDER_FIT_CAPTURE_SHA256, kept_auto_border_fit_variants, False),
    ):
        capture = CAPTURE_ROOT / f'paragraph-{mode}' / f'word-{WORD_VERSION}.zip'
        comparator = partial(compare_close_dash_sides, capture) if compare_sides else None
        check_capture(capture, digest, {case[1] for case in selected_cases()},
                      args.output_directory.resolve(), args.native_executable.resolve(),
                      args.system_fonts, ('--without-page-image',), page_size_tolerance=.05,
                      independent_print_layout=mode not in ('pdf-paper-tie', 'auto-unbordered-fit', 'kept-auto-border-fit'), compare_vector_shapes=comparator)

    # Check repeated PDF masks and terminal tiles. The page-height cases also cover the leading column.
    for mode, digest, selected_cases in (
        ('close-narrow-column-page', CLOSE_NARROW_COLUMN_CAPTURE_SHA256, close_narrow_column_variants),
        ('close-narrow-column-origin', CLOSE_NARROW_COLUMN_ORIGIN_CAPTURE_SHA256, close_narrow_column_origin_variants),
        ('close-narrow-terminal-phase', CLOSE_NARROW_TERMINAL_PHASE_CAPTURE_SHA256, close_narrow_terminal_phase_variants),
        ('close-narrow-terminal-paper-tie', NARROW_PAPER_TIE_CAPTURE_SHA256, close_narrow_terminal_paper_tie_variants),
    ):
        capture = CAPTURE_ROOT / f'paragraph-{mode}' / f'word-{WORD_VERSION}.zip'
        check_capture(capture, digest, {case[1] for case in selected_cases()},
                      args.output_directory.resolve() / 'word-pdf', args.native_executable.resolve(),
                      args.system_fonts, ('--without-page-image', '--word-pdf-patterns'),
                      page_size_tolerance=.05, independent_print_layout=True,
                      compare_vector_shapes=partial(
                          compare_narrow_resumed_pdf, first_page=0 if mode == 'close-narrow-column-page' else 1))

    capture = CAPTURE_ROOT / 'paragraph-close-mask-sampling-controls' / f'word-{WORD_VERSION}.zip'
    for options, comparator, output in (
        (('--without-page-image',), partial(compare_close_dash_sides, capture), args.output_directory),
        (('--without-page-image', '--word-pdf-patterns'),
         partial(compare_close_resumed_pdf, first_page=0), args.output_directory / 'word-pdf'),
    ):
        check_capture(capture, CLOSE_MASK_SAMPLING_CAPTURE_SHA256,
                      {case[1] for case in close_mask_sampling_variants()},
                      output.resolve(), args.native_executable.resolve(),
                      args.system_fonts, options, page_size_tolerance=.05,
                      independent_print_layout=True, compare_vector_shapes=comparator)

    for mode, digest, selected_cases in (
        ('legacy-bar-flow', LEGACY_BAR_FLOW_CAPTURE_SHA256, legacy_bar_flow_variants),
        ('legacy-bar-boxes', LEGACY_BAR_BOX_CAPTURE_SHA256, legacy_bar_box_variants),
        ('legacy-bar-mirrored', MIRRORED_BAR_CAPTURE_SHA256, partial(legacy_bar_box_variants, mirrored=True)),
    ):
        capture = CAPTURE_ROOT / f'paragraph-{mode}' / f'word-{WORD_VERSION}.zip'
        for options, comparator, output in (
            (('--without-page-image',), partial(compare_legacy_bar_print, capture), args.output_directory),
            (('--without-page-image', '--word-pdf-patterns'), compare_legacy_bar_absence,
             args.output_directory / 'word-pdf'),
        ):
            check_capture(capture, digest, {case[1] for case in selected_cases()},
                          output.resolve(), args.native_executable.resolve(),
                          args.system_fonts, options, page_size_tolerance=.05,
                          independent_print_layout=True, compare_vector_shapes=comparator)

    capture = CAPTURE_ROOT / 'paragraph-single-column-mirror' / f'word-{WORD_VERSION}.zip'
    check_capture(capture, SINGLE_COLUMN_MIRROR_CAPTURE_SHA256, {case[1] for case in single_column_mirror_variants()},
                  args.output_directory.resolve(), args.native_executable.resolve(),
                  args.system_fonts, ('--without-page-image',), page_size_tolerance=.05,
                  independent_print_layout=True)

    capture = CAPTURE_ROOT / 'paragraph-facing-borders' / f'word-{WORD_VERSION}.zip'
    check_capture(capture, FACING_PARAGRAPH_BORDERS_CAPTURE_SHA256,
                  {case[0] for case in facing_border_variants()}, args.output_directory.resolve(),
                  args.native_executable.resolve(), args.system_fonts, ('--without-page-image',),
                  page_size_tolerance=.05, independent_print_layout=True,
                  compare_vector_shapes=compare_coloured_side_borders)

    capture = CAPTURE_ROOT / 'paragraph-plain-auto-line-fit' / f'word-{WORD_VERSION}.zip'
    check_capture(capture, PLAIN_AUTO_LINE_FIT_CAPTURE_SHA256, set(automatic_line_fit_names()),
                  args.output_directory.resolve(), args.native_executable.resolve(),
                  args.system_fonts, ('--without-page-image',), page_size_tolerance=.05,
                  independent_print_layout=True)

    capture = CAPTURE_ROOT / 'paragraph-facing-page-number' / f'word-{WORD_VERSION}.zip'
    check_capture(capture, FACING_PAGE_NUMBER_CAPTURE_SHA256, set(facing_page_number_names()),
                  args.output_directory.resolve(), args.native_executable.resolve(),
                  args.system_fonts, ('--without-page-image',), page_size_tolerance=.05,
                  independent_print_layout=True, compare_vector_shapes=compare_facing_page_number_borders)

    capture = CAPTURE_ROOT / 'paragraph-open-sides' / f'word-{WORD_VERSION}.zip'
    check_capture(capture, OPEN_PARAGRAPH_SIDE_CAPTURE_SHA256,
                  {case[0] for case in open_paragraph_side_variants()}, args.output_directory.resolve(),
                  args.native_executable.resolve(), args.system_fonts, ('--without-page-image',),
                  page_size_tolerance=.05, independent_print_layout=True,
                  compare_vector_shapes=compare_coloured_side_borders)

    capture = CAPTURE_ROOT / 'paragraph-invisible-edge-padding' / f'word-{WORD_VERSION}.zip'
    check_capture(capture, INVISIBLE_PARAGRAPH_EDGE_CAPTURE_SHA256,
                  {case[0] for case in invisible_paragraph_edge_variants()}, args.output_directory.resolve(),
                  args.native_executable.resolve(), args.system_fonts, ('--without-page-image',),
                  page_size_tolerance=.05, independent_print_layout=True,
                  compare_vector_shapes=compare_invisible_paragraph_edge)

    capture = CAPTURE_ROOT / 'paragraph-open-side-footer' / f'word-{WORD_VERSION}.zip'
    check_capture(capture, OPEN_SIDE_FOOTER_CAPTURE_SHA256,
                  {case[0] for case in open_side_footer_variants()}, args.output_directory.resolve(),
                  args.native_executable.resolve(), args.system_fonts, ('--without-page-image',),
                  page_size_tolerance=.05, independent_print_layout=True,
                  compare_vector_shapes=compare_coloured_side_borders)

    capture = CAPTURE_ROOT / 'paragraph-between-padding' / f'word-{WORD_VERSION}.zip'
    check_capture(capture, BETWEEN_PADDING_CAPTURE_SHA256,
                  {case[0] for case in between_padding_variants()}, args.output_directory.resolve(),
                  args.native_executable.resolve(), args.system_fonts, ('--without-page-image',),
                  page_size_tolerance=.05, independent_print_layout=True,
                  compare_vector_shapes=compare_between_padding)

    capture = CAPTURE_ROOT / 'paragraph-numbered-page-stories' / f'word-{WORD_VERSION}.zip'
    check_capture(capture, PAGE_STORY_NUMBERS_CAPTURE_SHA256,
                  {case[0] for case in page_story_number_variants()}, args.output_directory.resolve(),
                  args.native_executable.resolve(), args.system_fonts, ('--without-page-image',),
                  page_size_tolerance=.05, independent_print_layout=True)

    capture = CAPTURE_ROOT / 'paragraph-between-page-padding' / f'word-{WORD_VERSION}.zip'
    check_capture(capture, BETWEEN_PAGE_PADDING_CAPTURE_SHA256,
                  {case[0] for case in between_page_padding_variants()}, args.output_directory.resolve(),
                  args.native_executable.resolve(), args.system_fonts, ('--without-page-image',),
                  page_size_tolerance=.05, independent_print_layout=True,
                  compare_vector_shapes=compare_between_padding)

    capture = CAPTURE_ROOT / 'paragraph-zero-page-stories' / f'word-{WORD_VERSION}.zip'
    check_capture(capture, ZERO_PAGE_STORIES_CAPTURE_SHA256,
                  {case[0] for case in zero_page_story_variants()}, args.output_directory.resolve(),
                  args.native_executable.resolve(), args.system_fonts, ('--without-page-image',),
                  page_size_tolerance=.05, independent_print_layout=True)

    from generate_windows_mirrored_indent_cases import mirrored_indent_variants

    capture = CAPTURE_ROOT / 'paragraph-mirrored-indent-flow' / f'word-{WORD_VERSION}.zip'
    check_capture(capture, 'ec62718bb0ff8eaf40a5b3ad192a747d0d22c9c8819ba670da9c066315b407cc',
                  {name for name, *_ in mirrored_indent_variants()}, args.output_directory.resolve(),
                  args.native_executable.resolve(), args.system_fonts, ('--without-page-image',),
                  page_size_tolerance=.05, independent_print_layout=True)


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--output-directory', type=Path, required=True)
    parser.add_argument('--native-executable', type=Path, required=True)
    parser.add_argument('--system-fonts', action='store_true')
    add_share_arguments(parser)
    check_with_jobs(__file__, sys.argv[1:], parser.parse_args(), check)
