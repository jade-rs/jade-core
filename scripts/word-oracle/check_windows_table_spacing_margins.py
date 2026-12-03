"""Compare Windows Word table text and painted borders."""

import argparse
from pathlib import Path

from check_platform_coordinates import require
from check_windows_manual_page_breaks import CAPTURE_ROOT, WORD_VERSION, check_capture
from compare_windows_borders import compare
from generate_windows_direct_table_rule_cases import direct_rule_cases, double_rule_cases
from generate_windows_rtl_logical_margin_cases import override_cases, table_cases
from generate_windows_rtl_spaced_table_cases import border_cases, fixture_name, placement_cases
from generate_windows_table_asymmetric_border_cases import variants as asymmetric_variants
from generate_windows_table_cell_margin_cases import variants as cell_margin_variants
from generate_windows_table_colour_joins import variants as coloured_join_variants
from generate_windows_table_spacing_margin_cases import variants

MARGIN_SHA256 = '6df314fb8661d6f7df93ba3a9518bec961fd9136c7dc0edf210dbe8756717a14'
TRAILING_SHA256 = '6de0cbce95e692b8e159dfee4689db1b4160061c901ea5a8acdb93254fdae058'
ASYMMETRIC_SHA256 = '3988cbcec664c4bcf9271130c4960dd4c074932d09ced78158f7b75dae4e449f'
CELL_MARGIN_SHA256 = 'c7912e9117ec97adeb6b5d5f5badeb3597c583197766349cb447c9a6d449bb44'
RTL_PLACEMENT_SHA256 = 'e9b9bfbfe78564d9b9763f7c70236cbb7a9ee9c00982142fed87405005ce97be'
RTL_BORDER_SHA256 = 'ff85704cc2c46849e74381f07751ca2882718fa5f8385abec7a7b61677b9c9c5'
RTL_LOGICAL_MARGIN_SHA256 = '72233a2c676d8ddbdeb65c0f9ab198f4ae86cd2312448ba5f1af8b1d8a0a37fd'
DIRECT_RULE_SHA256 = '56e862989117433287df6a6addc04c716413ca8f03b748d21acdd60c2c5382a9'
DOUBLE_RULE_SHA256 = 'dc4cb76f523b4882417428cc48dde68a97d90c5d723c46d0f760cbc35ae0616d'
COLOURED_JOIN_SHA256 = '60ab76493b1e4be3df01e288027f43090a8f736bedb4a87e82571d76d57e6555'


def compare_rules(word_pdf, native_pdf, fixture):
    unmatched = [page for page in compare(word_pdf, native_pdf)
                 if page['word_uncovered_count'] or page['native_uncovered_count']]
    require(not unmatched, f'{fixture}: unmatched painted rules: {unmatched}')


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--output-directory', type=Path, required=True)
    parser.add_argument('--native-executable', type=Path, required=True)
    parser.add_argument('--system-fonts', action='store_true')
    args = parser.parse_args()
    groups = (
        ('table-spacing-cell-margins', MARGIN_SHA256,
         {name for name, *_, trailing in variants() if trailing is None}),
        ('table-spacing-trailing-edge', TRAILING_SHA256,
         {name for name, *_, trailing in variants() if trailing is not None}),
        ('table-spacing-asymmetric-rules', ASYMMETRIC_SHA256,
         {name for name, *_ in asymmetric_variants()}),
        ('table-spacing-cell-overrides', CELL_MARGIN_SHA256,
         {name for name, *_ in cell_margin_variants()}),
        ('table-spacing-rtl-placement', RTL_PLACEMENT_SHA256, {fixture_name(case) for case in placement_cases()}),
        ('table-rtl-borders', RTL_BORDER_SHA256, {fixture_name(case) for case in border_cases()}),
        ('table-rtl-logical-margins', RTL_LOGICAL_MARGIN_SHA256,
         {case.name for case in (*table_cases(), *override_cases())}),
        ('table-direct-cell-rules', DIRECT_RULE_SHA256, {case.name for case in direct_rule_cases()}),
        ('table-double-rules', DOUBLE_RULE_SHA256, {case.name for case in double_rule_cases()}),
        ('table-coloured-joins', COLOURED_JOIN_SHA256, {name for name, *_ in coloured_join_variants()}),
    )
    for group, digest, names in groups:
        check_capture(CAPTURE_ROOT / group / f'word-{WORD_VERSION}.zip', digest,
                      names, args.output_directory.resolve() / group,
                      args.native_executable.resolve(), args.system_fonts,
                      ('--without-page-image',), page_size_tolerance=.05,
                      independent_print_layout=True, compare_vector_shapes=compare_rules)
